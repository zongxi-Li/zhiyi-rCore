use crate::{agent_runtime_abi::*, syscall::syscall};

fn call(id: usize, arg: usize, extra: usize) -> Result<(), isize> {
    let res = syscall(id, [RUNTIME_ABI_VERSION as usize, arg, extra]);
    if res < 0 { Err(res) } else { Ok(()) }
}

pub fn heartbeat_set(period_ms: usize) -> Result<(), isize> {
    call(SYSCALL_HEARTBEAT_SET, period_ms, 0)
}
pub fn heartbeat_stop() -> Result<(), isize> {
    call(SYSCALL_HEARTBEAT_STOP, 0, 0)
}
pub fn watch(mask: u32) -> Result<(), isize> {
    call(SYSCALL_AGENT_WATCH, mask as usize, 0)
}
/// Subscribe to changes of one protected file in the current AgentDomain.
pub fn watch_file(file_id: usize) -> Result<(), isize> {
    if file_id == 0 {
        return Err(-22);
    }
    call(SYSCALL_AGENT_WATCH, event_mask(FILE_CHANGED) as usize, file_id)
}

pub fn unwatch(mask: u32) -> Result<(), isize> {
    call(SYSCALL_AGENT_UNWATCH, mask as usize, 0)
}
pub fn priority(high: bool) -> Result<(), isize> {
    call(SYSCALL_AGENT_PRIORITY, high as usize, 0)
}
pub fn continue_round() -> Result<(), isize> {
    call(SYSCALL_AGENT_LOOP, LOOP_CONTINUE, 0)
}
pub fn complete() -> Result<(), isize> {
    call(SYSCALL_AGENT_LOOP, LOOP_COMPLETE, 0)
}
pub fn fail() -> Result<(), isize> {
    call(SYSCALL_AGENT_LOOP, LOOP_FAIL, 0)
}
pub fn wait() -> Result<AgentEvent, isize> {
    let mut event = AgentEvent::default();
    call(SYSCALL_AGENT_WAIT, &mut event as *mut _ as usize, 0)?;
    Ok(event)
}
