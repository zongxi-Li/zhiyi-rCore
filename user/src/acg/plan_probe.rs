//! Isolated metrics-Guest probes. Workers check their own TCB reference count.
use super::worker::peer;
use crate::{
    agent_loop::priority,
    close,
    collab::{self, wait_plan},
    collab_abi::*,
    exit, fork, get_time, pipe, read,
    syscall::syscall,
    team_ipc::Peer,
    waitpid, write, yield_,
};

type Snapshot = [u64; STATS_WORDS];
type Key = [u64; 3];
fn check(ok: bool) -> Result<(), isize> {
    if ok { Ok(()) } else { Err(-5) }
}
fn snapshot() -> Result<Snapshot, isize> {
    let mut s = [0; STATS_WORDS];
    collab::stats_snapshot(&mut s)?;
    Ok(s)
}
fn until(test: impl Fn(&Snapshot) -> bool) -> Result<(), isize> {
    let end = get_time() + 2500;
    while !test(&snapshot()?) {
        if get_time() >= end {
            return Err(-110);
        }
        yield_();
    }
    Ok(())
}
fn boosted(expected: bool) -> Result<(), isize> {
    check(collab::stats()? >> 8 == usize::from(expected))
}
fn key(pid: isize, tag: u64) -> Result<Key, isize> {
    let child = peer(pid as usize)?;
    Ok([child.pid, child.instance, tag])
}
fn reap(pids: &[isize]) -> Result<(), isize> {
    let mut clean = true;
    for &pid in pids {
        let mut code = 1;
        if pid > 0 {
            clean &= waitpid(pid as usize, &mut code) == pid && code == 0;
        }
    }
    check(clean)
}
fn bounds(keys: &[Key; 4]) -> Result<(), isize> {
    let before = snapshot()?;
    check(wait_plan(keys, 1, &[1; 4], 1) == Err(-13))?;
    check(wait_plan(keys, 0, &[1; 4], 0) == Err(-11))?;
    priority(true)?;
    let raw = |id, count, packed, slots, reserved| {
        let a: Args = [keys.as_ptr() as u64, count, 1000, packed, slots, reserved];
        syscall(id, [VERSION, a.as_ptr() as usize, size_of::<Args>()])
    };
    for (n, h, s, r) in [
        (0, 0, 0, 0),
        (5, 0x0101010101, 1, 0),
        (1, 0, 0, 0),
        (1, 17, 1, 0),
        (1, 257, 0, 0),
        (1, 1, 2, 0),
        (4, 0x01010101, 3, 0),
        (1, 1, 1, 1),
    ] {
        check(raw(ACG_WAIT_PLAN, n, h, s, r) == -22)?;
    }
    for (h, s, r) in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
        check(raw(ACG_WAIT_ALL, 1, h, s, r) == -22)?;
    }
    check(wait_plan(keys, 0, &[16; 4], 2) == Err(-11))?;
    check(wait_plan(&[keys[0]; 2], 100, &[1; 2], 1) == Err(-22))?;
    let mut stale = *keys;
    stale[3][1] += 1;
    check(wait_plan(&stale, 100, &[1; 4], 2) == Err(-116))?;
    let after = snapshot()?;
    check(before[ACG_PLANS..=ACG_REFILLS] == after[ACG_PLANS..=ACG_REFILLS] && after[49] == 0)
}

// All workers observe both initial holders before the first reply. The next
// holder waits for both tied workers to inspect the first refill.
fn observe(
    parent: Peer,
    tag: u64,
    rank: usize,
    gates: [[usize; 2]; 2],
    base: u64,
) -> Result<(), isize> {
    for (stage, gate) in gates.iter().enumerate() {
        until(|s| s[49] == 1 && s[ACG_REFILLS] == base + stage as u64)?;
        boosted(rank < stage + 2)?;
        if rank == stage {
            let mut buf = [0; 3];
            check(read(gate[0], &mut buf[..3 - stage]) == (3 - stage) as isize)?;
            break;
        }
        check(write(gate[1], &[1]) == 1)?;
        close(gate[1]);
    }
    if rank >= 2 {
        until(|s| s[ACG_REFILLS] == base + 2)?;
        boosted(true)?;
    }
    parent.send(tag, b"ok")?;
    boosted(false)
}

