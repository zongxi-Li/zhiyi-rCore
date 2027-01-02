//! Single-hart dependency waits. The table guard covers condition recheck through
//! blocking. All completion paths remove the edge before making its task ready.
use crate::{
    agent::AgentLoopState,
    agent_fs::live,
    collab::*,
    mm, p11_stats as stats,
    sync::UPIntrFreeCell,
    task::{self, ProcessControlBlock as Process, TaskControlBlock as Task},
};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

#[cfg(feature = "acg-adaptive")]
pub(crate) mod adaptive;
#[cfg(feature = "acg-profile")]
mod profile;

#[cfg(feature = "acg-wait-all")]
struct Target {
    key: (u64, u64),
    #[cfg(feature = "acg-plan")]
    task: Weak<Task>,
    #[cfg(feature = "acg-plan")]
    score: u8,
    #[cfg(feature = "acg-plan")]
    lent: bool,
}

struct Edge {
    domain: u64,
    from: u64,
    task: Weak<Task>,
    // A query has no scheduler dependency. Its handle occupies the tag field.
    to: Option<(u64, Weak<Task>)>,
    tag: u64,
    deadline: usize,
    #[cfg(feature = "reply-yield")]
    since: usize,
    #[cfg(feature = "acg-wait-all")]
    pending: Vec<Target>,
    #[cfg(feature = "acg-plan")]
    slots: usize,
    #[cfg(feature = "acg-adaptive")]
    session: Option<adaptive::Session>,
}

static WAITS: UPIntrFreeCell<Vec<Edge>> = unsafe { UPIntrFreeCell::new(Vec::new()) };
const MAX_CHAIN: usize = 8;

fn high(task: &Task) -> bool {
    let t = task.inner_exclusive_access();
    t.agent_priority || t.inherited != 0
}

// Only effective transitions move ready tasks between queues.
fn adjust(task: &Arc<Task>, add: bool) -> bool {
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
        return false;
    }
    if after {
        stats::inc(stats::INHERIT_PROP);
    } else {
        stats::inc(stats::INHERIT_REVOKE);
    }
    task::requeue(task, after);
    true
}

#[cfg(feature = "acg-plan")]
impl Target {
    fn release(&mut self) {
        if self.lent {
            if let Some(task) = self.task.upgrade() {
                adjust(&task, false);
            }
            self.lent = false;
            stats::inc(ACG_RETURNS);
        }
    }
}

