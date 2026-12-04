#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::arch::asm;
use core::mem::size_of;
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, close, exec, fork, getpid, pipe, read, sleep,
    sys_agent_domain_info, sys_agent_domain_info_by_id, sys_agent_info, waitpid, write,
};

const PAGE_SIZE: usize = 4096;

fn raw_agent_info(address: usize) -> isize {
    let result: isize;
    // The acceptance test supplies integer addresses, including invalid output ranges.
    unsafe {
        asm!("ecall", inlateout("a0") 0usize => result, in("a1") address,
             in("a2") 0usize, in("a7") 4001usize);
    }
    result
}

fn check_guard(address: usize, execute: bool) {
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        unsafe {
            if execute {
                // A zero-filled executable page would raise SIGILL. NX must raise SIGSEGV.
                asm!("jalr ra, {address}, 0", address = in(reg) address, out("ra") _);
            } else {
                asm!("lbu zero, 0({address})", address = in(reg) address, options(nostack));
            }
        }
        panic!("guard or NX check returned");
    }
    let mut code = 0;
    assert_eq!(waitpid(child as usize, &mut code), child);
    assert_eq!(code, -11);
}

#[unsafe(no_mangle)]
pub fn main(_argc: usize, argv: &[&str]) -> i32 {
    let mut info = AgentInfo::default();
    assert_eq!(sys_agent_info(0, &mut info), 0);
    assert_eq!(info.abi_version, 1);
    assert_eq!(info.reserved, 0);
    assert_eq!(info.pid, getpid() as usize);
    assert_eq!(info.agent_type, AgentType::Worker as u32);
    assert_ne!(info.context_base, 0);
    assert_eq!(info.context_base % PAGE_SIZE, 0);
    assert_eq!(info.context_size, info.context_pages * PAGE_SIZE);
    assert_eq!(info.context_pages, 8);
    let context = info.context_base as *mut u8;

    if argv.get(1) == Some(&"verify-exec") {
        assert_eq!(unsafe { context.read_volatile() }, 0);
        println!("[agent-worker] exec rebuilt and zeroed context");
        return 0;
    }

    assert_eq!(unsafe { context.read_volatile() }, 0);
    let observed = unsafe {
        context.write_volatile(0x5a);
        context.read_volatile()
    };
    assert_eq!(observed, 0x5a);

    let across_pages = info.context_base + PAGE_SIZE - 8;
    assert_eq!(raw_agent_info(across_pages), 0);
    let copied = unsafe { (across_pages as *const AgentInfo).read() };
    assert_eq!(copied.pid, info.pid);
    assert_eq!(copied.context_size, info.context_size);
    assert_eq!(copied.reserved, 0);
    let context_end = info.context_base + info.context_size;
    let final_word = (context_end - size_of::<u64>()) as *mut u64;
    unsafe { final_word.write_volatile(0x5a) };
    assert_eq!(raw_agent_info(final_word as usize), -14);
    assert_eq!(unsafe { final_word.read_volatile() }, 0x5a);
    assert_eq!(raw_agent_info(info.context_base | (1 << 39)), -14);
    assert_eq!(raw_agent_info(main as *const () as usize), -14);

    // Keep the worker alive until the primary has inspected both bindings.
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    let [read_end, write_end] = fds;
    let domain_child = fork();
    assert!(domain_child >= 0);
    if domain_child == 0 {
        assert_eq!(close(write_end), 0);
        let mut ready = [0];
        assert_eq!(read(read_end, &mut ready), 1);
        assert_eq!(ready, [1]);
        assert_eq!(close(read_end), 0);
        return 0;
    }
    assert_eq!(close(read_end), 0);
    let mut domain_info = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(0, &mut domain_info), 0);
    assert_eq!(domain_info.primary_pid, info.pid);
    assert_eq!(domain_info.member_count, 2);
    let mut child_domain = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(domain_child as usize, &mut child_domain), 0);
    assert_eq!(child_domain.domain_id, domain_info.domain_id);
    assert_eq!(child_domain.process_generation, domain_info.generation);
    assert_eq!(sys_agent_domain_info_by_id(domain_info.domain_id, &mut child_domain), -13);
    assert_eq!(write(write_end, &[1]), 1);
    assert_eq!(close(write_end), 0);
    let mut domain_child_exit = -1;
    assert_eq!(waitpid(domain_child as usize, &mut domain_child_exit), domain_child);
    assert_eq!(domain_child_exit, 0);
    assert_eq!(sys_agent_domain_info(0, &mut domain_info), 0);
    assert_eq!(domain_info.member_count, 1);

    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        let mut inherited = AgentInfo::default();
        assert_eq!(sys_agent_info(0, &mut inherited), 0);
        assert_ne!(inherited.pid, info.pid);
        assert_eq!(inherited.context_base, info.context_base);
        assert_eq!(inherited.context_pages, info.context_pages);
        assert_eq!(unsafe { context.read_volatile() }, 0x5a);
        unsafe { context.write_volatile(0x7b) };
        let no_args = [core::ptr::null()];
        assert_eq!(exec("agent_bad_elf\0", &no_args), -8);
        assert_eq!(unsafe { context.read_volatile() }, 0x7b);
        let args = [
            c"agent_worker".as_ptr().cast(),
            c"verify-exec".as_ptr().cast(),
            core::ptr::null(),
        ];
        let error = exec("agent_worker\0", &args);
        panic!("Agent exec returned {}", error);
    }
    let mut exit_code = 0;
    assert_eq!(waitpid(child as usize, &mut exit_code), child);
    assert_eq!(exit_code, 0);
    assert_eq!(unsafe { context.read_volatile() }, 0x5a);

    check_guard(info.context_base - PAGE_SIZE, false);
    check_guard(context_end, false);
    check_guard(info.context_base + 2 * PAGE_SIZE, true);

    println!(
        "[agent-worker] pid={}, type={}, context={:#x}, size={}, probe={:#x}",
        info.pid, info.agent_type, info.context_base, info.context_size, observed
    );
    println!("[agent-worker] fork isolation, guard pages, NX and cross-page copy OK");
    // Keep the Worker live long enough for a parent-side metadata query.
    sleep(100);
    0
}