fn order(equal: bool) -> Result<(), isize> {
    let before = snapshot()?;
    let parent = peer(0)?;
    priority(false)?;
    let mut gates = [[0; 2]; 2];
    let mut opened = 0;
    let mut pids = [0; 4];
    let mut keys = [[0; 3]; 4];
    let outcome = (|| {
        for g in &mut gates {
            check(pipe(g) == 0)?;
            opened += 1;
        }
        for i in 0..4 {
            let tag = 301 + i as u64;
            let pid = fork();
            if pid == 0 {
                let rank = if equal { i } else { [2, 3, 1, 0][i] };
                for (j, g) in gates.iter().enumerate() {
                    if rank <= j {
                        close(g[1]);
                    }
                }
                exit(
                    if observe(parent, tag, rank, gates, before[ACG_REFILLS]).is_ok() {
                        0
                    } else {
                        3
                    },
                );
            }
            if pid < 0 {
                return Err(pid);
            }
            pids[i] = pid;
            keys[i] = key(pid, tag)?;
        }
        bounds(&keys)?;
        let heights = if equal { [1; 4] } else { [2, 2, 9, 16] };
        wait_plan(&keys, 3000, &heights, 2)?;
        wait_plan(&keys, 0, &heights, 2)?;
        for [pid, instance, tag] in keys {
            check(
                Peer {
                    pid,
                    instance,
                    send_cap: 0,
                }
                .take(tag)?
                .as_deref()
                    == Some(b"ok"),
            )?;
        }
        Ok(())
    })();
    for g in &gates[..opened] {
        close(g[0]);
        close(g[1]);
    }
    let clean = reap(&pids);
    outcome?;
    clean?;
    let after = snapshot()?;
    let diff = |i: usize| after[i] - before[i];
    check(
        after[49] == 0
            && [
                diff(ACG_PLANS),
                diff(ACG_GRANTS),
                diff(ACG_RETURNS),
                diff(ACG_REFILLS),
            ] == [1, 4, 4, 2],
    )
}

use crate::{
    AgentDomainInfo, AgentInfo, AgentType, SignalFlags,
    capability::{CapabilityOp, CapabilityRequest, capability_call},
    kill, sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, sys_agent_info,
};

fn foreign() -> Result<(), isize> {
    let pid = sys_agent_create("acg_demo", AgentType::Monitor, 2);
    if pid <= 0 {
        return Err(pid);
    }
    let mut dom = AgentDomainInfo::default();
    let outcome = (|| {
        check(sys_agent_domain_info(pid as usize, &mut dom) == 0)?;
        let instance = capability_call(
            CapabilityOp::Subject,
            &CapabilityRequest {
                domain_id: dom.domain_id,
                target_pid: pid as u64,
                ..Default::default()
            },
        );
        check(instance > 0)?;
        let before = snapshot()?;
        check(wait_plan(&[[pid as u64, instance as u64, 99]], 100, &[1], 1) == Err(-13))?;
        check(snapshot()?[ACG_GRANTS] == before[ACG_GRANTS])
    })();
    let clean = reap(&[pid]);
    let release = sys_agent_domain_release(dom.domain_id);
    outcome?;
    clean?;
    check(release == 0)
}

// The highest-ranked reply is queued before registration. Its sender stays
// alive to observe that only the missing peer receives the single slot.
fn partial() -> Result<(), isize> {
    let parent = peer(0)?;
    let before = snapshot()?;
    let mut pids = [0; 2];
    let mut keys = [[0; 3]; 2];
    let outcome = (|| {
        for i in 0..2 {
            let pid = fork();
            if pid == 0 {
                let rc = (|| {
                    if i == 0 {
                        parent.send(401, b"early")?;
                    }
                    until(|s| s[ACG_PLANS] > before[ACG_PLANS])?;
                    boosted(i == 1)?;
                    until(|s| s[49] == 0)?;
                    boosted(false)
                })();
                exit(if rc.is_ok() { 0 } else { 4 });
            }
            if pid < 0 {
                return Err(pid);
            }
            pids[i] = pid;
            keys[i] = key(pid, 401 + i as u64)?;
        }
        collab::wait_all(&keys[..1], 1000)?;
        check(wait_plan(&keys, 150, &[16, 1], 1) == Err(-110))?;
        collab::wait_all(&keys[..1], 0)?;
        let [pid, instance, tag] = keys[0];
        check(
            Peer {
                pid,
                instance,
                send_cap: 0,
            }
            .take(tag)?
            .as_deref()
                == Some(b"early"),
        )
    })();
    let clean = reap(&pids);
    outcome?;
    clean?;
    let after = snapshot()?;
    check(
        after[49] == 0
            && after[ACG_GRANTS] == before[ACG_GRANTS] + 1
            && after[ACG_RETURNS] == before[ACG_RETURNS] + 1,
    )
}

