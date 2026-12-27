//! Single-hart dependency waits. The table guard covers condition recheck through
//! blocking. All completion paths remove the edge before making its task ready.
use crate::{
    agent::AgentLoopState,
    agent_fs::live,
    collab::*,
    mm,
    p11_stats as stats,
    sync::UPIntrFreeCell,
    task::{self, ProcessControlBlock as Process, TaskControlBlock as Task},
};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

struct Edge {
    domain: u64,
    from: u64,
    task: Weak<Task>,
    // A query has no scheduler dependency. Its handle occupies the tag field.
    to: Option<(u64, Weak<Task>)>,
    tag: u64,
    deadline: usize,
}

static WAITS: UPIntrFreeCell<Vec<Edge>> = unsafe { UPIntrFreeCell::new(Vec::new()) };
const MAX_CHAIN: usize = 8;

fn high(task: &Task) -> bool {
    let t = task.inner_exclusive_access();
    t.agent_priority || t.inherited != 0
}

// Each effective high-priority waiter contributes one reference. A second
// donation cannot prematurely disappear when the first waiter times out.
fn propagate(edges: &[Edge], mut from: u64, add: bool) {
    if !cfg!(feature = "dep-boost") {
        return;
    }
    while let Some((instance, weak)) = edges
        .iter()
        .find(|e| e.from == from)
        .and_then(|e| e.to.as_ref())
    {
        let Some(task) = weak.upgrade() else { break };
        let mut t = task.inner_exclusive_access();
        let before = t.agent_priority || t.inherited != 0;
        if add {
            t.inherited += 1;
        } else {
            t.inherited -= 1;
        }
        let after = t.agent_priority || t.inherited != 0;
        drop(t);
        if before == after {
            break;
        }
        if after {
            stats::inc(stats::INHERIT_PROP);
        } else {
            stats::inc(stats::INHERIT_REVOKE);
        }
        task::requeue(&task, after);
        from = *instance;
    }
}

fn validate(edges: &[Edge], from: u64, to: u64) -> Result<(), isize> {
    let next = |key| {
        edges
            .iter()
            .find(|e| e.from == key)
            .and_then(|e| e.to.as_ref())
            .map(|t| t.0)
    };
    let mut end = to;
    let mut depth = 1;
    loop {
        if end == from {
            stats::inc(stats::WAIT_CYCLE_REJECT);
            return Err(-35);
        }
        let Some(n) = next(end) else { break };
        depth += 1;
        end = n;
    }
    if depth > MAX_CHAIN {
        stats::inc(stats::WAIT_DEPTH_REJECT);
        return Err(-40);
    }
    // Only predecessors of the new source can exceed the depth limit.
    for edge in edges {
        let mut p = edge.from;
        let mut hops = 0;
        while let Some(n) = next(p) {
            hops += 1;
            if n == from && hops + depth > MAX_CHAIN {
                stats::inc(stats::WAIT_DEPTH_REJECT);
                return Err(-40);
            }
            p = n;
        }
    }
    Ok(())
}

fn finish(edges: &mut Vec<Edge>, i: usize, status: isize) {
    match status {
        0 => stats::inc(stats::WAIT_FINISHED_OK),
        -110 => stats::inc(stats::WAIT_TIMEOUT),
        -4 => stats::inc(stats::WAIT_INTERRUPT),
        -32 => stats::inc(stats::WAIT_PEER_EXIT),
        _ => {}
    }
    let edge = &edges[i];
    let task = edge.task.upgrade();
    if let Some(t) = &task {
        t.cpu.cancel_offer(edge.from);
    }
    if task.as_ref().is_some_and(|t| high(t)) {
        propagate(edges, edge.from, false)
    }
    edges.swap_remove(i);
    if let Some(t) = task {
        t.inner_exclusive_access().wait_result = status;
        if let Some(p) = t.process.upgrade() {
            if let Some(a) = p.inner_exclusive_access().agent.as_mut() {
                a.loop_state = AgentLoopState::Ready;
            }
        }
        task::wakeup_task(t);
    }
}

fn complete(test: impl Fn(&Edge) -> bool, status: isize) {
    let mut edges = WAITS.exclusive_access();
    for i in (0..edges.len()).rev() {
        if test(&edges[i]) {
            finish(&mut edges, i, status);
        }
    }
}
pub fn tick(now: usize) {
    let mut edges = WAITS.exclusive_access();
    stats::add(stats::WAIT_TICK_SCANS, edges.len() as u64);
    for i in (0..edges.len()).rev() {
        if edges[i].deadline <= now {
            finish(&mut edges, i, -110);
        }
    }
}

