use crate::fs::{OpenFlags, make_pipe, open_file};
use crate::mm::{
    UserBuffer, translated_byte_buffer, translated_str_checked, try_copy_from_user,
    try_copy_to_user, validate_user_write,
};
use crate::task::{current_process, current_user_token};
use alloc::sync::Arc;
use alloc::vec::Vec;

pub fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        if !file.writable() {
            return -1;
        }
        let file = file.clone();
        let start = buf as usize;
        let Some(end) = start.checked_add(len) else {
            return -14;
        };
        if len == 0 {
            return 0;
        }
        if let Some(agent) = inner.agent.as_ref() {
            let context = &agent.context;
            let context_end = context.base + context.size;
            if start < context_end && context.base < end {
                if start < context.base || end > context_end {
                    return -14;
                }
                // File I/O can sleep. Snapshot the bounded region before releasing the
                // PCB, so other threads can modify the path while the write is pending.
                let mut snapshot = Vec::new();
                let mut buffers = Vec::new();
                if snapshot.try_reserve_exact(len).is_err() || buffers.try_reserve_exact(1).is_err()
                {
                    return -12;
                }
                snapshot.resize(len, 0);
                if let Err(error) = try_copy_from_user(token, buf, &mut snapshot) {
                    return error;
                }
                drop(inner);
                buffers.push(snapshot.as_mut_slice());
                return file.write(UserBuffer::new(buffers)) as isize;
            }
        }
        drop(inner);
        match translated_byte_buffer(token, buf, len, false) {
            Ok(buffers) => file.write(UserBuffer::new(buffers)) as isize,
            Err(error) => error,
        }
    } else {
        -1
    }
}

pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        let file = file.clone();
        if !file.readable() {
            return -1;
        }
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        if len == 0 {
            return 0;
        }
        match translated_byte_buffer(token, buf, len, true) {
            Ok(buffers) => file.read(UserBuffer::new(buffers)) as isize,
            Err(error) => error,
        }
    } else {
        -1
    }
}

pub fn sys_open(path: *const u8, flags: u32) -> isize {
    let process = current_process();
    let token = current_user_token();
    let path = match translated_str_checked(token, path, 128) {
        Ok(path) => path,
        Err(error) => return error,
    };
    let Some(flags) = OpenFlags::from_bits(flags) else {
        return -22;
    };
    if path.starts_with("af.") {
        return -13;
    }
    if let Some(inode) = open_file(path.as_str(), flags) {
        let mut inner = process.inner_exclusive_access();
        let fd = inner.alloc_fd();
        inner.fd_table[fd] = Some(inode);
        fd as isize
    } else {
        -1
    }
}

pub fn sys_close(fd: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    inner.fd_table[fd].take();
    0
}

pub fn sys_pipe(pipe: *mut usize, flags: usize) -> isize {
    if flags & !3 != 0 {
        return -22;
    }
    let process = current_process();
    let token = current_user_token();
    let mut inner = process.inner_exclusive_access();
    let output = pipe.cast::<u8>();
    let fd_size = core::mem::size_of::<usize>();
    if let Err(error) = validate_user_write(token, output, 2 * fd_size) {
        return error;
    }
    let (pipe_read, pipe_write) = make_pipe(flags & 1 != 0, flags & 2 != 0);
    let read_fd = inner.alloc_fd();
    inner.fd_table[read_fd] = Some(pipe_read);
    let write_fd = inner.alloc_fd();
    inner.fd_table[write_fd] = Some(pipe_write);
    let mut bytes = [0; 2 * core::mem::size_of::<usize>()];
    bytes[..fd_size].copy_from_slice(&read_fd.to_ne_bytes());
    bytes[fd_size..].copy_from_slice(&write_fd.to_ne_bytes());
    if let Err(error) = try_copy_to_user(token, output, &bytes) {
        inner.fd_table[read_fd] = None;
        inner.fd_table[write_fd] = None;
        return error;
    }
    0
}

pub fn sys_dup(fd: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    let new_fd = inner.alloc_fd();
    inner.fd_table[new_fd] = Some(Arc::clone(inner.fd_table[fd].as_ref().unwrap()));
    new_fd as isize
}

/// Return at most seven public root names, with one extra entry for pagination.
pub fn sys_guest_root_list(offset: usize, output: usize, capacity: usize) -> isize {
    if offset > 4096 || !(1..=4096).contains(&capacity) {
        return -22;
    }
    let mut page = alloc::vec::Vec::new();
    for name in crate::fs::ROOT_INODE
        .ls()
        .into_iter()
        .filter(|name| !name.starts_with("af."))
        .skip(offset)
        .take(7)
    {
        if page.len() + name.len() + 1 > capacity {
            return -105;
        }
        page.extend_from_slice(name.as_bytes());
        page.push(b'\n');
    }
    if !page.is_empty() {
        if let Err(error) = try_copy_to_user(current_user_token(), output as *mut u8, &page) {
            return error;
        }
    }
    page.len() as isize
}