// A supervisor interrupts a blocked coordinator. A pipe carries the live
// worker's observations across reparenting to initproc on SIGINT.
fn signal(adaptive: bool) -> Result<(), isize> {
    let before = snapshot()?;
    let mut report = [0; 2];
    check(pipe(&mut report) == 0)?;
    let pid = fork();
    if pid == 0 {
        close(report[0]);
        let worker = fork();
        if worker == 0 {
            let rc = (|| {
                until(|s| s[49] == 1)?;
                boosted(true)?;
                check(write(report[1], &[1]) == 1)?;
                until(|s| s[49] == 0)?;
                boosted(false)?;
                check(write(report[1], &[2]) == 1)
            })();
            exit(if rc.is_ok() { 0 } else { 6 });
        }
        close(report[1]);
        if worker > 0
            && priority(true).is_ok()
            && let Ok(target) = key(worker, 501)
        {
            if adaptive {
                let _ = collab::wait_run(&[target], 3000, RUN_READY);
            } else {
                let _ = wait_plan(&[target], 3000, &[1], 1);
            }
        }
        exit(7);
    }
    close(report[1]);
    let mut byte = [0];
    let first = read(report[0], &mut byte) == 1 && byte == [1];
    let sent = pid > 0 && kill(pid as usize, SignalFlags::SIGINT.bits()) == 0;
    let last = read(report[0], &mut byte) == 1 && byte == [2];
    close(report[0]);
    let mut code = 0;
    let reaped = pid > 0 && waitpid(pid as usize, &mut code) == pid;
    check(first && sent && last && reaped && code == -2)?;
    until(|s| s[48] == before[48])?;
    let after = snapshot()?;
    check(
        after[49] == 0
            && after[4] == before[4] + 1
            && after[ACG_GRANTS] == before[ACG_GRANTS] + 1
            && after[ACG_RETURNS] == before[ACG_RETURNS] + 1,
    )
}

pub fn run() -> Result<(), isize> {
    order(false)?;
    order(true)?;
    partial()?;
    foreign()?;
    signal(false)?;
    println!(
        "ACG_PLAN_PROBE bounds=1 auth=1 foreign=1 ranked=1 equal=1 refills=4 partial=1 timeout=1 signal=1 ok=1"
    );
    Ok(())
}

// The ordinary launcher owns the domain. Rotate only once the coordinator
// is waiting. No other blocking call is issued by this case.
pub fn rotate(pid: usize, domain: AgentDomainInfo) -> Result<(), isize> {
    let end = get_time() + 2500;
    let mut info = AgentInfo::default();
    loop {
        check(sys_agent_info(pid, &mut info) == 0 && get_time() < end)?;
        if info.loop_state == 3 {
            break;
        }
        yield_();
    }
    let epoch = capability_call(
        CapabilityOp::Rotate,
        &CapabilityRequest {
            domain_id: domain.domain_id,
            generation: domain.generation,
            ..Default::default()
        },
    );
    check(epoch == domain.generation as isize + 1)
}