#[cfg(feature = "acg-plan")]
impl Edge {
    // min_by_key keeps the first equal score in ABI order, including
    // after a reply removes a middle entry.
    fn fill(&mut self, refill: bool) {
        #[cfg(feature = "acg-adaptive")]
        if let Some(session) = &self.session {
            session.select(&mut self.pending, refill);
            return;
        }
        if self.slots == 0 {
            return;
        }
        let used = self.pending.iter().filter(|t| t.lent).count();
        for _ in used..self.slots {
            let Some(next) = self
                .pending
                .iter_mut()
                .filter(|t| !t.lent)
                .min_by_key(|t| core::cmp::Reverse(t.score))
            else {
                break;
            };
            let Some(task) = next.task.upgrade() else {
                break;
            };
            adjust(&task, true);
            next.lent = true;
            stats::inc(ACG_GRANTS);
            if refill {
                stats::inc(ACG_REFILLS);
            }
        }
    }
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
        if !adjust(&task, add) {
            break;
        }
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
    #[cfg(feature = "acg-adaptive")]
    if let Some(session) = &edge.session {
        for target in &edge.pending {
            session.detach(target);
        }
    }
    #[cfg(feature = "acg-plan")]
    for target in &mut edges[i].pending {
        target.release();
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
    let mut edges = WAITS.exclusive_access();
    for i in (0..edges.len()).rev() {
        let e = &mut edges[i];
        if e.from != id {
            continue;
        }
        #[cfg(feature = "acg-wait-all")]
        if let Some(j) = e.pending.iter().position(|t| t.key == (sender, tag)) {
            #[cfg(feature = "acg-adaptive")]
            if let Some(session) = &e.session {
                session.detach(&e.pending[j]);
            }
            #[cfg(feature = "acg-plan")]
            e.pending[j].release();
            e.pending.remove(j);
            #[cfg(feature = "acg-plan")]
            e.fill(true);
            if e.pending.is_empty() {
                finish(&mut edges, i, 0);
            }
            continue;
        }
        if e.tag == tag && e.to.as_ref().is_some_and(|v| v.0 == sender) {
            // Only a matched single-peer reply can request a voluntary
            // yield. Never switch while holding the wait table or tool locks.
            #[cfg(feature = "reply-yield")]
            if crate::timer::get_time_ms().saturating_sub(e.since) >= 10 {
                if let Some(current) = task::current_task() {
                    current.inner_exclusive_access().reply_yield = true;
                }
            }
            finish(&mut edges, i, 0);
        }
    }
}
pub fn notify(id: u64, handle: u64) {
    complete(
        |e| handle != 0 && e.from == id && e.to.is_none() && e.tag == handle,
        0,
    );
}
pub fn detach(p: &Process) {
    let id = p.capability_space.instance();
    complete(
        |e| {
            #[cfg(feature = "acg-wait-all")]
            if e.pending.iter().any(|t| t.key.0 == id) {
                return true;
            }
            e.from == id || e.to.as_ref().is_some_and(|v| v.0 == id)
        },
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

/// Joins are deliberately separate from the single-successor donation graph.
/// They can only block on direct children and cannot be chained with other
/// blocking IPC dependencies in either direction. WAITS covers the inbox scan.
#[cfg(feature = "acg-wait-all")]
fn pending_children(
    p: &Process,
    domain: u64,
    generation: u64,
    edges: &[Edge],
    plan: bool,
    #[cfg(feature = "acg-profile")] mut trace: Option<&mut profile::Trace>,
    [ptr, count, timeout, packed, slots, reserved]: Args,
) -> Result<Vec<Target>, isize> {
    if !(1..=ACG_MAX_REPLIES as u64).contains(&count) || reserved != 0 {
        return Err(-22);
    }
    let heights = packed.to_le_bytes();
    if plan {
        if slots > count
            || slots > ACG_MAX_LOANS as u64
            || heights[..count as usize]
                .iter()
                .any(|h| !(1..=ACG_MAX_HEIGHT).contains(h))
            || heights[count as usize..].iter().any(|&h| h != 0)
        {
            return Err(-22);
        }
        if slots != 0
            && !task::current_task()
                .ok_or(-13isize)?
                .inner_exclusive_access()
                .agent_priority
        {
            return Err(-13);
        }
    } else if packed | slots != 0 {
        return Err(-22);
    }
    let mut bytes = [0u8; ACG_MAX_REPLIES * 24];
    let buf = &mut bytes[..count as usize * 24];
    mm::try_copy_from_user(task::current_user_token(), ptr as *const u8, buf)?;
    let mut pending = Vec::new();
    pending.try_reserve(count as usize).map_err(|_| -12isize)?;
    let mut seen = [0; ACG_MAX_REPLIES];
    for (i, chunk) in buf.as_chunks::<24>().0.iter().enumerate() {
        let key = core::array::from_fn(|j| {
            u64::from_le_bytes(chunk[j * 8..j * 8 + 8].try_into().unwrap())
        });
        let [pid, instance, tag] = key;
        if tag == 0 || seen[..i].contains(&pid) {
            return Err(-22);
        }
        seen[i] = pid;
        #[cfg(feature = "acg-profile")]
        if let Some(t) = trace.as_deref_mut() {
            t.keys[i] = key;
        }
        // An unreaped child can already be a zombie with its reply in the inbox.
        let child = p
            .inner_exclusive_access()
            .children
            .iter()
            .find(|c| c.getpid() as u64 == pid)
            .cloned()
            .ok_or(-13isize)?;
        if child.capability_space.instance() != instance {
            return Err(-116);
        }
        let other = child.inner_exclusive_access();
        let binding = other.agent_domain.as_ref().ok_or(-13isize)?;
        if binding.domain.id() != domain || binding.generation != generation {
            return Err(-13);
        }
        if crate::agent_loop::reply_queued(p, domain, generation, key)? {
            continue;
        }
        if other.is_zombie {
            return Err(-32);
        }
        if timeout != 0
            && edges
                .iter()
                .any(|e| e.from == instance && (e.to.is_some() || !e.pending.is_empty()))
        {
            return Err(-35);
        }
        pending.push(Target {
            key: (instance, tag),
            #[cfg(feature = "acg-plan")]
            task: Arc::downgrade(&other.get_task(0)),
            #[cfg(feature = "acg-plan")]
            score: heights[i],
            #[cfg(feature = "acg-plan")]
            lent: false,
        });
    }
    let from = p.capability_space.instance();
    if timeout != 0
        && !pending.is_empty()
        && edges.iter().any(|e| {
            e.to.as_ref().is_some_and(|t| t.0 == from) || e.pending.iter().any(|t| t.key.0 == from)
        })
    {
        return Err(-35);
    }
    Ok(pending)
}

pub fn syscall(id: usize, [version, ptr, len]: [usize; 3]) -> Result<isize, isize> {
    let plan = matches!(id, ACG_WAIT_PLAN | ACG_WAIT_PROFILE | ACG_WAIT_RUN);
    let join = id == ACG_WAIT_ALL || plan;
    if (id == ACG_WAIT_ALL && !cfg!(feature = "acg-wait-all"))
        || (id == ACG_WAIT_PLAN && !cfg!(feature = "acg-plan"))
        || (id == ACG_WAIT_PROFILE && !cfg!(feature = "acg-profile"))
        || (id == ACG_WAIT_RUN && !cfg!(feature = "acg-adaptive"))
    {
        return Err(-38);
    }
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
            [STATS_GROUP, domain, generation, out, len, reset] if reset <= 1 => {
                crate::task::cpu::group_stats(domain, generation, out as usize, len, reset != 0)
            }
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
            return crate::task::cpu::group_stats(
                domain,
                generation,
                out as usize,
                len,
                reset != 0,
            );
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
    if !join && id != WAIT_REPLY && !cfg!(feature = "live-query") {
        return Err(-38);
    }
    if !join && !matches!(id, WAIT_REPLY | QUERY_WAIT) {
        return live::call(&p, id, a);
    }
    let timeout = match id {
        WAIT_REPLY => a[3],
        ACG_WAIT_ALL | ACG_WAIT_PLAN | ACG_WAIT_PROFILE | ACG_WAIT_RUN => a[2],
        _ => a[1],
    };
    if timeout > 60000 {
        return Err(-22);
    }
    #[cfg(feature = "acg-profile")]
    let (a, mut trace) = {
        let mut args = a;
        let trace = if matches!(id, ACG_WAIT_PROFILE | ACG_WAIT_RUN) {
            Some(profile::Trace::prepare(&mut args, id)?)
        } else {
            None
        };
        (args, trace)
    };
    let principal = task::current_task().ok_or(-13isize)?;
    let mut edges = WAITS.exclusive_access();
    if p.inner_exclusive_access().signals.check_error().is_some() {
        return Err(-4);
    }
    #[cfg(feature = "acg-wait-all")]
    let mut pending = Vec::new();
    let (to, tag) = if join {
        #[cfg(feature = "acg-wait-all")]
        {
            pending = pending_children(
                &p,
                domain,
                b.generation,
                &edges,
                plan,
                #[cfg(feature = "acg-profile")]
                trace.as_mut(),
                a,
            )?;
            #[cfg(feature = "acg-profile")]
            if let Some(t) = trace.as_mut() {
                t.checked(&pending);
            }
            if pending.is_empty() {
                #[cfg(feature = "acg-profile")]
                if let Some(t) = trace {
                    drop(edges);
                    return t.publish(&p, domain, b.generation);
                }
                return Ok(0);
            }
        }
        (None, 0)
    } else if id == WAIT_REPLY {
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
        #[cfg(feature = "acg-wait-all")]
        if timeout != 0
            && edges.iter().any(|e| {
                !e.pending.is_empty()
                    && (e.from == a[1] || e.pending.iter().any(|t| t.key.0 == from))
            })
        {
            return Err(-35);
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
    #[cfg(feature = "acg-adaptive")]
    if let Some(t) = &trace {
        t.attach(&pending)?;
    }
    edges.push(Edge {
        domain,
        from,
        task: Arc::downgrade(&principal),
        to,
        tag,
        deadline,
        #[cfg(feature = "reply-yield")]
        since: crate::timer::get_time_ms(),
        #[cfg(feature = "acg-wait-all")]
        pending,
        #[cfg(feature = "acg-plan")]
        slots: if plan { a[4] as usize } else { 0 },
        #[cfg(feature = "acg-adaptive")]
        session: trace.as_ref().and_then(|t| t.session.clone()),
    });
    #[cfg(feature = "acg-plan")]
    if plan {
        stats::inc(ACG_PLANS);
        let edge = edges.last_mut().unwrap();
        edge.fill(false);
        #[cfg(feature = "acg-profile")]
        if let Some(t) = trace.as_mut() {
            t.lent(&edge.pending);
        }
    }
    stats::inc(stats::WAIT_CREATED);
    #[cfg(feature = "acg-wait-all")]
    if join {
        stats::inc(stats::ACG_JOIN_BLOCKED);
    }
    stats::set_last(
        stats::LAST_WAIT_CREATED_MS,
        crate::timer::get_time_ms() as u64,
    );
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
    let cx = task::block_for(
        #[cfg(feature = "acg-adaptive")]
        if join || id == WAIT_REPLY {
            adaptive::State::Message
        } else {
            adaptive::State::Other
        },
    );
    drop(edges);
    task::schedule(cx);
    #[cfg(feature = "acg-profile")]
    if let Some(t) = trace.as_mut() {
        t.resumed();
    }
    let status = principal.inner_exclusive_access().wait_result;
    if status != 0 {
        return Err(status);
    }
    if b.domain.snapshot().generation != b.generation {
        return Err(-116);
    }
    if join {
        #[cfg(feature = "acg-profile")]
        if let Some(t) = trace {
            return t.publish(&p, domain, b.generation);
        }
        return Ok(0);
    }
    if id == QUERY_WAIT {
        return live::call(&p, id, a);
    }
    crate::agent_loop::take_reply(&p, domain, b.generation, a)?.ok_or(-11)
}
