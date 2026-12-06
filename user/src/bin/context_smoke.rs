#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::arch::asm;
use core::mem::size_of;
use user_lib::context_path_abi::{
    CONTEXT_ABI_VERSION, CONTEXT_NO_SLOT, ContextPushArgs, SYSCALL_CONTEXT_CLEAR,
    SYSCALL_CONTEXT_PUSH, SYSCALL_CONTEXT_QUERY, SYSCALL_CONTEXT_ROLLBACK,
};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, CONTEXT_SUMMARY_MAX, ContextNode, ContextPathInfo,
    close, context_clear, context_push, context_query, context_rollback, exec, exit, fork,
    get_time, getpid, pipe, read, sleep, sys_agent_create, sys_agent_domain_info,
    sys_agent_domain_release, sys_agent_info, waitpid, write,
};

const PAGE: usize = 4096;
const VERSION: usize = CONTEXT_ABI_VERSION as usize;
const ENOENT: isize = -2;
const EAGAIN: isize = -11;
const EACCES: isize = -13;
const EFAULT: isize = -14;
const EINVAL: isize = -22;

#[repr(align(4096))]
struct Scratch([u8; PAGE * 2]);
static mut SCRATCH: Scratch = Scratch([0; PAGE * 2]);

fn raw(id: usize, a0: usize, a1: usize, a2: usize) -> isize {
    let result: isize;
    unsafe {
        asm!("ecall", inlateout("a0") a0 => result, in("a1") a1, in("a2") a2, in("a7") id);
    }
    result
}

fn raw_push(args: &ContextPushArgs) -> isize {
    raw(
        SYSCALL_CONTEXT_PUSH,
        VERSION,
        core::ptr::from_ref(args) as usize,
        0,
    )
}

fn info() -> ContextPathInfo {
    *context_query(None).unwrap().info()
}

fn node(sequence: u64) -> ContextNode {
    context_query(Some(sequence))
        .unwrap()
        .matched_node()
        .unwrap()
        .unwrap()
}

fn direct(info: &ContextPathInfo, slot: u32) -> ContextNode {
    let address = info.base as usize + slot as usize * size_of::<ContextNode>();
    unsafe { (address as *const ContextNode).read_volatile() }
}

fn join(pid: isize, expected: i32) {
    assert!(pid > 0);
    let mut code = -99;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, expected);
}

fn agent_info(pid: usize) -> AgentInfo {
    let mut output = AgentInfo::default();
    assert_eq!(sys_agent_info(pid, &mut output), 0);
    output
}

fn assert_empty(initial: &ContextPathInfo, agent: &AgentInfo) {
    assert_eq!(
        (
            initial.head,
            initial.count,
            initial.version,
            initial.next_sequence
        ),
        (0, 0, 1, 1)
    );
    assert_eq!(
        (initial.base, initial.size),
        (agent.context_base as u64, agent.context_size as u64)
    );
    assert_eq!(agent.context_count, 0);
    assert_eq!(agent.context_version, 1);
    assert_eq!(initial.abi_version, CONTEXT_ABI_VERSION);
    assert_eq!(initial.size as usize, agent.context_pages * PAGE);
    assert_eq!(initial.node_size as usize, size_of::<ContextNode>());
    assert_eq!(
        initial.capacity as u64,
        initial.size / initial.node_size as u64
    );
    assert_eq!(initial.slot, CONTEXT_NO_SLOT);
    assert!(context_query(None).unwrap().iter().next().is_none());
    assert_eq!(direct(initial, initial.capacity - 1).sequence, 0);
}