pub fn rotation() -> Result<(), isize> {
    let before = snapshot()?;
    priority(true)?;
    let pid = fork();
    if pid < 0 {
        return Err(pid);
    }
    if pid == 0 {
        let rc = until(|s| s[ACG_RETURNS] > before[ACG_RETURNS]).and_then(|_| boosted(false));
        exit(if rc.is_ok() { 0 } else { 3 });
    }
    let outcome = key(pid, 601).and_then(|target| wait_plan(&[target], 3000, &[3], 1));
    reap(&[pid])?;
    let after = snapshot()?;
    check(
        outcome == Err(-116)
            && after[49] == 0
            && after[ACG_GRANTS] == before[ACG_GRANTS] + 1
            && after[ACG_RETURNS] == before[ACG_RETURNS] + 1,
    )?;
    println!("ACG_ROTATE error=-116 grants=1 returns=1 ok=1");
    Ok(())
}

// Only the second worker is missing at registration. Its first wait times
// out; its second one succeeds. Queued duplicates must not replace m0.
#[inline(never)]
pub fn profile_probe() -> Result<(), isize> {
    use collab::wait_profile;
    let before = snapshot()?;
    let parent = peer(0)?;
    let mut pids = [0; 2];
    let mut keys = [[0; 3]; 2];
    let hints = [[1, 16], [16, 1]];
    priority(false)?;
    let outcome = (|| {
        for i in 0..2 {
            let pid = fork();
            if pid == 0 {
                let rc = (|| {
                    if i == 0 {
                        parent.send(600, b"wrong")?;
                        parent.send(601, b"first")?;
                        parent.send(601, b"duplicate")?;
                        until(|s| s[ACG_PLANS] > before[ACG_PLANS])?;
                        boosted(false)?;
                    } else {
                        until(|s| s[ACG_PLANS] == before[ACG_PLANS] + 2)?;
                        boosted(true)?;
                        parent.send(602, b"last")?;
                        boosted(false)?;
                    }
                    Ok::<(), isize>(())
                })();
                exit(if rc.is_ok() { 0 } else { 9 });
            }
            if pid < 0 {
                return Err(pid);
            }
            pids[i] = pid;
            keys[i] = key(pid, 601 + i as u64)?;
        }
        check(wait_profile(&keys, 0, &hints, PROFILE_WORK, 0) == Err(-13))?;
        priority(true)?;
        collab::wait_all(&keys[..1], 1000)?;
        check(wait_profile(&keys, 0, &hints, PROFILE_WORK, 0) == Err(-11))?;
        let mut invalid = keys;
        invalid[1][1] += 1;
        check(wait_profile(&invalid, 0, &hints, PROFILE_WORK, 0) == Err(-116))?;
        let mut out = [42u64; 12];
        let out_ptr = out.as_mut_ptr() as u64;
        let raw = |packed, selector, ptr| {
            let a: Args = [keys.as_ptr() as u64, 2, 40, packed, selector, ptr];
            syscall(
                ACG_WAIT_PROFILE,
                [VERSION, a.as_ptr() as usize, size_of::<Args>()],
            )
        };
        let good = 0x0000_0110_0000_1001;
        for (h, m) in [
            (0, 0),
            (good | 1 << 16, 0),
            (good | 1 << 48, 0),
            (good | 16, 0),
            (good | 1 << 32, 0),
            (good, 4),
            (good, 257),
            (good, PROFILE_TAIL),
            (good, 3 << 8 | PROFILE_TAIL),
        ] {
            check(raw(h, m, out_ptr) == -22)?;
        }
        check(raw(good, PROFILE_WORK, 0) < 0)?;
        check(snapshot()?[ACG_PLANS] == before[ACG_PLANS])?;
        check(raw(good, PROFILE_WORK, out_ptr) == -110 && out == [42; 12])?;
        let t = wait_profile(&keys, 1800, &hints, PROFILE_WORK, 0)?;
        check(
            t.missing == 2
                && t.initial == 2
                && t.queued[0] <= t.checked
                && t.checked <= t.queued[1]
                && t.queued[1] <= t.resumed
                && t.queued[2..] == [0; 2]
                && t.messages[2..] == [0; 2],
        )?;
        let replay = wait_profile(&keys, 0, &hints, PROFILE_TAIL, 2)?;
        check(
            replay.missing | replay.initial | replay.resumed == 0
                && replay.queued == t.queued
                && replay.messages == t.messages,
        )?;
        for (i, expected) in [b"first".as_slice(), b"last"].into_iter().enumerate() {
            let [pid, instance, tag] = keys[i];
            let child = Peer {
                pid,
                instance,
                send_cap: 0,
            };
            let (msg, data) = child.receive(tag)?.ok_or(-5isize)?;
            check(msg == t.messages[i] && data == expected)?;
            if i == 0 {
                check(child.take(tag)?.as_deref() == Some(b"duplicate"))?;
                check(child.take(600)?.as_deref() == Some(b"wrong"))?;
            }
        }
        Ok::<(), isize>(())
    })();
    let clean = reap(&pids);
    outcome?;
    clean?;
    let after = snapshot()?;
    check(
        after[49] == 0
            && after[ACG_GRANTS] == before[ACG_GRANTS] + 2
            && after[ACG_RETURNS] == before[ACG_RETURNS] + 2,
    )?;
    println!(
        "ACG_PROFILE_PROBE auth=1 bounds=1 stale=1 partial=1 duplicate=1 timeout=1 replay=1 reaped=2 ok=1"
    );
    Ok(())
}

