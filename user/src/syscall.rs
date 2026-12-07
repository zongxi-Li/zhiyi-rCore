const SYSCALL_DUP: usize = 24;
const SYSCALL_CONNECT: usize = 29;
const SYSCALL_LISTEN: usize = 30;
const SYSCALL_ACCEPT: usize = 31;
const SYSCALL_OPEN: usize = 56;
const SYSCALL_CLOSE: usize = 57;
const SYSCALL_PIPE: usize = 59;
const SYSCALL_READ: usize = 63;
const SYSCALL_WRITE: usize = 64;
const SYSCALL_EXIT: usize = 93;
const SYSCALL_SLEEP: usize = 101;
const SYSCALL_YIELD: usize = 124;
const SYSCALL_KILL: usize = 129;
const SYSCALL_GET_TIME: usize = 169;
const SYSCALL_GETPID: usize = 172;
const SYSCALL_FORK: usize = 220;
const SYSCALL_EXEC: usize = 221;
const SYSCALL_WAITPID: usize = 260;
const SYSCALL_THREAD_CREATE: usize = 1000;
const SYSCALL_GETTID: usize = 1001;
const SYSCALL_WAITTID: usize = 1002;
const SYSCALL_MUTEX_CREATE: usize = 1010;
const SYSCALL_MUTEX_LOCK: usize = 1011;
const SYSCALL_MUTEX_UNLOCK: usize = 1012;
const SYSCALL_SEMAPHORE_CREATE: usize = 1020;
const SYSCALL_SEMAPHORE_UP: usize = 1021;
const SYSCALL_SEMAPHORE_DOWN: usize = 1022;
const SYSCALL_CONDVAR_CREATE: usize = 1030;
const SYSCALL_CONDVAR_SIGNAL: usize = 1031;
const SYSCALL_CONDVAR_WAIT: usize = 1032;
const SYSCALL_FRAMEBUFFER: usize = 2000;
const SYSCALL_FRAMEBUFFER_FLUSH: usize = 2001;
const SYSCALL_EVENT_GET: usize = 3000;
const SYSCALL_KEY_PRESSED: usize = 3001;
const SYSCALL_AGENT_CREATE: usize = 4000;
const SYSCALL_AGENT_INFO: usize = 4001;
const SYSCALL_AGENT_DOMAIN_INFO: usize = 4002;
const SYSCALL_AGENT_DOMAIN_RELEASE: usize = 4003;
const SYSCALL_AGENT_DOMAIN_INFO_BY_ID: usize = 4004;
const SYSCALL_CAPABILITY: usize = 4100;

use alloc::vec::Vec;
use crate::agent::{AgentDomainInfo, AgentInfo, AgentType};
use crate::context_path_abi::{
    CONTEXT_ABI_VERSION, ContextPathInfo, ContextPushArgs, SYSCALL_CONTEXT_CLEAR,
    SYSCALL_CONTEXT_PUSH, SYSCALL_CONTEXT_QUERY, SYSCALL_CONTEXT_ROLLBACK,
};

pub(crate) fn syscall(id: usize, args: [usize; 3]) -> isize {
    let mut ret: isize;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("x10") args[0] => ret,
            in("x11") args[1],
            in("x12") args[2],
            in("x17") id
        );
    }
    ret
}

pub fn working_context(info: &mut crate::agent_runtime_abi::WorkingContextInfo) -> isize {
    use crate::agent_runtime_abi::{RUNTIME_ABI_VERSION, SYSCALL_WORKING_CONTEXT};
    syscall(SYSCALL_WORKING_CONTEXT, [RUNTIME_ABI_VERSION as usize, info as *mut _ as usize, 0])
}

pub fn sys_dup(fd: usize) -> isize {
    syscall(SYSCALL_DUP, [fd, 0, 0])
}

pub fn sys_connect(dest: u32, sport: u16, dport: u16) -> isize {
    syscall(
        SYSCALL_CONNECT,
        [dest as usize, sport as usize, dport as usize],
    )
}