fn check_history(tag: u8) {
    let mut last_timestamp = 0;
    for sequence in 2..=5 {
        assert_eq!(
            context_push(&[tag, sequence], &[sequence, 0xff], sequence as u32),
            Ok(sequence as u64)
        );
    }
    let snapshot = context_query(None).unwrap();
    assert_eq!(snapshot.info().count, 5);
    for (index, entry) in snapshot.iter().enumerate() {
        let entry = entry.unwrap();
        let sequence = (index + 1) as u64;
        assert_eq!(entry.sequence, sequence);
        assert_eq!(entry, node(sequence));
        assert!(entry.timestamp >= last_timestamp);
        last_timestamp = entry.timestamp;
        assert_eq!(entry.request[0], tag);
    }
    let third = context_query(Some(3)).unwrap();
    let third_node = third.matched_node().unwrap().unwrap();
    assert_eq!(third_node, direct(third.info(), third.info().slot));
    assert_eq!(third_node.request_len, 2);
    assert_eq!(third_node.result_len, 2);
    assert_eq!(&third_node.request[..2], &[tag, 3]);
    assert_eq!(&third_node.result[..2], &[3, 0xff]);
    assert_eq!(third_node.flags, 3);
    assert!(third_node.request[2..].iter().all(|&byte| byte == 0));
    assert!(third_node.result[2..].iter().all(|&byte| byte == 0));
    assert_eq!(third_node.reserved, [0; 8]);

    assert_eq!(context_rollback(3), Ok(()));
    assert_eq!(info().count, 3);
    assert_eq!(info().version, snapshot.info().version + 1);
    assert_eq!(third.matched_node(), Err(EAGAIN));
    let mut stale = snapshot.iter();
    assert_eq!(stale.next(), Some(Err(EAGAIN)));
    assert!(stale.next().is_none());
    assert_eq!(context_query(Some(4)).unwrap_err(), ENOENT);
    assert_eq!(context_query(Some(5)).unwrap_err(), ENOENT);
    assert_eq!(direct(snapshot.info(), 4).sequence, 0);
    let after = info();
    assert_eq!(context_rollback(3), Ok(()));
    assert_eq!(context_rollback(4), Err(ENOENT));
    assert_eq!(context_rollback(0), Err(EINVAL));
    assert_eq!(info(), after);

    assert_eq!(context_push(b"after rollback", b"", 7), Ok(6));
    assert_eq!(node(6).result_len, 0);
    assert_eq!(node(6).result, [0; CONTEXT_SUMMARY_MAX]);
    let before_clear = info();
    assert_eq!(context_clear(), Ok(()));
    let cleared = info();
    assert_eq!(
        (cleared.head, cleared.count, cleared.next_sequence),
        (0, 0, 7)
    );
    assert_eq!(cleared.version, before_clear.version + 1);
    assert_eq!(context_clear(), Ok(()));
    assert_eq!(context_query(Some(6)).unwrap_err(), ENOENT);
    assert_eq!(info(), cleared);
    assert_eq!(direct(&cleared, 3).sequence, 0);
    assert_eq!(context_push(b"", b"", 0), Ok(7));
    assert_eq!(context_clear(), Ok(()));
}

