#![no_std]

#[macro_export]
macro_rules! linker_symbol_addr {
    ($symbol:path) => {
        ($symbol as *const ()).addr()
    };
}

#[macro_use]
pub mod console;
mod agent;
pub mod agent_loop;
pub mod acg;
pub mod team_ipc;
pub mod team_worker;
pub mod p11;
pub mod collab;
#[path = "../../abi/agent_collab.rs"]
pub mod collab_abi;
#[path = "../../abi/agent_runtime.rs"]
pub mod agent_runtime_abi;
pub mod tool;
pub use syscall::working_context;
pub mod capability;
#[path = "../../abi/context_path.rs"]
pub mod context_path_abi;
mod file;
mod io;
mod lang_items;
mod net;
mod sync;
mod syscall;
mod task;

extern crate alloc;
#[macro_use]
extern crate bitflags;

use core::ptr::addr_of_mut;

pub use agent::{
    AgentDomainInfo, AgentDomainState, AgentInfo, AgentType, ContextPath, ContextPathIter,
    context_clear, context_push, context_query, context_rollback,
};
use alloc::vec::Vec;
use buddy_system_allocator::LockedHeap;
pub use context_path_abi::{
    CONTEXT_ABI_VERSION, CONTEXT_NO_SLOT, CONTEXT_SUMMARY_MAX, ContextNode, ContextPathInfo,
};
pub use file::*;
pub use io::*;
pub use net::*;
pub use sync::*;
use syscall::*;
pub use syscall::{
    sys_agent_create, sys_agent_domain_info, sys_agent_domain_info_by_id, sys_agent_domain_release,
    sys_agent_info,
};
pub use task::*;

unsafe extern "Rust" {
    fn main(argc: usize, argv: &[&str]) -> i32;
}

const USER_HEAP_SIZE: usize = 65536;

static mut HEAP_SPACE: [u8; USER_HEAP_SIZE] = [0; USER_HEAP_SIZE];

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start(argc: usize, argv: usize) -> ! {
    unsafe {
        HEAP.lock()
            .init(addr_of_mut!(HEAP_SPACE) as usize, USER_HEAP_SIZE);
    }
    let mut v: Vec<&'static str> = Vec::new();
    for i in 0..argc {
        let str_start =
            unsafe { ((argv + i * core::mem::size_of::<usize>()) as *const usize).read_volatile() };
        let len = (0usize..)
            .find(|i| unsafe { ((str_start + *i) as *const u8).read_volatile() == 0 })
            .unwrap();
        v.push(
            core::str::from_utf8(unsafe {
                core::slice::from_raw_parts(str_start as *const u8, len)
            })
            .unwrap(),
        );
    }
    unsafe {
        exit(main(argc, v.as_slice()));
    }
}

#[macro_export]
macro_rules! vstore {
    ($var: expr, $value: expr) => {
        // unsafe { core::intrinsics::volatile_store($var_ref as *const _ as _, $value) }
        unsafe {
            core::ptr::write_volatile(core::ptr::addr_of_mut!($var), $value);
        }
    };
}

#[macro_export]
macro_rules! vload {
    ($var: expr) => {
        // unsafe { core::intrinsics::volatile_load($var_ref as *const _ as _) }
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!($var)) }
    };
}

#[macro_export]
macro_rules! memory_fence {
    () => {
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst)
    };
}

/// Read a bounded page of public root entries.
pub fn guest_root_list(offset: usize, out: &mut [u8]) -> isize {
    syscall::syscall(
        agent_runtime_abi::SYSCALL_GUEST_ROOT_LIST,
        [offset, out.as_mut_ptr() as usize, out.len()],
    )
}
