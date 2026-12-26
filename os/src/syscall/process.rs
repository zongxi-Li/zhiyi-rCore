use crate::config::USER_STACK_SIZE;
use crate::fs::{OpenFlags, open_file};
use crate::mm::{translated_str_checked, try_copy_from_user, try_copy_to_user};
use crate::task::{
    SignalFlags, current_process, current_task, current_user_token, exit_current_and_run_next,
    pid2process, suspend_current_and_run_next,
};
use crate::timer::get_time_ms;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

pub fn sys_exit(exit_code: i32) -> ! {
    exit_current_and_run_next(exit_code);
    panic!("Unreachable in sys_exit!");
}

pub fn sys_yield() -> isize {
    suspend_current_and_run_next();
    0
}

pub fn sys_get_time() -> isize {
    get_time_ms() as isize
}

pub fn sys_getpid() -> isize {
    current_task().unwrap().process.upgrade().unwrap().getpid() as isize
}

pub fn sys_fork() -> isize {
    fork_from(None)
}

pub(crate) fn fork_from(snapshot: Option<&crate::agent_snapshot::Snapshot>) -> isize {
    let current_process = current_process();
    let new_process = match current_process.fork(snapshot) {
        Ok(process) => process,
        Err(error) => return error,
    };
    let new_pid = new_process.getpid();
    // modify trap context of new_task, because it returns immediately after switching
    let new_process_inner = new_process.inner_exclusive_access();
    let task = new_process_inner.tasks[0].as_ref().unwrap();
    let trap_cx = task.inner_exclusive_access().get_trap_cx();
    // we do not have to move to next instruction since we have done it before
    // for child process, fork returns 0
    trap_cx.x[10] = 0;
    new_pid as isize
}

pub fn sys_exec(path: *const u8, args: *const usize) -> isize {
    let token = current_user_token();
    let path = match translated_str_checked(token, path, 128) {
        Ok(path) => path,
        Err(error) => return error,
    };
    let args_vec = match read_exec_args(token, args as usize) {
        Ok(args) => args,
        Err(error) => return error,
    };
    let Some(app_inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
        return -1;
    };
    let all_data = match app_inode.read_elf() {
        Ok(data) => data,
        Err(error) => return error,
    };
    let argc = args_vec.len();
    match current_process().exec(all_data.as_slice(), args_vec) {
        Ok(()) => argc as isize,
        Err(error) => error,
    }
}

fn read_exec_args(token: usize, mut cursor: usize) -> Result<Vec<String>, isize> {
    let mut args = Vec::new();
    let mut remaining = USER_STACK_SIZE;
    loop {
        let mut bytes = [0; core::mem::size_of::<usize>()];
        remaining = remaining.checked_sub(bytes.len()).ok_or(-7isize)?;
        try_copy_from_user(token, cursor as *const u8, &mut bytes)?;
        let ptr = usize::from_ne_bytes(bytes);
        if ptr == 0 {
            return Ok(args);
        }

        let max_len = remaining.saturating_sub(bytes.len());
        let argument = translated_str_checked(token, ptr as *const u8, max_len)
            .map_err(|error| if error == -36 { -7 } else { error })?;
        remaining -= argument.len() + 1;
        args.push(argument);
        cursor = cursor.checked_add(bytes.len()).ok_or(-14isize)?;
    }
}

/// If there is not a child process whose pid is same as given, return -1.
/// Else if there is a child process but it is still running, return -2.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    let process = current_process();
    // find a child process

    let mut inner = process.inner_exclusive_access();
    if !inner
        .children
        .iter()
        .any(|p| pid == -1 || pid as usize == p.getpid())
    {
        return -1;
        // ---- release current PCB
    }
    let pair = inner.children.iter().enumerate().find(|(_, p)| {
        // ++++ temporarily access child PCB exclusively
        p.inner_exclusive_access().is_zombie && (pid == -1 || pid as usize == p.getpid())
        // ++++ release child PCB
    });
    if let Some((idx, child)) = pair {
        let exit_code = child.inner_exclusive_access().exit_code;
        if let Err(error) = try_copy_to_user(
            inner.memory_set.token(),
            exit_code_ptr.cast::<u8>(),
            &exit_code.to_ne_bytes(),
        ) {
            return error;
        }
        let child = inner.children.remove(idx);
        // confirm that child will be deallocated after being removed from children list
        assert_eq!(Arc::strong_count(&child), 1);
        let found_pid = child.getpid();
        found_pid as isize
    } else {
        -2
    }
    // ---- release current PCB automatically
}

pub fn sys_kill(pid: usize, signal: u32) -> isize {
    if let Some(process) = pid2process(pid) {
        let caller = current_process();
        if pid != caller.getpid() {
            let target_agent = process.inner_exclusive_access().agent.is_some();
            let inner = caller.inner_exclusive_access();
            if (target_agent || inner.agent.is_some())
                && !inner.children.iter().any(|child| child.getpid() == pid)
            {
                return -13;
            }
        }
        if let Some(flag) = SignalFlags::from_bits(signal) {
            process.inner_exclusive_access().signals |= flag;
            crate::agent_loop::interrupt_wait(&process);
            0
        } else {
            -1
        }
    } else {
        -1
    }
}