// The pipe acknowledges revocation. Only the watched message can wake lane 0.
#[inline(never)]
fn handoff() -> Result<(), isize> {
    use crate::{
        agent_loop,
        agent_runtime_abi::{MESSAGE_RECEIVED, event_mask},
    };
    let parent = peer(0)?;
    let base = snapshot()?[ACG_REFILLS];
    let mut ack = [0; 2];
    let mut pids = [0; 2];
    let mut keys = [[0; 3]; 2];
    priority(false)?;
    check(pipe(&mut ack) == 0)?;
    let outcome = (|| {
        for i in 0..2 {
            let pid = fork();
            if pid == 0 {
                close(ack[1 - i]);
                let rc = (|| {
                    if i == 0 {
                        agent_loop::watch(event_mask(MESSAGE_RECEIVED))?;
                        until(|s| s[49] == 1)?;
                        boosted(true)?;
                        let event = agent_loop::wait()?;
                        check(event.kind == MESSAGE_RECEIVED && event.source != 0)?;
                        boosted(true)?;
                        // QUERY_AGENT permits self and children. Get the sibling's
                        // instance from its acknowledgement and check the event ID.
                        let mut instance = [0; 8];
                        check(read(ack[0], &mut instance) == 8)?;
                        let sender = Peer {
                            pid: event.source,
                            instance: u64::from_le_bytes(instance),
                            send_cap: 0,
                        };
                        let (id, body) = sender.receive(710)?.ok_or(-5isize)?;
                        check(id == event.value && body == b"wake")?;
                    } else {
                        until(|s| s[ACG_REFILLS] == base + 1)?;
                        boosted(true)?;
                        let [pid, instance, _] = keys[0];
                        Peer {
                            pid,
                            instance,
                            send_cap: 0,
                        }
                        .send(710, b"wake")?;
                        until(|s| s[ACG_REFILLS] == base + 2)?;
                        boosted(false)?;
                        check(write(ack[1], &peer(0)?.instance.to_le_bytes()) == 8)?;
                        until(|s| s[ACG_REFILLS] == base + 3)?;
                    }
                    boosted(true)?;
                    parent.send(711 + i as u64, b"ok")?;
                    boosted(false)
                })();
                exit(if rc.is_ok() { 0 } else { 10 + i as i32 });
            }
            if pid < 0 {
                return Err(pid);
            }
            pids[i] = pid;
            keys[i] = key(pid, 711 + i as u64)?;
        }
        priority(true)?;
        let r = collab::wait_run(&keys, 3000, RUN_READY)?;
        check(
            r.join.initial == 1
                && r.join.missing == 3
                && r.transfers == 1
                && r.preemptions == 1
                && r.parks == 0
                && r.lanes[0].message > 0
                && r.lanes[0].blocked_loan <= r.lanes[0].message
                && r.lanes[0].grants == 2
                && r.lanes[1].grants == 2
                && r.lanes[2..] == [Residency::default(); 2],
        )?;
        for (i, [pid, instance, tag]) in keys.into_iter().enumerate() {
            let (id, data) = Peer {
                pid,
                instance,
                send_cap: 0,
            }
            .receive(tag)?
            .ok_or(-5isize)?;
            check(id == r.join.messages[i] && data == b"ok")?;
        }
        Ok(())
    })();
    close(ack[0]);
    close(ack[1]);
    if outcome.is_err() {
        for pid in pids.into_iter().filter(|p| *p > 0) {
            kill(pid as usize, SignalFlags::SIGINT.bits());
        }
    }
    let clean = reap(&pids);
    outcome?;
    clean
}

