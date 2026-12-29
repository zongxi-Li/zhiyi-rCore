//! Single-hart event delivery, scheduling state and bounded Agent IPC.

use crate::agent::AgentLoopState as State;
use crate::agent_runtime_abi::*;
use crate::capability::{self, CapabilityRights, ResourceType};
use crate::mm::{try_copy_to_user, validate_user_write};
use crate::p11_stats as stats;
use crate::sync::UPIntrFreeCell;
use crate::task::{self, ProcessControlBlock, TaskControlBlock};
use crate::timer::get_time_ms;
use crate::tool_runtime::{Args, Outcome, SCOPED, SELF_ONLY, Tool, arg, put, tool};
use alloc::{
    collections::{BinaryHeap, VecDeque},
    sync::{Arc, Weak},
    vec::Vec,
};

const MAX_AGENTS: usize = 256;
const EVENTS: usize = 32;
const MESSAGES: usize = 16;
// A single non-consuming join must fit in an otherwise empty inbox.
const _: () = assert!(crate::collab::ACG_MAX_REPLIES <= MESSAGES);
const EVENT_BYTES: usize = core::mem::size_of::<AgentEvent>();
const EACCES: isize = -13;
const EINVAL: isize = -22;
const ENOMEM: isize = -12;

static AGENTS: UPIntrFreeCell<Vec<Weak<ProcessControlBlock>>> =
    unsafe { UPIntrFreeCell::new(Vec::new()) };
static WAIT_HANDOFF: UPIntrFreeCell<()> = unsafe { UPIntrFreeCell::new(()) };
static NEXT_MESSAGE: UPIntrFreeCell<u64> = unsafe { UPIntrFreeCell::new(1) };

struct Message {
    #[cfg(feature = "acg-profile")]
    queued: u64,
    generation: u64,
    fields: [u64; MESSAGE_HEADER / 8],
    payload: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(crate) struct BlockedWake {
    pub event: AgentEvent,
    pub waiting_since_ms: u64,
    pub dispatches_at_wait: u64,
    pub dispatches_at_wake: u64,
    pub wakeups: u64,
}

pub struct Runtime {
    mask: u32,
    watched_file: u64,
    events: VecDeque<AgentEvent>,
    inbox: VecDeque<Message>,
    waiter: Option<Weak<TaskControlBlock>>,
    dropped: u64,
    blocked_since: u64,
    dispatches_at_wait: u64,
    pub(crate) blocked_wake: Option<BlockedWake>,
    pub dispatches: u64,
    pub wakeups: u64,
    pub wait_ms: u64,
}
impl Runtime {
    pub const fn new() -> Self {
        Self {
            mask: 0,
            watched_file: 0,
            events: VecDeque::new(),
            inbox: VecDeque::new(),
            waiter: None,
            dropped: 0,
            blocked_since: 0,
            dispatches_at_wait: 0,
            blocked_wake: None,
            dispatches: 0,
            wakeups: 0,
            wait_ms: 0,
        }
    }

    fn publish(&mut self, ev: AgentEvent) {
        if self.mask & event_mask(ev.kind) == 0 {
            stats::inc(stats::WATCH_MISMATCH);
            return;
        }
        if ev.kind == FILE_CHANGED && self.watched_file != 0 && ev.source != self.watched_file {
            stats::inc(stats::WATCH_MISMATCH);
            return;
        }
        if self.events.len() == EVENTS {
            self.dropped = self.dropped.saturating_add(1);
            stats::inc(stats::EVENT_DROPPED);
        } else {
            self.events.push_back(ev);
        }
    }

