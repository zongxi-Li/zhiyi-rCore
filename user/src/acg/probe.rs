//! Guest ABI regression: an early reply survives timeout, child exit and a
//! second barrier. An unrelated tag must remain in the same inbox throughout.
use super::worker::peer;
use crate::{
    agent_runtime_abi::MESSAGE_HEADER,
    close,
    collab::{wait_all, wait_reply},
    exit, fork, pipe, read, waitpid, write,
};

fn check(ok: bool) -> Result<(), isize> {
    if ok { Ok(()) } else { Err(-5) }
}

pub fn run() -> Result<(), isize> {
    let parent = peer(0)?;
    let mut pids = [0isize; 2];
    let mut keys = [[0u64; 3]; 2];
    let mut gates = [[0usize; 2]; 2];
    let mut opened = 0;
    let outcome = (|| {
        for gate in &mut gates {
            check(pipe(gate) == 0)?;
            opened += 1;
        }
        for i in 0..2 {
            let tag = 101 + i as u64;
            let pid = fork();
            if pid == 0 {
                for gate in &gates {
                    close(gate[1]);
                }
                let mut go = [0];
                if read(gates[i][0], &mut go) != 1 {
                    exit(2);
                }
                if i == 0 && parent.send(102, b"unrelated").is_err() {
                    exit(3);
                }
                exit(if parent.send(tag, &[i as u8]).is_ok() {
                    0
                } else {
                    4
                });
            }
            if pid < 0 {
                return Err(pid);
            }
            pids[i] = pid;
            let child = peer(pid as usize)?;
            keys[i] = [child.pid, child.instance, tag];
        }
        let [pid, inst, tag] = keys[1];
        check(wait_all(&[], 0) == Err(-22))?;
        check(wait_all(&[keys[0]; 5], 0) == Err(-22))?;
        check(wait_all(&[keys[0], keys[0]], 0) == Err(-22))?;
        check(wait_all(&[[pid, inst, 0]], 0) == Err(-22))?;
        check(wait_all(&[[pid, inst + 1, tag]], 0) == Err(-116))?;
        check(wait_all(&[[parent.pid, parent.instance, tag]], 0) == Err(-13))?;
        check(wait_all(&keys, 60001) == Err(-22))?;
        check(write(gates[0][1], &[1]) == 1)?;
        wait_all(&keys[..1], 1000)?;
        check(wait_all(&keys, 0) == Err(-11))?;
        check(wait_all(&keys, 30) == Err(-110))?;
        check(write(gates[1][1], &[1]) == 1)?;
        wait_all(&keys, 1000)?;
        wait_all(&keys, 0)?;
        let mut out = [0u8; MESSAGE_HEADER + 16];
        for (i, &[pid, inst, tag]) in keys.iter().enumerate() {
            let n = wait_reply(pid, inst, tag, 0, &mut out)?;
            check(out[MESSAGE_HEADER..n] == [i as u8])?;
        }
        let n = wait_reply(keys[0][0], keys[0][1], 102, 0, &mut out)?;
        check(&out[MESSAGE_HEADER..n] == b"unrelated")
    })();
    for gate in &gates[..opened] {
        close(gate[1]);
        close(gate[0]);
    }
    let mut clean = true;
    for pid in pids {
        if pid > 0 {
            let mut code = 0;
            clean &= waitpid(pid as usize, &mut code) == pid && code == 0;
        }
    }
    outcome?;
    check(clean)?;
    check(wait_all(&keys, 0) == Err(-13))?;
    let nested = match wait_count() {
        Err(-38) => 0,
        Ok(0) => {
            check_mixed_waits()?;
            1
        }
        _ => return Err(-5),
    };
    println!(
        "ACG_PROBE identity=1 bounds=1 partial=1 timeout=1 replay=1 unrelated=1 nested={} reaped={} ok=1",
        nested,
        2 + nested
    );
    Ok(())
}

fn wait_count() -> Result<u64, isize> {
    let mut words = [0; crate::collab_abi::STATS_WORDS];
    crate::collab::stats_snapshot(&mut words)?;
    Ok(words[49])
}

// In the isolated metrics kernel, observe registration before attempting
// the reverse dependency. No sleep duration is used to order the two tasks.
fn wait_for_edge() -> Result<(), isize> {
    let end = crate::get_time() + 1500;
    while wait_count()? == 0 {
        if crate::get_time() >= end {
            return Err(-110);
        }
        crate::yield_();
    }
    Ok(())
}

fn check_mixed_waits() -> Result<(), isize> {
    let parent = peer(0)?;
    let pid = fork();
    if pid < 0 {
        return Err(pid);
    }
    if pid == 0 {
        let mut buf = [0; MESSAGE_HEADER + 1];
        let outcome = (|| {
            wait_reply(parent.pid, parent.instance, 201, 3000, &mut buf)?;
            wait_for_edge()?;
            check(wait_reply(parent.pid, parent.instance, 202, 0, &mut buf) == Err(-11))?;
            check(wait_reply(parent.pid, parent.instance, 202, 1000, &mut buf) == Err(-35))?;
            parent.send(203, b"y")?;
            Ok::<(), isize>(())
        })();
        exit(if outcome.is_ok() { 0 } else { 5 });
    }
    let outcome = (|| {
        let child = peer(pid as usize)?;
        let key = [[child.pid, child.instance, 203]];
        wait_for_edge()?;
        check(wait_all(&key, 0) == Err(-11))?;
        check(wait_all(&key, 1000) == Err(-35))?;
        child.send(201, b"x")?;
        wait_all(&key, 3000)?;
        check(child.take(203)?.as_deref() == Some(b"y"))
    })();
    let mut code = 0;
    let reaped = waitpid(pid as usize, &mut code);
    outcome?;
    check(reaped == pid && code == 0 && wait_count()? == 0)
}