#[inline(never)]
fn park_and_retry() -> Result<(), isize> {
    use collab::wait_run;
    let plans = snapshot()?[ACG_PLANS];
    let parent = peer(0)?;
    priority(false)?;
    let pid = fork();
    if pid < 0 {
        return Err(pid);
    }
    if pid == 0 {
        let rc = (|| {
            until(|s| s[ACG_PLANS] == plans + 2)?;
            boosted(true)?;
            crate::sleep(30);
            boosted(true)?;
            parent.send(720, b"awake")?;
            boosted(false)
        })();
        exit(if rc.is_ok() { 0 } else { 12 });
    }
    let outcome = (|| {
        let keys = [key(pid, 720)?];
        check(wait_run(&keys, 0, RUN_READY) == Err(-13))?;
        priority(true)?;
        check(wait_run(&keys, 0, RUN_READY) == Err(-11))?;
        let mut stale = keys;
        stale[0][1] += 1;
        check(wait_run(&stale, 0, RUN_READY) == Err(-116))?;
        check(wait_run(&[keys[0]; 2], 0, RUN_READY) == Err(-22))?;
        let mut out = alloc::vec![42u64; size_of::<RunProfile>() / 8];
        let addr = out.as_mut_ptr() as u64;
        let raw = |reserved, policy, ptr| {
            let a: Args = [keys.as_ptr() as u64, 1, 40, reserved, policy, ptr];
            syscall(
                ACG_WAIT_RUN,
                [VERSION, a.as_ptr() as usize, size_of::<Args>()],
            )
        };
        check(
            raw(1, RUN_READY, addr) == -22
                && raw(0, 2, addr) == -22
                && raw(0, RUN_READY, 0) < 0
                && snapshot()?[ACG_PLANS] == plans,
        )?;
        check(raw(0, RUN_READY, addr) == -110 && out.iter().all(|&v| v == 42))?;
        check(snapshot()?[49] == 0)?;
        let r = wait_run(&keys, 2000, RUN_READY)?;
        check(
            r.join.initial == 1
                && r.join.missing == 1
                && r.parks == 1
                && r.transfers | r.preemptions == 0
                && r.lanes[0].grants == 2
                && r.lanes[0].timer > 0
                && r.lanes[0].blocked_loan < r.lanes[0].timer,
        )?;
        let early = wait_run(&keys, 0, RUN_READY)?;
        check(
            early.join.messages == r.join.messages
                && early.join.queued == r.join.queued
                && early.join.missing | early.join.initial | early.join.resumed == 0
                && early.transfers | early.parks | early.preemptions == 0
                && early.lanes == [Residency::default(); ACG_MAX_REPLIES],
        )?;
        let [pid, instance, tag] = keys[0];
        check(
            Peer {
                pid,
                instance,
                send_cap: 0,
            }
            .take(tag)?
            .as_deref()
                == Some(b"awake"),
        )
    })();
    let clean = reap(&[pid]);
    outcome?;
    clean
}

pub fn run_probe() -> Result<(), isize> {
    let before = snapshot()?;
    handoff()?;
    park_and_retry()?;
    let after = snapshot()?;
    check(
        after[49] == 0
            && after[ACG_GRANTS] == before[ACG_GRANTS] + 7
            && after[ACG_RETURNS] == before[ACG_RETURNS] + 7
            && after[ACG_REFILLS] == before[ACG_REFILLS] + 4,
    )?;
    signal(true)?;
    println!(
        "ACG_RUN_PROBE auth=1 bounds=1 stale=1 timeout=1 replay=1 transfer=1 preempt=1 park=1 signal=1 ok=1"
    );
    Ok(())
}