pub fn edge_count() -> usize {
    WAITS.exclusive_access().len()
}
pub fn interrupt(id: u64) {
    complete(|e| e.from == id, -4);
}
pub fn reply(id: u64, sender: u64, tag: u64) {
    stats::inc(stats::WAIT_PEER_ENQUEUE);
    complete(
        |e| e.from == id && e.tag == tag && e.to.as_ref().is_some_and(|v| v.0 == sender),
        0,
    )
}
pub fn notify(id: u64, handle: u64) {
    complete(|e| e.from == id && e.to.is_none() && e.tag == handle, 0);
}
pub fn detach(p: &Process) {
    let id = p.capability_space.instance();
    complete(
        |e| e.from == id || e.to.as_ref().is_some_and(|v| v.0 == id),
        -32,
    );
    crate::agent_snapshot::cleanup(Some(id), None);
    live::cleanup(Some(id), None);
}
pub fn rotate(domain: u64) {
    complete(|e| e.domain == domain, -116);
    crate::agent_snapshot::cleanup(None, Some(domain));
    live::cleanup(None, Some(domain));
}

pub fn syscall(id: usize, [version, ptr, len]: [usize; 3]) -> Result<isize, isize> {
    if version != VERSION || len != size_of::<Args>() {
        return Err(-22);
    }
    let p = task::current_process();
    let from = p.capability_space.instance();
    let token = task::current_user_token();
    let mut buf = [0u8; size_of::<Args>()];
    mm::try_copy_from_user(token, ptr as *const u8, &mut buf)?;
    let a: Args =
        core::array::from_fn(|i| u64::from_le_bytes(buf[i * 8..i * 8 + 8].try_into().unwrap()));
    // Only expose timing and ownership-checked group accounting to the test launcher.
    #[cfg(feature = "collab-metrics")]
    if id == STATS && p.inner_exclusive_access().agent_domain.is_none() {
        return match a {
            [2, 0, 0, 0, 0, 0] => Ok(crate::timer::get_time() as isize),
            [3, 0, 0, 0, 0, 0] => Ok(crate::device_tree::clock_freq() as isize),
            [STATS_GROUP, domain, generation, out, len, reset] if reset <= 1 =>
                crate::task::cpu::group_stats(domain, generation, out as usize, len, reset != 0),
            _ => Err(-13),
        };
    }
    let b = p
        .inner_exclusive_access()
        .agent_domain
        .clone()
        .ok_or(-13isize)?;
    let domain = b.domain.id();
    if b.domain.snapshot().generation != b.generation {
        return Err(-116);
    }
    if id == STATS {
        if !cfg!(feature = "collab-metrics") {
            return Err(-38);
        }
        #[cfg(feature = "collab-metrics")]
        if a[0] == 7 {
            if a[1] > crate::agent::MAX_AGENT_CONTEXT_PAGES as u64 || a[2..].iter().any(|x| *x != 0)
            {
                return Err(-22);
            }
            p.inner_exclusive_access().memory_set.fail_cow_at = a[1] as usize;
            return Ok(0);
        }
        #[cfg(feature = "collab-metrics")]
        if a[0] == STATS_SNAPSHOT {
            let [_, out, len, r1, r2, r3] = a;
            if r1 | r2 | r3 != 0 || len < (STATS_WORDS * 8) as u64 || len % 8 != 0 {
                return Err(-22);
            }
            mm::validate_user_write(token, out as *mut u8, STATS_WORDS * 8)?;
            let mut words = [0u64; STATS_WORDS];
            crate::p11_stats::snapshot(&mut words);
            let mut bytes = [0u8; STATS_WORDS * 8];
            for (i, v) in words.iter().enumerate() {
                bytes[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
            }
            mm::try_copy_to_user(token, out as *mut u8, &bytes)?;
            return Ok(STATS_WORDS as isize);
        }
        #[cfg(feature = "collab-metrics")]
        if a[0] == STATS_GROUP {
            let [_, domain, generation, out, len, reset] = a;
            if reset > 1 {
                return Err(-22);
            }
            return crate::task::cpu::group_stats(domain, generation, out as usize, len, reset != 0);
        }
        if a[0] == STATS_FEATURES {
            if a[1..].iter().any(|v| *v != 0) {
                return Err(-22);
            }
            let mask = (cfg!(feature = "dep-boost") as u64) * FEATURE_DEP_BOOST
                | (cfg!(feature = "path-cow") as u64) * FEATURE_PATH_COW
                | (cfg!(feature = "live-query") as u64) * FEATURE_LIVE_QUERY
                | (cfg!(feature = "domain-fair") as u64) * FEATURE_DOMAIN_FAIR
                | (cfg!(feature = "slice-handoff") as u64) * FEATURE_SLICE_HANDOFF
                | (cfg!(feature = "watch-index") as u64) * FEATURE_WATCH_INDEX
                | (cfg!(feature = "collab-metrics") as u64) * FEATURE_COLLAB_METRICS;
            return Ok(mask as isize);
        }
        if a[0] >= STATS_SNAPSHOT {
            return Err(-22);
        }
        if a[1..].iter().any(|v| *v != 0) {
            return Err(-22);
        }
        match a[0] {
            0 => {}
            1 => return crate::agent_loop::path_frames(domain),
            2 => return Ok(crate::timer::get_time() as isize),
            3 => return Ok(crate::device_tree::clock_freq() as isize),
            5 | 6 => return Ok(live::metrics(domain, a[0] == 6)),
            4 => {
                return Ok((cfg!(feature = "dep-boost") as isize)
                    | ((cfg!(feature = "path-cow") as isize) << 1)
                    | ((cfg!(feature = "live-query") as isize) << 2));
            }
            _ => return Err(-22),
        }
        let t = task::current_task().ok_or(-13isize)?;
        let boost = t.inner_exclusive_access().inherited;
        let pages = p.inner_exclusive_access().memory_set.shared_path_pages();
        return Ok((pages | ((boost as usize) << 8)) as isize);
    }
    if id != WAIT_REPLY && !cfg!(feature = "live-query") {
        return Err(-38);
    }
    if !matches!(id, WAIT_REPLY | QUERY_WAIT) {
        return live::call(&p, id, a);
    }
    let timeout = if id == WAIT_REPLY { a[3] } else { a[1] };
    if timeout > 60000 {
        return Err(-22);
    }
    let principal = task::current_task().ok_or(-13isize)?;
    let mut edges = WAITS.exclusive_access();
    if p.inner_exclusive_access().signals.check_error().is_some() {
        return Err(-4);
    }
    let (to, tag) = if id == WAIT_REPLY {
        if a[2] == 0 {
            return Err(-22);
        }
        if a[5] < crate::agent_runtime_abi::MESSAGE_HEADER as u64 {
            return Err(-105);
        }
        mm::validate_user_write(
            token,
            a[4] as *mut u8,
            (a[5] as usize).min(
                crate::agent_runtime_abi::MESSAGE_HEADER
                    + crate::agent_runtime_abi::MESSAGE_PAYLOAD_MAX,
            ),
        )?;
        if let Some(size) = crate::agent_loop::take_reply(&p, domain, b.generation, a)? {
            return Ok(size);
        }
        let peer = task::pid2process(a[0] as usize).ok_or(-32isize)?;
        if peer.capability_space.instance() != a[1] {
            return Err(-116);
        }
        let other = peer.inner_exclusive_access();
        let binding = other.agent_domain.as_ref().ok_or(-13isize)?;
        if binding.domain.id() != domain || binding.generation != b.generation {
            return Err(-13);
        }
        validate(&edges, from, a[1])?;
        (Some((a[1], Arc::downgrade(&other.get_task(0)))), a[2])
    } else {
        let status = live::call(&p, id, a)?;
        if status != 0 {
            return Ok(status);
        }
        (None, a[0])
    };
    if timeout == 0 {
        return Err(-11);
    }
    edges.try_reserve(1).map_err(|_| -12isize)?;
    let deadline = crate::timer::get_time_ms()
        .checked_add(timeout as usize)
        .ok_or(-75isize)?;
    edges.push(Edge {
        domain,
        from,
        task: Arc::downgrade(&principal),
        to,
        tag,
        deadline,
    });
    stats::inc(stats::WAIT_CREATED);
    stats::set_last(stats::LAST_WAIT_CREATED_MS, crate::timer::get_time_ms() as u64);
    if high(&principal) {
        propagate(&edges, from, true);
        if let Some((_, peer)) = edges.last().and_then(|e| e.to.as_ref()) {
            principal.cpu.offer(from, peer.clone());
        }
    }
    p.inner_exclusive_access()
        .agent
        .as_mut()
        .unwrap()
        .loop_state = AgentLoopState::Waiting;
    let cx = task::block_current_task();
    drop(edges);
    task::schedule(cx);
    let status = principal.inner_exclusive_access().wait_result;
    if status != 0 {
        return Err(status);
    }
    if b.domain.snapshot().generation != b.generation {
        return Err(-116);
    }
    if id == QUERY_WAIT {
        return live::call(&p, id, a);
    }
    crate::agent_loop::take_reply(&p, domain, b.generation, a)?.ok_or(-11)
}