// just listen for tcp connections now
pub fn sys_listen(sport: u16) -> isize {
    syscall(SYSCALL_LISTEN, [sport as usize, 0, 0])
}

pub fn sys_accept(socket_fd: usize) -> isize {
    syscall(SYSCALL_ACCEPT, [socket_fd, 0, 0])
}

pub fn sys_open(path: &str, flags: u32) -> isize {
    syscall(SYSCALL_OPEN, [path.as_ptr() as usize, flags as usize, 0])
}

pub fn sys_close(fd: usize) -> isize {
    syscall(SYSCALL_CLOSE, [fd, 0, 0])
}

pub fn sys_pipe(pipe: &mut [usize], flags: usize) -> isize {
    syscall(SYSCALL_PIPE, [pipe.as_mut_ptr() as usize, flags, 0])
}

pub fn sys_read(fd: usize, buffer: &mut [u8]) -> isize {
    syscall(
        SYSCALL_READ,
        [fd, buffer.as_mut_ptr() as usize, buffer.len()],
    )
}

pub fn sys_write(fd: usize, buffer: &[u8]) -> isize {
    syscall(SYSCALL_WRITE, [fd, buffer.as_ptr() as usize, buffer.len()])
}

pub fn sys_exit(exit_code: i32) -> ! {
    syscall(SYSCALL_EXIT, [exit_code as usize, 0, 0]);
    panic!("sys_exit never returns!");
}

pub fn sys_sleep(sleep_ms: usize) -> isize {
    syscall(SYSCALL_SLEEP, [sleep_ms, 0, 0])
}

pub fn sys_yield() -> isize {
    syscall(SYSCALL_YIELD, [0, 0, 0])
}

pub fn sys_kill(pid: usize, signal: i32) -> isize {
    syscall(SYSCALL_KILL, [pid, signal as usize, 0])
}

pub fn sys_get_time() -> isize {
    syscall(SYSCALL_GET_TIME, [0, 0, 0])
}

pub fn sys_getpid() -> isize {
    syscall(SYSCALL_GETPID, [0, 0, 0])
}

pub fn sys_fork() -> isize {
    syscall(SYSCALL_FORK, [0, 0, 0])
}

pub fn sys_exec(path: &str, args: &[*const u8]) -> isize {
    syscall(
        SYSCALL_EXEC,
        [path.as_ptr() as usize, args.as_ptr() as usize, 0],
    )
}

pub fn sys_waitpid(pid: isize, exit_code: *mut i32) -> isize {
    syscall(SYSCALL_WAITPID, [pid as usize, exit_code as usize, 0])
}

pub fn sys_thread_create(entry: usize, arg: usize) -> isize {
    syscall(SYSCALL_THREAD_CREATE, [entry, arg, 0])
}

pub fn sys_gettid() -> isize {
    syscall(SYSCALL_GETTID, [0; 3])
}

pub fn sys_waittid(tid: usize) -> isize {
    syscall(SYSCALL_WAITTID, [tid, 0, 0])
}

pub fn sys_mutex_create(blocking: bool) -> isize {
    syscall(SYSCALL_MUTEX_CREATE, [blocking as usize, 0, 0])
}

pub fn sys_mutex_lock(id: usize) -> isize {
    syscall(SYSCALL_MUTEX_LOCK, [id, 0, 0])
}

pub fn sys_mutex_unlock(id: usize) -> isize {
    syscall(SYSCALL_MUTEX_UNLOCK, [id, 0, 0])
}

pub fn sys_semaphore_create(res_count: usize) -> isize {
    syscall(SYSCALL_SEMAPHORE_CREATE, [res_count, 0, 0])
}

pub fn sys_semaphore_up(sem_id: usize) -> isize {
    syscall(SYSCALL_SEMAPHORE_UP, [sem_id, 0, 0])
}

pub fn sys_semaphore_down(sem_id: usize) -> isize {
    syscall(SYSCALL_SEMAPHORE_DOWN, [sem_id, 0, 0])
}

pub fn sys_condvar_create() -> isize {
    syscall(SYSCALL_CONDVAR_CREATE, [0, 0, 0])
}