    fn wake(
        &mut self,
        state: &mut State,
        now: u64,
        event: Option<AgentEvent>,
    ) -> Option<Arc<TaskControlBlock>> {
        let task = self.waiter.take()?.upgrade()?;
        #[cfg(feature = "oscode")]
        if event.as_ref().is_some_and(|ev| ev.kind == HEARTBEAT) {
            crate::task::lab::BEAT_WAKE.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        stats::inc(stats::EVENT_DELIVERED);
        if let Some(ev) = event {
            if ev.kind == FILE_CHANGED {
                stats::inc(stats::WATCH_WAKEUPS);
            }
        }
        *state = State::Ready;
        self.wakeups = self.wakeups.saturating_add(1);
        self.wait_ms = self
            .wait_ms
            .saturating_add(now.saturating_sub(self.blocked_since));
        self.blocked_wake = event.map(|event| BlockedWake {
            event,
            waiting_since_ms: self.blocked_since,
            dispatches_at_wait: self.dispatches_at_wait,
            dispatches_at_wake: self.dispatches,
            wakeups: self.wakeups,
        });
        Some(task)
    }
}

pub fn reserve_process() -> Outcome {
    let mut agents = AGENTS.exclusive_access();
    if agents.len() >= MAX_AGENTS {
        return Err(-11);
    }
    agents.try_reserve(1).map_err(|_| ENOMEM)
}
pub fn register(process: &Arc<ProcessControlBlock>) {
    if let Some(agent) = process.inner_exclusive_access().agent.as_mut() {
        agent.loop_state = State::Ready;
    }
    AGENTS.exclusive_access().push(Arc::downgrade(process));
}
pub fn unregister(process: &Arc<ProcessControlBlock>) {
    cancel_beat(process);
    crate::agent_watch::remove(process);
    crate::agent_wait::detach(process);
    let mut agents = AGENTS.exclusive_access();
    agents.retain(|p| p.as_ptr() != Arc::as_ptr(process));
}

fn event(kind: u32, now: u64, source: u64, value: u64) -> AgentEvent {
    AgentEvent {
        abi_version: RUNTIME_ABI_VERSION,
        kind,
        timestamp_ms: now,
        source,
        value,
        dropped: 0,
    }
}

fn deliver(process: &ProcessControlBlock, ev: AgentEvent) {
    let task = {
        let mut inner = process.inner_exclusive_access();
        let inner = &mut *inner;
        let (Some(agent), Some(runtime)) = (inner.agent.as_mut(), inner.agent_loop.as_mut()) else {
            return;
        };
        runtime.publish(ev);
        if let Some(event) = runtime.events.front().copied() {
            runtime.wake(&mut agent.loop_state, ev.timestamp_ms, Some(event))
        } else {
            None
        }
    };
    if let Some(task) = task {
        task::wakeup_task(task);
    }
}

pub fn interrupt_wait(process: &ProcessControlBlock) {
    crate::agent_wait::interrupt(process.capability_space.instance());
    let task = {
        let mut inner = process.inner_exclusive_access();
        let inner = &mut *inner;
        let (Some(agent), Some(runtime)) = (inner.agent.as_mut(), inner.agent_loop.as_mut()) else {
            return;
        };
        runtime.wake(&mut agent.loop_state, get_time_ms() as u64, None)
    };
    if let Some(task) = task {
        task::wakeup_task(task);
    }
}

struct Beat {
    due: usize,
    period: usize,
    id: u64,
    process: Weak<ProcessControlBlock>,
}
impl PartialEq for Beat {
    fn eq(&self, other: &Self) -> bool {
        (self.due, self.id) == (other.due, other.id)
    }
}
impl Eq for Beat {}
impl Ord for Beat {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (other.due, other.id).cmp(&(self.due, self.id))
    }
}
impl PartialOrd for Beat {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
static BEATS: UPIntrFreeCell<BinaryHeap<Beat>> = unsafe { UPIntrFreeCell::new(BinaryHeap::new()) };
pub fn cancel_beat(p: &ProcessControlBlock) {
    let mut beats = BEATS.exclusive_access();
    let before = beats.len();
    beats.retain(|b| b.id != p.capability_space.instance());
    if beats.len() != before {
        stats::inc(stats::HEARTBEAT_CANCELS);
    }
}

pub fn beat_count() -> usize {
    BEATS.exclusive_access().len()
}

pub fn active_agents() -> usize {
    AGENTS
        .exclusive_access()
        .iter()
        .filter(|p| p.strong_count() > 0)
        .count()
}
fn set_beat(p: &Arc<ProcessControlBlock>, period: usize) -> Outcome {
    let id = p.capability_space.instance();
    let mut beats = BEATS.exclusive_access();
    if !beats.iter().any(|b| b.id == id) {
        beats.try_reserve(1).map_err(|_| ENOMEM)?;
    }
    beats.retain(|b| b.id != id);
    beats.push(Beat {
        due: get_time_ms().saturating_add(period),
        period,
        id,
        process: Arc::downgrade(p),
    });
    Ok(())
}

pub fn tick(now: usize) {
    crate::agent_wait::tick(now);
    let mut beats = BEATS.exclusive_access();
    while beats.peek().is_some_and(|b| b.due <= now) {
        let mut b = beats.pop().unwrap();
        let Some(p) = b.process.upgrade() else {
            continue;
        };
        let elapsed = 1 + (now - b.due) / b.period;
        b.due = b.due.saturating_add(elapsed.saturating_mul(b.period));
        if b.due > now {
            beats.push(b);
        }
        stats::inc(stats::HEARTBEAT_FIRES);
        stats::note_event_time(now as u64);
        deliver(
            &p,
            event(HEARTBEAT, now as u64, p.getpid() as u64, elapsed as u64),
        );
    }
}

/// Test-only snapshot: expose the distinct count, never physical addresses.
pub(crate) fn path_frames(domain: u64) -> Result<isize, isize> {
    let mut frames = Vec::new();
    let agents = AGENTS.exclusive_access();
    frames
        .try_reserve_exact(agents.len() * crate::agent::MAX_AGENT_CONTEXT_PAGES)
        .map_err(|_| -12isize)?;
    for p in agents.iter().filter_map(Weak::upgrade) {
        let inner = p.inner_exclusive_access();
        if inner
            .agent_domain
            .as_ref()
            .is_some_and(|b| b.domain.id() == domain)
        {
            inner.memory_set.collect_path_frames(&mut frames);
        }
    }
    frames.sort_unstable();
    frames.dedup();
    Ok(frames.len() as isize)
}

pub fn file_changed(domain: u64, id: u64, version: u64) {
    stats::inc(stats::FILE_CHANGED_EVENTS);
    let now = get_time_ms();
    stats::note_event_time(now as u64);
    let ev = event(FILE_CHANGED, now as u64, id, version);
    let visit = |process: Arc<ProcessControlBlock>| {
        let binding = process.inner_exclusive_access().agent_domain.clone();
        if binding.is_some_and(|b| {
            b.domain.id() == domain && b.domain.snapshot().generation == b.generation
        }) {
            deliver(&process, ev);
        } else {
            stats::inc(stats::WATCH_MISMATCH);
        }
    };
    if cfg!(feature = "watch-index") {
        crate::agent_watch::visit(domain, id, visit);
    } else {
        AGENTS
            .exclusive_access()
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|p| {
                stats::inc(stats::WATCH_CANDIDATES);
                visit(p);
            });
    }
}

pub fn syscall(id: usize, [version, argument, extra]: [usize; 3]) -> isize {
    if version != RUNTIME_ABI_VERSION as usize {
        return -93;
    }
    match call(id, argument, extra) {
        Err(error) => error,
        Ok(()) if id == SYSCALL_AGENT_LOOP && matches!(argument, LOOP_COMPLETE | LOOP_FAIL) => {
            task::exit_current_and_run_next(if argument == LOOP_COMPLETE { 0 } else { 1 });
            unreachable!("an exited Agent cannot be scheduled")
        }
        Ok(()) => 0,
    }
}

fn call(id: usize, arg: usize, extra: usize) -> Outcome {
    let process = task::current_process();
    let principal = task::current_task().ok_or(EACCES)?;
    if principal
        .inner_exclusive_access()
        .res
        .as_ref()
        .is_none_or(|r| r.tid != 0)
    {
        return Err(EACCES);
    }
    if id == SYSCALL_AGENT_WAIT || (id == SYSCALL_AGENT_LOOP && arg == LOOP_WAIT) {
        let (out, reserved) = if id == SYSCALL_AGENT_WAIT {
            (arg, extra)
        } else {
            (extra, 0)
        };
        if reserved != 0 {
            return Err(EINVAL);
        }
        return wait(&process, &principal, out);
    }
    if extra != 0 && (id != SYSCALL_AGENT_WATCH || arg & event_mask(FILE_CHANGED) as usize == 0) {
        return Err(EINVAL);
    }
    let mut inner = process.inner_exclusive_access();
    let inner = &mut *inner;
    let agent = inner.agent.as_mut().ok_or(EACCES)?;
    let runtime = inner.agent_loop.as_mut().ok_or(EACCES)?;
    if agent.loop_state != State::Running {
        return Err(-16);
    }
    match id {
        SYSCALL_HEARTBEAT_SET if (10..=60_000).contains(&arg) => {
            set_beat(&process, arg)?;
            agent.heartbeat_interval_ms = arg;
            runtime.events.retain(|e| e.kind != HEARTBEAT);
        }
        SYSCALL_HEARTBEAT_STOP if arg == 0 => {
            agent.heartbeat_interval_ms = 0;
            cancel_beat(&process);
            runtime.events.retain(|e| e.kind != HEARTBEAT);
        }
        SYSCALL_AGENT_WATCH if arg != 0 && arg & !(EVENT_MASK as usize) == 0 => {
            runtime
                .events
                .try_reserve_exact(EVENTS - runtime.events.len())
                .map_err(|_| ENOMEM)?;
            if arg as u32 & event_mask(FILE_CHANGED) != 0 {
                let binding = inner.agent_domain.as_ref().ok_or(EACCES)?;
                crate::agent_watch::set(&process, binding.domain.id(), extra as u64)?;
            }
            let new = arg as u32 & !runtime.mask;
            runtime.mask |= arg as u32;
            if arg as u32 & event_mask(FILE_CHANGED) != 0 {
                runtime.watched_file = extra as u64;
                runtime.events.retain(|event| {
                    event.kind != FILE_CHANGED || extra == 0 || event.source == extra as u64
                });
            }
            if new & event_mask(MESSAGE_RECEIVED) != 0 && !runtime.inbox.is_empty() {
                runtime.publish(event(
                    MESSAGE_RECEIVED,
                    get_time_ms() as u64,
                    0,
                    runtime.inbox.len() as u64,
                ));
            }
        }
        SYSCALL_AGENT_UNWATCH if arg != 0 && arg & !(EVENT_MASK as usize) == 0 => {
            if arg as u32 & event_mask(FILE_CHANGED) != 0 {
                crate::agent_watch::remove(&process);
            }
            runtime.mask &= !(arg as u32);
            let mask = runtime.mask;
            runtime.events.retain(|e| mask & event_mask(e.kind) != 0);
            if mask == 0 {
                runtime.dropped = 0;
            }
        }
        SYSCALL_AGENT_PRIORITY if arg <= 1 => {
            principal.inner_exclusive_access().agent_priority = arg == 1;
        }
        SYSCALL_AGENT_LOOP if arg == LOOP_CONTINUE => {}
        SYSCALL_AGENT_LOOP if arg == LOOP_COMPLETE || arg == LOOP_FAIL => {
            agent.loop_state = if arg == LOOP_COMPLETE {
                State::Completed
            } else {
                State::Failed
            };
        }
        _ => return Err(EINVAL),
    }
    Ok(())
}

fn wait(
    process: &Arc<ProcessControlBlock>,
    principal: &Arc<TaskControlBlock>,
    out: usize,
) -> Outcome {
    let token = task::current_user_token();
    let out = out as *mut u8;
    validate_user_write(token, out, EVENT_BYTES)?;
    if let Some(runtime) = process.inner_exclusive_access().agent_loop.as_mut() {
        runtime.blocked_wake = None;
    }
    loop {
        let handoff = WAIT_HANDOFF.exclusive_access();
        #[cfg(feature = "acg-adaptive")]
        let reason;
        {
            let mut inner = process.inner_exclusive_access();
            let inner = &mut *inner;
            if inner.signals.check_error().is_some() {
                if let Some(runtime) = inner.agent_loop.as_mut() {
                    runtime.blocked_wake = None;
                }
                return Err(-4);
            }
            let agent = inner.agent.as_mut().ok_or(EACCES)?;
            let runtime = inner.agent_loop.as_mut().ok_or(EACCES)?;
            if agent.loop_state != State::Running || runtime.mask == 0 {
                return Err(EINVAL);
            }
            if let Some(ev) = runtime.events.front_mut() {
                ev.dropped = runtime.dropped;
                // Integer-only ABI with no padding.
                let bytes = unsafe {
                    core::slice::from_raw_parts(core::ptr::from_ref(ev).cast(), EVENT_BYTES)
                };
                if let Err(error) = try_copy_to_user(token, out, bytes) {
                    runtime.blocked_wake = None;
                    return Err(error);
                }
                runtime.events.pop_front();
                runtime.dropped = 0;
                return Ok(());
            }
            #[cfg(feature = "acg-adaptive")]
            {
                use crate::agent_wait::adaptive::State;
                reason = if runtime.mask == event_mask(MESSAGE_RECEIVED) {
                    State::Message
                } else {
                    State::Other
                };
            }
            runtime.waiter = Some(Arc::downgrade(principal));
            runtime.blocked_since = get_time_ms() as u64;
            runtime.dispatches_at_wait = runtime.dispatches;
            agent.loop_state = State::Waiting;
        }
        // The separate interrupt guard keeps the subscription-to-block transition atomic.
        let cx = task::block_for(
            #[cfg(feature = "acg-adaptive")]
            reason,
        );
        drop(handoff);
        task::schedule(cx);
    }
}

pub static TOOLS: &[Tool] = &[
    tool(
        SEND_MESSAGE,
        "send_message",
        &[
            arg("pid", ARG_U64, 8),
            arg("instance", ARG_U64, 8),
            arg("type", ARG_U64, 8),
            arg("payload", ARG_BYTES, MESSAGE_PAYLOAD_MAX as u16),
        ],
        RESULT_RECORD,
        8,
        SCOPED,
        send,
    ),
    tool(
        RECEIVE_MESSAGE,
        "receive_message",
        &[],
        RESULT_RECORD,
        MESSAGE_HEADER + MESSAGE_PAYLOAD_MAX,
        SELF_ONLY,
        receive,
    ),
    tool(
        IPC_GRANT,
        "ipc_grant",
        &[
            arg("sender_pid", ARG_U64, 8),
            arg("sender_instance", ARG_U64, 8),
            arg("ttl_ms", ARG_U64, 8),
        ],
        RESULT_RECORD,
        8,
        SELF_ONLY,
        grant,
    ),
    // Select an already authorized message in our own inbox. Unlike WAIT_REPLY
    // this does not install a cross-domain scheduler dependency.
    tool(
        RECEIVE_FROM,
        "receive_from",
        &[
            arg("pid", ARG_U64, 8),
            arg("instance", ARG_U64, 8),
            arg("type", ARG_U64, 8),
        ],
        RESULT_RECORD,
        MESSAGE_HEADER + MESSAGE_PAYLOAD_MAX,
        SELF_ONLY,
        receive_from,
    ),
];

fn receive_from(
    caller: &Arc<ProcessControlBlock>,
    _: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let mut inner = caller.inner_exclusive_access();
    let runtime = inner.agent_loop.as_mut().ok_or(EACCES)?;
    let index = runtime.inbox.iter().position(|msg| {
        msg.fields[1] == args.number(0)
            && msg.fields[7] == args.number(1)
            && msg.fields[4] == args.number(2)
    }).ok_or(-11isize)?;
    let msg = runtime.inbox.remove(index).ok_or(-11isize)?;
    runtime.events.retain(|event| {
        event.kind != MESSAGE_RECEIVED || event.value != msg.fields[0] || event.source == 0
    });
    for field in msg.fields {
        put(out, field);
    }
    out.extend_from_slice(&msg.payload);
    Ok(())
}

fn send(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let pid = args.number(0) as usize;
    let instance = args.number(1);
    let target = task::pid2process(pid).ok_or(-2isize)?;
    if target.capability_space.instance() != instance {
        return Err(-116);
    }
    let sender = caller
        .inner_exclusive_access()
        .agent_domain
        .clone()
        .ok_or(EACCES)?;
    let recipient = target
        .inner_exclusive_access()
        .agent_domain
        .clone()
        .ok_or(EACCES)?;
    if sender.domain.snapshot().generation != sender.generation
        || recipient.domain.snapshot().generation != recipient.generation
    {
        return Err(-116);
    }
    if cap != 0 {
        if capability::resource_scope(
            caller,
            cap,
            ResourceType::Endpoint,
            CapabilityRights::IPC_SEND,
        )? != instance
        {
            return Err(EACCES);
        }
    } else if sender.domain.id() != recipient.domain.id() {
        return Err(EACCES);
    }
    let now = get_time_ms() as u64;
    let message_id = {
        let mut inner = target.inner_exclusive_access();
        let runtime = inner.agent_loop.as_mut().ok_or(-2isize)?;
        if runtime.inbox.len() == MESSAGES {
            return Err(-11);
        }
        runtime.inbox.try_reserve(1).map_err(|_| ENOMEM)?;
        let data = args.bytes(3);
        let mut payload = Vec::new();
        payload.try_reserve_exact(data.len()).map_err(|_| ENOMEM)?;
        payload.extend_from_slice(data);
        let mut id = NEXT_MESSAGE.exclusive_access();
        let message_id = *id;
        *id = id.checked_add(1).ok_or(-75isize)?;
        runtime.inbox.push_back(Message {
            #[cfg(feature = "acg-profile")]
            queued: 0,
            generation: sender.generation,
            fields: [
                message_id,
                caller.getpid() as u64,
                sender.domain.id(),
                pid as u64,
                args.number(2),
                now,
                payload.len() as u64,
                caller.capability_space.instance(),
            ],
            payload,
        });
        #[cfg(feature = "acg-profile")]
        {
            runtime.inbox.back_mut().unwrap().queued = crate::timer::get_time() as u64;
        }
        message_id
    };
    #[cfg(feature = "oscode")]
    crate::task::lab::sent(sender.domain.id(), recipient.domain.id());
    // Publish first: on a short output buffer the record remains readable by
    // ordinary IPC. Successful precise consumption removes its notification.
    deliver(
        &target,
        event(MESSAGE_RECEIVED, now, caller.getpid() as u64, message_id),
    );
    crate::agent_wait::reply(instance, caller.capability_space.instance(), args.number(2));
    put(out, message_id);
    Ok(())
}

fn receive(caller: &Arc<ProcessControlBlock>, _: u64, _: &Args<'_>, out: &mut Vec<u8>) -> Outcome {
    let mut inner = caller.inner_exclusive_access();
    let runtime = inner.agent_loop.as_mut().ok_or(EACCES)?;
    let msg = runtime.inbox.pop_front().ok_or(-11isize)?;
    for field in msg.fields {
        put(out, field);
    }
    out.extend_from_slice(&msg.payload);
    Ok(())
}

fn grant(caller: &Arc<ProcessControlBlock>, _: u64, args: &Args<'_>, out: &mut Vec<u8>) -> Outcome {
    let cap = capability::grant_resource(
        caller,
        args.number(0) as usize,
        args.number(1),
        ResourceType::Endpoint,
        caller.capability_space.instance(),
        CapabilityRights::IPC_SEND,
        args.number(2),
    )?;
    put(out, cap as u64);
    Ok(())
}

impl Message {
    fn matches_reply(&self, domain: u64, generation: u64, [pid, instance, tag]: [u64; 3]) -> bool {
        self.generation == generation
            && self.fields[1] == pid
            && self.fields[2] == domain
            && self.fields[4] == tag
            && self.fields[7] == instance
    }
}

#[cfg(feature = "acg-wait-all")]
pub(crate) fn reply_queued(
    caller: &ProcessControlBlock,
    domain: u64,
    generation: u64,
    key: [u64; 3],
) -> Result<bool, isize> {
    let inner = caller.inner_exclusive_access();
    let runtime = inner.agent_loop.as_ref().ok_or(EACCES)?;
    Ok(runtime
        .inbox
        .iter()
        .any(|m| m.matches_reply(domain, generation, key)))
}

/// Use the first match, just as take_reply does. Later duplicates, unrelated
/// tags and other generations must not move the apparent completion instant.
#[cfg(feature = "acg-profile")]
pub(crate) fn stamp_replies(
    caller: &ProcessControlBlock,
    domain: u64,
    generation: u64,
    keys: &[[u64; 3]],
    result: &mut crate::collab::JoinProfile,
) -> Result<(), isize> {
    let inner = caller.inner_exclusive_access();
    let inbox = &inner.agent_loop.as_ref().ok_or(EACCES)?.inbox;
    for (i, &key) in keys.iter().enumerate() {
        let m = inbox
            .iter()
            .find(|m| m.matches_reply(domain, generation, key))
            .ok_or(-11isize)?;
        result.queued[i] = m.queued;
        result.messages[i] = m.fields[0];
    }
    Ok(())
}

pub(crate) fn take_reply(
    caller: &ProcessControlBlock,
    domain: u64,
    generation: u64,
    [pid, instance, kind, _, out, capacity]: crate::collab::Args,
) -> Result<Option<isize>, isize> {
    let mut inner = caller.inner_exclusive_access();
    let token = inner.memory_set.token();
    let runtime = inner.agent_loop.as_mut().ok_or(EACCES)?;
    let Some(i) = runtime
        .inbox
        .iter()
        .position(|m| m.matches_reply(domain, generation, [pid, instance, kind]))
    else {
        return Ok(None);
    };
    let m = &runtime.inbox[i];
    let size = MESSAGE_HEADER + m.payload.len();
    if size > capacity as usize {
        return Err(-105);
    }
    validate_user_write(token, out as *mut u8, size)?;
    for (i, v) in m.fields.iter().enumerate() {
        try_copy_to_user(token, (out as usize + i * 8) as *mut u8, &v.to_le_bytes())?;
    }
    try_copy_to_user(
        token,
        (out as usize + MESSAGE_HEADER) as *mut u8,
        &m.payload,
    )?;
    runtime.events.retain(|event| {
        event.kind != MESSAGE_RECEIVED || event.value != m.fields[0] || event.source == 0
    });
    runtime.inbox.remove(i);
    Ok(Some(size as isize))
}
