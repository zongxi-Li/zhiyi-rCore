#![no_std]
#![no_main]

use core::arch::asm;
use core::sync::atomic::{AtomicUsize, Ordering};
use user_lib::{
    AgentDomainInfo, AgentDomainState, AgentInfo, AgentType, close, exec, exit, fork, get_time,
    getpid, pipe, println, read, semaphore_create, semaphore_down, sleep, sys_agent_create,
    sys_agent_domain_close, sys_agent_domain_info, sys_agent_domain_info_by_id,
    sys_agent_domain_release, sys_agent_domain_release_fenced, sys_agent_domain_transfer,
    sys_agent_info, sys_agent_process_instance, thread_create, waitpid, waittid, write, yield_,
};

const APP: &str = "agent_lifecycle";
const ESTALE: isize = -116;
const ENOMEM: isize = -12;
const EBUSY: isize = -16;
const ENOENT: isize = -2;
const EACCES: isize = -13;
const SIGILL_EXIT: i32 = -4;
const LONG_SLEEP: usize = 60_000;
static STARTED: AtomicUsize = AtomicUsize::new(0);

fn diagnostic(operation: usize, arg: usize) -> isize {
    let mut result = operation;
    // This syscall exists only in the lifecycle-test kernel.
    unsafe {
        asm!("ecall", inlateout("a0") result, in("a1") arg, in("a7") 4009usize);
    }
    result as isize
}

fn resources() -> [usize; 9] {
    let mut stats = [0; 9];
    assert_eq!(diagnostic(0, stats.as_mut_ptr() as usize), 0);
    stats
}

fn eventually(mut done: impl FnMut() -> bool) {
    let deadline = get_time() + 10_000;
    while !done() {
        assert!(get_time() < deadline, "lifecycle transition timed out");
        yield_();
    }
}

fn assert_resources(expected: [usize; 9]) {
    // Init reaps adopted zombies independently of the Domain transition.
    // Allocator capacity may grow during the first pass, so heap bytes are
    // compared separately after the stress loop warms up.
    eventually(|| {
        let mut observed = resources();
        observed[1] = expected[1];
        observed == expected
    });
}

fn domain(pid: usize) -> AgentDomainInfo {
    let mut info = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(pid, &mut info), 0);
    info
}

fn child_exit(pid: usize, expected: i32) {
    let mut code = 0;
    assert_eq!(waitpid(pid, &mut code), pid as isize);
    assert_eq!(code, expected);
    assert_eq!(waitpid(pid, &mut code), -1);
}

fn pair() -> [usize; 2] {
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    fds
}

fn read_ready(fd: usize) {
    let mut byte = [0];
    assert_eq!(read(fd, &mut byte), 1);
    assert_eq!(byte, [1]);
}

fn illegal_instruction() -> ! {
    unsafe { asm!("unimp", options(noreturn)) }
}

fn set_mode(mode: u8, go: bool) {
    assert_eq!(diagnostic(3, usize::from(mode) | (usize::from(go) << 8)), 0);
}

fn mode() -> u8 {
    let mut command = 0;
    eventually(|| {
        command = diagnostic(2, 0);
        command & 0x100 != 0
    });
    command as u8
}

fn create(mode: u8) -> (usize, AgentDomainInfo) {
    set_mode(mode, false);
    let pid = sys_agent_create(APP, AgentType::General, 8);
    assert!(pid > 0);
    let info = domain(pid as usize);
    assert_eq!(info.generation, 1);
    assert_eq!(info.member_count, 1);
    assert_eq!(info.state, AgentDomainState::Active as u32);
    assert_eq!(info.primary_pid, pid as usize);
    assert_eq!(sys_agent_domain_release_fenced(info.domain_id, 1), EBUSY);
    set_mode(mode, true);
    (pid as usize, info)
}

