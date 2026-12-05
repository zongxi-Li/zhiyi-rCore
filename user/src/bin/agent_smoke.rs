#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{
    AgentDomainInfo, AgentDomainState, AgentInfo, AgentType, OpenFlags, close, get_time, open,
    sleep, sys_agent_create, sys_agent_domain_info, sys_agent_domain_info_by_id,
    sys_agent_domain_release, sys_agent_info, waitpid, write,
};

fn raw_create(path: usize, kind: usize, pages: usize) -> isize {
    let result: isize;
    unsafe {
        core::arch::asm!(
            "ecall", inlateout("a0") path => result,
            in("a1") kind, in("a2") pages, in("a7") 4000usize,
        );
    }
    result
}

fn reject_elf(data: &[u8], expected: isize) {
    let fd = open("agent_bad_elf\0", OpenFlags::CREATE | OpenFlags::WRONLY);
    assert!(fd >= 0);
    assert_eq!(write(fd as usize, data), data.len() as isize);
    assert_eq!(close(fd as usize), 0);
    assert_eq!(sys_agent_create("agent_bad_elf", AgentType::Worker, 8), expected);
}

fn check_elf_boundaries() {
    // One static executable segment. Mutations must fail before any process is published.
    let mut elf = [0u8; 184];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..18].copy_from_slice(&2u16.to_le_bytes());
    elf[18..20].copy_from_slice(&243u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    elf[24..32].copy_from_slice(&0x10000u64.to_le_bytes());
    elf[32..40].copy_from_slice(&64u64.to_le_bytes());
    elf[52..54].copy_from_slice(&64u16.to_le_bytes());
    elf[54..56].copy_from_slice(&56u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1u16.to_le_bytes());
    elf[64..68].copy_from_slice(&1u32.to_le_bytes());
    elf[68..72].copy_from_slice(&5u32.to_le_bytes());
    elf[72..80].copy_from_slice(&176u64.to_le_bytes());
    elf[80..88].copy_from_slice(&0x10000u64.to_le_bytes());
    elf[96..104].copy_from_slice(&2u64.to_le_bytes());
    elf[104..112].copy_from_slice(&4096u64.to_le_bytes());
    elf[176..178].copy_from_slice(&0xa001u16.to_le_bytes());

    reject_elf(&elf[..63], -8);
    let mut bad = elf;
    bad[54..56].copy_from_slice(&55u16.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[32..40].copy_from_slice(&65u64.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[80..88].copy_from_slice(&0x10001u64.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[80..88].copy_from_slice(&(1u64 << 38).to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[24..32].copy_from_slice(&0x11000u64.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[96..104].copy_from_slice(&4097u64.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[68..72].copy_from_slice(&2u32.to_le_bytes());
    reject_elf(&bad, -8);
    bad = elf;
    bad[56..58].copy_from_slice(&2u16.to_le_bytes());
    bad[120..176].copy_from_slice(&elf[64..120]);
    reject_elf(&bad, -8);
    bad = elf;
    bad[104..112].copy_from_slice(&(1u64 << 30).to_le_bytes());
    reject_elf(&bad, -12);
    // Leave an invalid executable for the Worker's failed-exec check.
    reject_elf(b"not an ELF file", -8);
    println!("[agent-smoke] ELF boundary checks PASS");
}

#[unsafe(no_mangle)]
pub fn main(_argc: usize, _argv: &[&str]) -> i32 {
    assert_eq!(raw_create(0, 2, 8), -14);
    assert_eq!(raw_create(1usize << 39, 2, 8), -14);
    assert_eq!(raw_create(c"agent_worker".as_ptr() as usize, 99, 8), -22);
    let unterminated = [b'x'; 128];
    assert_eq!(raw_create(unterminated.as_ptr() as usize, 2, 8), -36);
    assert_eq!(sys_agent_create("", AgentType::Worker, 8), -22);
    assert_eq!(sys_agent_create("agent_missing", AgentType::Worker, 8), -2);
    check_elf_boundaries();
    assert_eq!(sys_agent_create("agent_worker", AgentType::Worker, 17), -22);

    let mut info = AgentInfo::default();
    let mut domain_info = AgentDomainInfo::default();
    assert_eq!(sys_agent_info(0, &mut info), -22);
    assert_eq!(sys_agent_domain_info(0, &mut domain_info), -22);
    assert_eq!(sys_agent_info(1, &mut info), -13);

    println!("[agent-smoke] creating Worker Agent");
    let pid = sys_agent_create("agent_worker", AgentType::Worker, 8);
    assert!(pid > 0);
    assert_eq!(sys_agent_info(pid as usize, &mut info), 0);
    assert_eq!(info.abi_version, 1);
    assert_eq!(info.reserved, 0);
    assert_eq!(info.pid, pid as usize);
    assert_eq!(info.agent_type, AgentType::Worker as u32);
    assert_ne!(info.context_base, 0);
    assert_eq!(info.context_base % 4096, 0);
    assert_eq!(info.context_size, 8 * 4096);
    assert_eq!(info.context_pages, 8);
    assert!(info.context_count <= 1);
    assert_eq!(info.context_version, 1 + info.context_count as u64);
    assert_eq!(sys_agent_domain_info(pid as usize, &mut domain_info), 0);
    assert_eq!(domain_info.abi_version, 1);
    assert_ne!(domain_info.domain_id, 0);
    assert_eq!(domain_info.generation, 1);
    assert_eq!(domain_info.process_generation, 1);
    assert_eq!(domain_info.state, AgentDomainState::Active as u32);
    assert_eq!(domain_info.primary_pid, pid as usize);
    assert_eq!(domain_info.member_count, 1);
    assert_eq!(sys_agent_domain_release(domain_info.domain_id), -16);
    println!(
        "[agent-smoke] child pid={}, context={:#x}, pages={}, version={}",
        info.pid, info.context_base, info.context_pages, info.context_version
    );

    let deadline = get_time() + 3000;
    loop {
        let result = sys_agent_info(pid as usize, &mut info);
        if result == -2 {
            break;
        }
        assert_eq!(result, 0);
        assert!(get_time() < deadline, "Worker did not exit");
        sleep(5);
    }

    assert_eq!(sys_agent_domain_info(pid as usize, &mut domain_info), 0);
    assert_eq!(domain_info.state, AgentDomainState::Completed as u32);
    assert_eq!(domain_info.member_count, 0);
    assert_eq!(domain_info.has_exit_code, 1);
    assert_eq!(domain_info.last_exit_code, 0);

    let mut exit_code = 0;
    let waited = waitpid(pid as usize, &mut exit_code);
    println!("[agent-smoke] waitpid={}, exit_code={}", waited, exit_code);
    assert_eq!(waited, pid);
    assert_eq!(exit_code, 0);
    assert_eq!(sys_agent_info(pid as usize, &mut info), -13);
    assert_eq!(sys_agent_domain_info(pid as usize, &mut domain_info), -13);
    let domain_id = domain_info.domain_id;
    assert_eq!(sys_agent_domain_info_by_id(domain_id, &mut domain_info), 0);
    assert_eq!(domain_info.domain_id, domain_id);
    assert_eq!(domain_info.process_generation, 0);
    assert_eq!(domain_info.state, AgentDomainState::Completed as u32);
    assert_eq!(domain_info.member_count, 0);
    assert_eq!(sys_agent_domain_release(domain_id), 0);
    assert_eq!(sys_agent_domain_info_by_id(domain_id, &mut domain_info), -2);
    println!("[agent-smoke] PASS");
    0
}