fn check_pointers() {
    let before = info();
    let base = before.base as usize;
    let end = base + before.size as usize;
    let invalid = [0, base - 1, end, base | (1 << 39), usize::MAX - 5];
    let mut good = ContextPushArgs::default();
    for address in invalid {
        assert_eq!(raw(SYSCALL_CONTEXT_PUSH, VERSION, address, 0), EFAULT);
        assert_eq!(raw(SYSCALL_CONTEXT_QUERY, VERSION, 0, address), EFAULT);
        good.request_ptr = address as u64;
        good.request_len = 1;
        assert_eq!(raw_push(&good), EFAULT);
        good.request_len = 0;
    }
    assert_eq!(raw(SYSCALL_CONTEXT_QUERY, VERSION, 0, base), EFAULT);
    assert_eq!(
        raw(
            SYSCALL_CONTEXT_QUERY,
            VERSION,
            0,
            check_pointers as *const () as usize
        ),
        EFAULT
    );
    let mut working = user_lib::agent_runtime_abi::WorkingContextInfo::default();
    assert_eq!(user_lib::working_context(&mut working), 0);
    let working_edge = (working.base + working.size - 8) as *mut u64;
    let edge_before = 0x518a_a311_u64;
    // The final word of Working Context is writable, followed by a guard page.
    unsafe { working_edge.write_volatile(edge_before) };
    assert_eq!(
        raw(SYSCALL_CONTEXT_QUERY, VERSION, 0, working_edge as usize),
        EFAULT
    );
    assert_eq!(unsafe { working_edge.read_volatile() }, edge_before);
    good.request_ptr = c"valid".as_ptr() as u64;
    good.request_len = 5;
    good.result_ptr = (end - 8) as u64;
    good.result_len = 16;
    assert_eq!(raw_push(&good), EFAULT);
    good.result_len = CONTEXT_SUMMARY_MAX as u32 + 1;
    assert_eq!(raw_push(&good), EINVAL);
    good.request_len = CONTEXT_SUMMARY_MAX as u32 + 1;
    good.result_len = 0;
    assert_eq!(raw_push(&good), EINVAL);
    assert_eq!(
        context_push(&[0; CONTEXT_SUMMARY_MAX + 1], b"", 0),
        Err(EINVAL)
    );
    assert_eq!(
        context_push(b"", &[0; CONTEXT_SUMMARY_MAX + 1], 0),
        Err(EINVAL)
    );
    good.request_len = 5;
    good.reserved = 1;
    assert_eq!(raw_push(&good), EINVAL);

    for syscall in [
        SYSCALL_CONTEXT_PUSH,
        SYSCALL_CONTEXT_QUERY,
        SYSCALL_CONTEXT_ROLLBACK,
        SYSCALL_CONTEXT_CLEAR,
    ] {
        assert_eq!(raw(syscall, VERSION + 1, 0, 0), EINVAL);
    }
    assert_eq!(raw(SYSCALL_CONTEXT_PUSH, VERSION, 0, 1), EINVAL);
    assert_eq!(raw(SYSCALL_CONTEXT_ROLLBACK, VERSION, 1, 1), EINVAL);
    assert_eq!(raw(SYSCALL_CONTEXT_CLEAR, VERSION, 1, 0), EINVAL);
    assert_eq!(raw(SYSCALL_CONTEXT_CLEAR, VERSION, 0, 1), EINVAL);
    assert_eq!(context_query(Some(0)).unwrap_err(), EINVAL);
    assert_eq!(info(), before);

    let scratch = unsafe { core::ptr::addr_of_mut!(SCRATCH.0).cast::<u8>() };
    assert_eq!(scratch as usize % PAGE, 0);
    let crossing = unsafe { scratch.add(PAGE - 7) };
    let pattern = [0xab; CONTEXT_SUMMARY_MAX];
    unsafe { core::ptr::copy_nonoverlapping(pattern.as_ptr(), crossing, pattern.len()) };
    let args = ContextPushArgs {
        request_ptr: crossing as u64,
        result_ptr: crossing as u64,
        request_len: CONTEXT_SUMMARY_MAX as u32,
        result_len: CONTEXT_SUMMARY_MAX as u32,
        flags: u32::MAX,
        reserved: 0,
    };
    assert_eq!(raw_push(&args), before.next_sequence as isize);
    let pushed = node(before.next_sequence);
    assert_eq!(pushed.request, pattern);
    assert_eq!(pushed.result, pattern);
    assert_eq!(pushed.flags, u32::MAX);
    unsafe { crossing.cast::<ContextPushArgs>().write_unaligned(args) };
    assert_eq!(
        raw(SYSCALL_CONTEXT_PUSH, VERSION, crossing as usize, 0),
        before.next_sequence as isize + 1
    );
    assert_eq!(
        raw(
            SYSCALL_CONTEXT_QUERY,
            VERSION,
            before.next_sequence as usize,
            crossing as usize
        ),
        0
    );
    let across = unsafe { crossing.cast::<ContextPathInfo>().read_unaligned() };
    assert_eq!(
        across,
        *context_query(Some(before.next_sequence)).unwrap().info()
    );
    assert_eq!(context_clear(), Ok(()));
}