fn assert_terminal(id: u64, state: AgentDomainState, code: i32) {
    let mut info = AgentDomainInfo::default();
    eventually(|| {
        assert_eq!(sys_agent_domain_info_by_id(id, &mut info), 0);
        info.state == state as u32
    });
    assert_eq!(info.primary_pid, 0);
    assert_eq!(info.member_count, 0);
    assert_eq!(info.has_exit_code, 1);
    assert_eq!(info.last_exit_code, code);
    assert_eq!(sys_agent_domain_release_fenced(id, info.generation), 0);
    assert_eq!(sys_agent_domain_release_fenced(id, info.generation), ENOENT);
    assert_eq!(sys_agent_domain_info_by_id(id, &mut info), ENOENT);
}

fn worker_lifecycle() {
    let [reader, writer] = pair();
    let first = fork();
    assert!(first >= 0);
    if first == 0 {
        read_ready(reader);
        exit(0);
    }
    let first_instance = sys_agent_process_instance(first as usize);
    assert!(first_instance > 0);
    assert_eq!(domain(0).member_count, 2);
    assert_eq!(domain(first as usize).domain_id, domain(0).domain_id);
    assert_eq!(write(writer, &[1]), 1);
    child_exit(first as usize, 0);
    assert_eq!(domain(0).member_count, 1);

    let second = fork();
    assert!(second >= 0);
    if second == 0 {
        read_ready(reader);
        illegal_instruction();
    }
    assert_eq!(second, first, "test must exercise PID reuse");
    let new_instance = sys_agent_process_instance(second as usize);
    assert!(new_instance > first_instance);
    assert_eq!(
        sys_agent_domain_transfer(1, second as usize, first_instance as u64),
        ESTALE
    );
    assert_eq!(domain(0).primary_pid, getpid() as usize);
    assert_eq!(domain(0).member_count, 2);
    assert_eq!(write(writer, &[1]), 1);
    child_exit(second as usize, SIGILL_EXIT);
    let info = domain(0);
    assert_eq!(info.member_count, 1);
    assert_eq!(info.last_exit_code, SIGILL_EXIT);
    assert_eq!(info.state, AgentDomainState::Active as u32);
    assert_eq!(close(reader), 0);
    assert_eq!(close(writer), 0);
}

fn handover() {
    let [reader, writer] = pair();
    let worker = fork();
    assert!(worker >= 0);
    if worker == 0 {
        read_ready(reader);
        let info = domain(0);
        assert_eq!(info.primary_pid, getpid() as usize);
        assert_eq!(info.owner_pid, getpid() as usize);
        assert_eq!(info.generation, 2);
        assert_eq!(info.process_generation, 1);
        let mut by_id = AgentDomainInfo::default();
        assert_eq!(sys_agent_domain_info_by_id(info.domain_id, &mut by_id), 0);
        let instance = sys_agent_process_instance(0) as u64;
        assert_eq!(
            sys_agent_domain_transfer(1, getpid() as usize, instance),
            ESTALE
        );
        assert_eq!(sys_agent_domain_close(info.domain_id, 1), ESTALE);
        assert_eq!(sys_agent_domain_release_fenced(info.domain_id, 1), ESTALE);
        assert_eq!(sys_agent_domain_release(info.domain_id), ESTALE);
        assert_eq!(sys_agent_domain_release_fenced(info.domain_id, 2), EBUSY);
        eventually(|| domain(0).member_count == 1);
        assert_eq!(domain(0).state, AgentDomainState::Active as u32);

        // A Worker admitted in generation 2 survives an explicit close,
        // but both remaining members are blocked from admitting new Workers.
        let [read_end, write_end] = pair();
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            read_ready(read_end);
            assert_eq!(domain(0).process_generation, 2);
            assert_eq!(domain(0).state, AgentDomainState::Closing as u32);
            assert_eq!(fork(), EBUSY);
            exit(0);
        }
        assert_eq!(sys_agent_domain_close(info.domain_id, 2), 0);
        assert_eq!(domain(0).state, AgentDomainState::Closing as u32);
        assert_eq!(domain(0).member_count, 2);
        assert_eq!(fork(), EBUSY);
        assert_eq!(sys_agent_domain_close(info.domain_id, 2), EBUSY);
        assert_eq!(write(write_end, &[1]), 1);
        child_exit(child as usize, 0);
        assert_eq!(domain(0).member_count, 1);
        println!("[agent-domain] handover and generation fencing passed");
        exit(0);
    }
    let instance = sys_agent_process_instance(worker as usize);
    assert!(instance > 0);
    assert_eq!(
        sys_agent_domain_transfer(1, worker as usize, instance as u64),
        0
    );
    let info = domain(0);
    assert_eq!(info.primary_pid, worker as usize);
    assert_eq!(info.owner_pid, worker as usize);
    assert_eq!(info.generation, 2);
    assert_eq!(info.member_count, 2);
    assert_eq!(
        sys_agent_domain_transfer(2, worker as usize, instance as u64),
        EACCES
    );
    assert_eq!(write(writer, &[1]), 1);
    exit(0);
}