pub fn sys_condvar_signal(condvar_id: usize) -> isize {
    syscall(SYSCALL_CONDVAR_SIGNAL, [condvar_id, 0, 0])
}

pub fn sys_condvar_wait(condvar_id: usize, mutex_id: usize) -> isize {
    syscall(SYSCALL_CONDVAR_WAIT, [condvar_id, mutex_id, 0])
}

pub fn sys_framebuffer() -> isize {
    syscall(SYSCALL_FRAMEBUFFER, [0, 0, 0])
}

pub fn sys_framebuffer_flush() -> isize {
    syscall(SYSCALL_FRAMEBUFFER_FLUSH, [0, 0, 0])
}

pub fn sys_event_get() -> isize {
    syscall(SYSCALL_EVENT_GET, [0, 0, 0])
}

pub fn sys_key_pressed() -> isize {
    syscall(SYSCALL_KEY_PRESSED, [0, 0, 0])
}


/// Create an Agent process from an application in the root filesystem.
pub fn sys_agent_create(path: &str, agent_type: AgentType, context_pages: usize) -> isize {
    if path.len() >= 128 {
        return -36;
    }
    if path.as_bytes().contains(&0) {
        return -22;
    }
    let mut path_bytes = Vec::with_capacity(path.len() + 1);
    path_bytes.extend_from_slice(path.as_bytes());
    path_bytes.push(0);
    syscall(
        SYSCALL_AGENT_CREATE,
        [
            path_bytes.as_ptr() as usize,
            agent_type as usize,
            context_pages,
        ],
    )
}

/// Query the current Agent with pid=0, or a direct child Agent by PID.
pub fn sys_agent_info(pid: usize, info: &mut AgentInfo) -> isize {
    syscall(
        SYSCALL_AGENT_INFO,
        [pid, info as *mut AgentInfo as usize, 0],
    )
}


/// Query the AgentDomain for the current process (pid=0) or a direct child.
pub fn sys_agent_domain_info(pid: usize, info: &mut AgentDomainInfo) -> isize {
    syscall(
        SYSCALL_AGENT_DOMAIN_INFO,
        [pid, info as *mut AgentDomainInfo as usize, 0],
    )
}

/// Query a domain created by the caller. The result has no target process generation.
pub fn sys_agent_domain_info_by_id(domain_id: u64, info: &mut AgentDomainInfo) -> isize {
    syscall(
        SYSCALL_AGENT_DOMAIN_INFO_BY_ID,
        [domain_id as usize, info as *mut AgentDomainInfo as usize, 0],
    )
}

/// Release a completed or recoverable AgentDomain owned by the caller.
pub fn sys_agent_domain_release(domain_id: u64) -> isize {
    syscall(SYSCALL_AGENT_DOMAIN_RELEASE, [domain_id as usize, 0, 0])
}

pub(crate) fn sys_capability(
    version: usize,
    operation: usize,
    request: &crate::capability::CapabilityRequest,
) -> isize {
    syscall(SYSCALL_CAPABILITY, [version, operation, core::ptr::from_ref(request) as usize])
}

pub(crate) fn sys_context_push(args: &ContextPushArgs) -> isize {
    syscall(SYSCALL_CONTEXT_PUSH, [
        CONTEXT_ABI_VERSION as usize,
        core::ptr::from_ref(args) as usize,
        0,
    ])
}

pub(crate) fn sys_context_query(sequence: u64, info: &mut ContextPathInfo) -> isize {
    syscall(SYSCALL_CONTEXT_QUERY, [
        CONTEXT_ABI_VERSION as usize,
        sequence as usize,
        core::ptr::from_mut(info) as usize,
    ])
}

pub(crate) fn sys_context_rollback(sequence: u64) -> isize {
    syscall(SYSCALL_CONTEXT_ROLLBACK, [CONTEXT_ABI_VERSION as usize, sequence as usize, 0])
}

pub(crate) fn sys_context_clear() -> isize {
    syscall(SYSCALL_CONTEXT_CLEAR, [CONTEXT_ABI_VERSION as usize, 0, 0])
}