fn check_fifo(tag: u8) {
    let initial = info();
    let capacity = initial.capacity as u64;
    let writes = capacity * 13 + 19;
    let first = initial.next_sequence;
    let exclusive_end = first + writes;
    for sequence in first..exclusive_end {
        assert_eq!(
            context_push(&[tag], &sequence.to_le_bytes(), 0),
            Ok(sequence)
        );
    }
    let snapshot = context_query(None).unwrap();
    assert_eq!(snapshot.info().count as u64, capacity);
    assert_eq!(snapshot.info().head as u64, (writes - capacity) % capacity);
    assert_eq!(snapshot.info().version, initial.version + writes);
    let active_start = exclusive_end - capacity;
    assert_eq!(context_query(Some(active_start - 1)).unwrap_err(), ENOENT);
    assert_eq!(context_rollback(active_start - 1), Err(ENOENT));
    for (sequence, entry) in (active_start..exclusive_end).zip(snapshot.iter()) {
        let entry = entry.unwrap();
        assert_eq!(entry.sequence, sequence);
        assert_eq!(entry.request[0], tag);
        assert_eq!(&entry.result[..8], &sequence.to_le_bytes());
    }

    let oldest = node(active_start);
    let invalid = ContextPushArgs {
        request_ptr: 0,
        request_len: 1,
        ..Default::default()
    };
    assert_eq!(raw_push(&invalid), EFAULT);
    assert_eq!(&info(), snapshot.info());
    assert_eq!(node(active_start), oldest);

    let pivot = active_start + capacity / 2;
    assert_eq!(context_rollback(pivot), Ok(()));
    assert_eq!(info().count as u64, capacity / 2 + 1);
    assert_eq!(context_query(Some(pivot + 1)).unwrap_err(), ENOENT);
    assert_eq!(context_push(&[tag], b"gap", 0), Ok(exclusive_end));
    assert_eq!(node(exclusive_end).request[0], tag);
    assert_eq!(info().next_sequence, exclusive_end + 1);
    let after_gap = context_query(None).unwrap();
    assert_eq!(after_gap.info().count as u64, capacity / 2 + 2);
    let mut entries = after_gap.iter();
    for sequence in active_start..=pivot {
        assert_eq!(entries.next().unwrap().unwrap().sequence, sequence);
    }
    assert_eq!(entries.next().unwrap().unwrap().sequence, exclusive_end);
    assert!(entries.next().is_none());
    println!(
        "[context-smoke] pages={} capacity={} pushes={} FIFO and wrap PASS",
        initial.size as usize / PAGE,
        capacity,
        writes
    );
}

fn check_lifecycle() {
    let initial = info();
    let last = node(initial.next_sequence - 1);
    let base = initial.base as usize;
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    assert_eq!(raw(59, base, 0, 0), EFAULT);
    assert_eq!(write(fds[1], &[0x41]), 1);
    assert_eq!(raw(63, fds[0], base, 1), EFAULT);
    let mut value = [0];
    assert_eq!(read(fds[0], &mut value), 1);
    assert_eq!(value, [0x41]);
    let oldest_request = base
        + initial.head as usize * size_of::<ContextNode>()
        + core::mem::offset_of!(ContextNode, request);
    assert_eq!(raw(64, fds[1], oldest_request, 1), 1);
    assert_eq!(read(fds[0], &mut value), 1);
    assert_eq!(value, [last.request[0]]);
    assert_eq!(raw(64, fds[1], base - 1, 2), EFAULT);
    for fd in fds {
        assert_eq!(close(fd), 0);
    }

    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        // A hardware store to a Context page must raise a user page fault.
        unsafe { asm!("sb zero, 0({base})", base = in(reg) base, options(nostack)) };
        panic!("context store succeeded");
    }
    join(child, -11);
    assert_eq!(info(), initial);
    assert_eq!(node(last.sequence), last);

    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        assert_eq!(info(), initial);
        assert_eq!(node(last.sequence), last);
        assert_eq!(context_clear(), Ok(()));
        assert_eq!(context_query(Some(last.sequence)).unwrap_err(), ENOENT);
        assert_eq!(direct(&initial, initial.head).sequence, 0);
        let sequence = context_push(b"fork only", b"", 0).unwrap();
        assert_eq!(sequence, initial.next_sequence);
        let args = [core::ptr::null()];
        assert!(exec("context_missing\0", &args) < 0);
        assert_eq!(node(sequence).request_len, 9);
        let exec_mode = if initial.capacity == 8 {
            c"exec-reset-min"
        } else {
            c"exec-reset-max"
        };
        let args = [
            c"context_smoke".as_ptr().cast(),
            exec_mode.as_ptr().cast(),
            core::ptr::null(),
        ];
        panic!("context exec returned {}", exec("context_smoke\0", &args));
    }
    join(child, 0);
    assert_eq!(info(), initial);
    assert_eq!(node(last.sequence), last);
    assert_eq!(
        context_query(Some(initial.next_sequence)).unwrap_err(),
        ENOENT
    );
    println!("[context-smoke] write protection, fork isolation and exec PASS");
}