fn timer_thread(_: usize) -> ! {
    STARTED.fetch_add(1, Ordering::SeqCst);
    sleep(LONG_SLEEP);
    panic!("canceled timer thread returned to userspace");
}

fn sem_thread(sem: usize) -> ! {
    STARTED.fetch_add(1, Ordering::SeqCst);
    semaphore_down(sem);
    panic!("canceled semaphore thread returned to userspace");
}

fn read_thread(fd: usize) -> ! {
    STARTED.fetch_add(1, Ordering::SeqCst);
    let mut buf = [0];
    let _ = read(fd, &mut buf);
    panic!("canceled reader returned to userspace");
}

fn runnable_thread(_: usize) -> ! {
    STARTED.fetch_add(1, Ordering::SeqCst);
    loop {
        yield_();
    }
}

fn faulting_thread(_: usize) -> ! {
    illegal_instruction()
}

fn short_thread(code: usize) -> ! {
    exit(code as i32);
}

fn grouped_exit(fault: bool) {
    if fault {
        let [reader, writer] = pair();
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            assert_eq!(write(writer, &[1]), 1);
            sleep(LONG_SLEEP);
            panic!("canceled Worker returned to userspace");
        }
        read_ready(reader);
        assert_eq!(domain(0).member_count, 2);
    }

    // An exited thread retains its TID until explicitly reaped.
    let exited = thread_create(short_thread as *const () as usize, 31);
    assert!(exited > 0);
    yield_();
    let sem = semaphore_create(0);
    assert!(sem >= 0);
    let [reader, _writer] = pair();
    for (entry, arg) in [
        (timer_thread as *const () as usize, 0),
        (sem_thread as *const () as usize, sem as usize),
        (read_thread as *const () as usize, reader),
        (read_thread as *const () as usize, 0),
        (runnable_thread as *const () as usize, 0),
    ] {
        let tid = thread_create(entry, arg);
        assert!(tid > 0 && tid != exited);
    }
    assert_eq!(waittid(exited as usize), 31);
    eventually(|| STARTED.load(Ordering::SeqCst) == 5 && diagnostic(4, 0) == 3);
    println!("[agent-domain] all five sibling threads reached their wait paths");
    if fault {
        assert!(thread_create(faulting_thread as *const () as usize, 0) > 0);
        sleep(LONG_SLEEP);
        panic!("fault in sibling should terminate the whole process");
    }
}

fn failed_exec() {
    let mut agent = AgentInfo::default();
    assert_eq!(sys_agent_info(0, &mut agent), 0);
    let context = agent.context_base as *mut u8;
    unsafe { context.write_volatile(0x6a) };
    let before = domain(0);
    let instance = sys_agent_process_instance(0);
    assert_eq!(diagnostic(1, 1), 0);
    assert_eq!(exec("agent_worker\0", &[core::ptr::null()]), ENOMEM);
    assert_eq!(unsafe { context.read_volatile() }, 0x6a);
    assert_eq!(domain(0).domain_id, before.domain_id);
    assert_eq!(sys_agent_process_instance(0), instance);
}

fn creator_exit() {
    let [reader, writer] = pair();
    let creator = fork();
    assert!(creator >= 0);
    if creator == 0 {
        let (_pid, info) = create(b'o');
        assert_eq!(write(writer, &info.domain_id.to_ne_bytes()), 8);
        exit(0);
    }
    let mut bytes = [0; 8];
    assert_eq!(read(reader, &mut bytes), 8);
    child_exit(creator as usize, 0);
    let id = u64::from_ne_bytes(bytes);
    eventually(|| {
        let mut info = AgentDomainInfo::default();
        match sys_agent_domain_info_by_id(id, &mut info) {
            ENOENT => true,
            EACCES => false,
            result => panic!("unexpected orphan query result {}", result),
        }
    });
    assert_eq!(close(reader), 0);
    assert_eq!(close(writer), 0);
}

fn saturation() {
    let mut domains = [0; 64];
    set_mode(b'q', true);
    for id in &mut domains {
        let pid = sys_agent_create(APP, AgentType::General, 1);
        assert!(pid > 0);
        *id = domain(pid as usize).domain_id;
        child_exit(pid as usize, 0);
    }
    let full = resources();
    for _ in 0..3 {
        assert_eq!(sys_agent_create(APP, AgentType::General, 1), ENOMEM);
        assert_resources(full);
    }
    for id in domains {
        assert_terminal(id, AgentDomainState::Completed, 0);
    }
    println!("[agent-domain] registry saturation and rollback passed");
}

fn suite() {
    println!("[agent-domain] running lifecycle cases");
    let baseline = resources();
    let mut warm_heap = 0;
    for pass in 0..3 {
        set_mode(b'q', true);
        for frames_before_failure in [0, 1, 3] {
            assert_eq!(diagnostic(1, frames_before_failure), 0);
            assert_eq!(sys_agent_create(APP, AgentType::General, 8), ENOMEM);
            assert_resources(baseline);
        }
        println!("[agent-domain] context rollback");
        let (pid, info) = create(b'e');
        child_exit(pid, 0);
        assert_terminal(info.domain_id, AgentDomainState::Completed, 0);
        println!("[agent-domain] worker exits and PID reuse");
        let (pid, info) = create(b'n');
        child_exit(pid, 0);
        assert_terminal(info.domain_id, AgentDomainState::Completed, 0);
        println!("[agent-domain] normal thread-group exit");
        let (pid, info) = create(b't');
        child_exit(pid, 0);
        assert_terminal(info.domain_id, AgentDomainState::Completed, 0);
        println!("[agent-domain] fatal thread-group and Worker exit");
        let (pid, info) = create(b'x');
        let mut before_wait = baseline;
        before_wait[7] += 1;
        assert_resources(before_wait);
        child_exit(pid, SIGILL_EXIT);
        assert_terminal(info.domain_id, AgentDomainState::Failed, SIGILL_EXIT);
        println!("[agent-domain] ownership handover");
        let (pid, info) = create(b'h');
        child_exit(pid, 0);
        eventually(|| {
            let mut snapshot = AgentDomainInfo::default();
            match sys_agent_domain_info_by_id(info.domain_id, &mut snapshot) {
                ENOENT => true,
                EACCES => false,
                result => panic!("old owner can still query after handover: {}", result),
            }
        });
        creator_exit();
        assert_resources(baseline);
        let heap = resources()[1];
        if pass == 0 {
            warm_heap = heap;
        } else {
            assert_eq!(heap, warm_heap, "live kernel heap grew after warm-up");
        }
        println!(
            "[agent-domain] cycle {} resources {:?}",
            pass + 1,
            resources()
        );
    }
    saturation();
    assert_resources(baseline);
    println!("[agent-domain] PASS");
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    if sys_agent_domain_info(0, &mut AgentDomainInfo::default()) == -22 {
        if diagnostic(2, 0) == -38 {
            println!("[agent-domain] lifecycle tests require the test kernel");
            return -38;
        }
        suite();
    } else {
        match mode() {
            b'q' => {}
            b'e' => failed_exec(),
            b'n' => worker_lifecycle(),
            b't' => grouped_exit(false),
            b'x' => grouped_exit(true),
            b'h' => handover(),
            b'o' => eventually(|| domain(0).owner_pid == 0),
            other => panic!("unknown fixture mode {}", other),
        }
    }
    0
}