fn worker(agent: AgentInfo) -> i32 {
    let initial = info();
    assert_empty(&initial, &agent);
    let tag = agent.context_pages as u8;
    assert_eq!(context_push(&[tag], b"private", 0), Ok(1));
    // The controller verifies both Agents hold sequence 1 during this window.
    sleep(if agent.context_pages == 1 { 1000 } else { 2000 });
    assert_eq!(node(1).request[0], tag);
    assert_eq!(agent_info(0).context_count, 1);
    check_history(tag);
    check_pointers();
    check_fifo(tag);
    check_lifecycle();
    0
}

fn controller() -> i32 {
    let mut output = ContextPathInfo::default();
    let args = ContextPushArgs::default();
    assert_eq!(raw_push(&args), EACCES);
    assert_eq!(
        raw(
            SYSCALL_CONTEXT_QUERY,
            VERSION,
            0,
            core::ptr::from_mut(&mut output) as usize
        ),
        EACCES
    );
    assert_eq!(raw(SYSCALL_CONTEXT_ROLLBACK, VERSION, 1, 0), EACCES);
    assert_eq!(raw(SYSCALL_CONTEXT_CLEAR, VERSION, 0, 0), EACCES);
    assert_eq!(
        sys_agent_create("context_smoke", AgentType::Worker, 17),
        EINVAL
    );

    println!("[context-smoke] ordinary process access denied and quota checked");
    let min = sys_agent_create("context_smoke", AgentType::Worker, 1);
    let max = sys_agent_create("context_smoke", AgentType::Worker, 16);
    assert!(min > 0 && max > 0);
    let mut domains = [AgentDomainInfo::default(); 2];
    let deadline = get_time() + 5000;
    loop {
        let min_info = agent_info(min as usize);
        let max_info = agent_info(max as usize);
        assert_eq!(min_info.context_base, max_info.context_base);
        assert_eq!((min_info.context_pages, max_info.context_pages), (1, 16));
        if min_info.context_count == 1 && max_info.context_count == 1 {
            break;
        }
        assert!(get_time() < deadline, "Agents did not both publish");
        sleep(5);
    }
    for (pid, domain) in [min, max].into_iter().zip(&mut domains) {
        assert_eq!(sys_agent_domain_info(pid as usize, domain), 0);
    }
    assert_ne!(domains[0].domain_id, domains[1].domain_id);
    println!("[context-smoke] both Agents reached sequence 1 in distinct Domains");
    for (pid, domain) in [min, max].into_iter().zip(domains) {
        join(pid, 0);
        assert_eq!(sys_agent_domain_release(domain.domain_id), 0);
    }
    println!("[context-smoke] two live Agents at the same virtual base kept distinct payloads");
    println!("[context-smoke] PASS");
    0
}

#[unsafe(no_mangle)]
fn main(_argc: usize, argv: &[&str]) -> i32 {
    let mut agent = AgentInfo::default();
    match (sys_agent_info(0, &mut agent), argv.get(1).copied()) {
        (EINVAL, _) => controller(),
        (0, Some(mode @ ("exec-reset-min" | "exec-reset-max"))) => {
            assert_eq!(agent.pid, getpid() as usize);
            assert_eq!(agent.agent_type, AgentType::Worker as u32);
            assert_eq!(
                agent.context_pages,
                if mode == "exec-reset-min" { 1 } else { 16 }
            );
            let mut domain = AgentDomainInfo::default();
            assert_eq!(sys_agent_domain_info(0, &mut domain), 0);
            assert_eq!(domain.member_count, 2);
            assert_ne!(domain.primary_pid, agent.pid);
            assert_empty(&info(), &agent);
            assert_eq!(context_push(b"new image", b"", 0), Ok(1));
            exit(0);
        }
        (0, _) => worker(agent),
        (error, _) => panic!("unexpected AgentInfo status {}", error),
    }
}
