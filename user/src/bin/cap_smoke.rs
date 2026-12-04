#![no_std]
#![no_main]

use user_lib::capability::{
    CapabilityInfo, CapabilityOp as Op, CapabilityRequest as Req, DELEGATE, QUERY_DOMAIN,
    ROTATE_DOMAIN, capability_call as cap,
};
use user_lib::{
    AgentDomainInfo, AgentDomainState, AgentType, SignalFlags, exit, fork, get_time, getpid, kill,
    pipe, println, read, sleep, sys_agent_create, sys_agent_domain_info,
    sys_agent_domain_info_by_id, sys_agent_domain_release, waitpid, write, yield_,
};

const ENOENT: isize = -2;
const EACCES: isize = -13;
const EINVAL: isize = -22;
const EOVERFLOW: isize = -75;
const ETIMEDOUT: isize = -110;
const EALREADY: isize = -114;
const ESTALE: isize = -116;
const ECANCELED: isize = -125;

fn until<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = get_time() + 10_000;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(get_time() < deadline, "capability transition timed out");
        yield_();
    }
}

fn self_domain() -> AgentDomainInfo {
    let mut info = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(0, &mut info), 0);
    info
}

fn owned_domain(id: u64) -> AgentDomainInfo {
    let mut info = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info_by_id(id, &mut info), 0);
    info
}

fn pair() -> [usize; 2] {
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    fds
}

fn send(fd: usize, word: u64) {
    assert_eq!(write(fd, &word.to_le_bytes()), 8);
}

fn receive(fd: usize) -> u64 {
    let mut bytes = [0; 8];
    assert_eq!(read(fd, &mut bytes), 8);
    u64::from_le_bytes(bytes)
}

fn join(pid: isize, expected: i32) {
    let mut status = 0;
    assert_eq!(waitpid(pid as usize, &mut status), pid);
    assert_eq!(status, expected);
}

fn next_handle() -> u64 {
    until(|| {
        let result = cap(Op::Next, &Req::default());
        if result == ENOENT {
            None
        } else {
            assert!(result > 0);
            Some(result as u64)
        }
    })
}

fn create_cap(id: u64, generation: u64, rights: u64) -> isize {
    cap(
        Op::Create,
        &Req {
            domain_id: id,
            generation,
            rights,
            lease_ms: 50_000,
            ..Req::default()
        },
    )
}

fn subject(id: u64, pid: isize) -> u64 {
    let result = cap(
        Op::Subject,
        &Req {
            domain_id: id,
            target_pid: pid as u64,
            ..Req::default()
        },
    );
    assert!(result > 0);
    result as u64
}

fn delegate(handle: u64, rights: u64, lease_ms: u64, pid: isize, instance: u64) -> isize {
    cap(
        Op::Delegate,
        &Req {
            handle,
            rights,
            lease_ms,
            target_pid: pid as u64,
            target_instance: instance,
            ..Req::default()
        },
    )
}

fn grant(handle: u64, rights: u64, lease_ms: u64, pid: isize, instance: u64) -> u64 {
    let result = delegate(handle, rights, lease_ms, pid, instance);
    assert!(result > 0, "delegate returned {}", result);
    result as u64
}

fn inspect(handle: u64, info: &mut CapabilityInfo) -> isize {
    cap(
        Op::Info,
        &Req {
            handle,
            output: core::ptr::from_mut(info) as u64,
            ..Req::default()
        },
    )
}

fn query(handle: u64, id: u64, generation: u64) -> isize {
    let mut info = AgentDomainInfo::default();
    let result = cap(
        Op::QueryDomain,
        &Req {
            handle,
            domain_id: id,
            generation,
            output: core::ptr::from_mut(&mut info) as u64,
            ..Req::default()
        },
    );
    if result == 0 {
        assert_eq!(info.domain_id, id);
        assert_eq!(info.generation, generation);
    }
    result
}

fn rotate(handle: u64, domain_id: u64, generation: u64) -> isize {
    cap(
        Op::Rotate,
        &Req {
            handle,
            domain_id,
            generation,
            ..Req::default()
        },
    )
}

fn revoke(handle: u64) -> isize {
    cap(
        Op::Revoke,
        &Req {
            handle,
            ..Req::default()
        },
    )
}

fn worker(id: u64, input: usize, output: usize) -> ! {
    assert_eq!(cap(Op::Next, &Req::default()), ENOENT);
    send(output, 1);
    let good = receive(input);
    let limited = receive(input);
    let expiring = receive(input);
    let stale = receive(input);
    let attenuated = receive(input);
    assert_eq!(query(good, id, 1), 0);
    assert_eq!(rotate(good, id, 1), EACCES);
    assert_eq!(query(good, id + 1, 1), EACCES);
    assert_eq!(query(good, id, 2), ESTALE);
    assert_eq!(query(u64::MAX, id, 1), ENOENT);
    assert_eq!(query(limited, id, 1), EACCES);
    let mut info = CapabilityInfo::default();
    assert_eq!(inspect(good, &mut info), 0);
    assert_eq!(
        (info.version, info.rights, info.delegation_depth),
        (1, QUERY_DOMAIN, 3)
    );

    let instance = subject(id, getpid());
    assert_eq!(
        delegate(good, QUERY_DOMAIN | DELEGATE, 500, getpid(), instance),
        EACCES
    );
    let depth3 = grant(limited, DELEGATE, 10_000, getpid(), instance);
    let depth4 = grant(depth3, DELEGATE, 5_000, getpid(), instance);
    assert_eq!(
        delegate(depth4, DELEGATE, 1_000, getpid(), instance),
        EOVERFLOW
    );
    assert_eq!(revoke(depth3), 0);
    assert_eq!(inspect(depth4, &mut info), ECANCELED);
    assert_eq!(
        cap(
            Op::Restrict,
            &Req {
                handle: attenuated,
                rights: QUERY_DOMAIN | DELEGATE,
                ..Req::default()
            }
        ),
        EACCES
    );
    assert_eq!(
        cap(
            Op::Restrict,
            &Req {
                handle: attenuated,
                ..Req::default()
            }
        ),
        0
    );
    assert_eq!(query(attenuated, id, 1), EACCES);

    sleep(250);
    assert_eq!(query(expiring, id, 1), ETIMEDOUT);
    send(output, 1);
    assert_eq!(receive(input), 1);
    assert_eq!(query(good, id, 1), ECANCELED);
    assert_eq!(rotate(good, id, 1), ECANCELED);
    assert_eq!(
        delegate(good, QUERY_DOMAIN, 500, getpid(), instance),
        ECANCELED
    );
    println!("[capability-smoke] delegated query and revocation verified");
    send(output, 1);

    let rotation = receive(input);
    assert_eq!(rotate(rotation, id, 1), 2);
    let current = receive(input);
    assert_eq!(self_domain().generation, 2);
    assert_eq!(query(stale, id, 1), ESTALE);
    assert_eq!(query(current, id, 2), 0);
    send(output, 1);

    until(|| (self_domain().primary_pid == 0).then_some(()));
    assert_eq!(query(current, id, 2), ENOENT);
    println!("[capability-smoke] epoch fencing and parent-exit cleanup verified");
    exit(0);
}

fn primary(id: u64) -> ! {
    assert_eq!(create_cap(id, 1, QUERY_DOMAIN), EACCES);
    assert_eq!(
        cap(
            Op::Rotate,
            &Req {
                domain_id: id,
                generation: 1,
                ..Req::default()
            }
        ),
        EACCES
    );
    assert_eq!(
        sys_agent_domain_info_by_id(id, &mut AgentDomainInfo::default()),
        EACCES
    );
    let parent = next_handle();
    let [worker_in, parent_out] = pair();
    let [parent_in, worker_out] = pair();
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        worker(id, worker_in, worker_out);
    }
    assert_eq!(receive(parent_in), 1);
    let instance = subject(id, pid);
    assert_eq!(
        delegate(parent, QUERY_DOMAIN, 55_000, pid, instance),
        EACCES
    );
    assert_eq!(
        delegate(parent, QUERY_DOMAIN, 500, pid, instance + 1),
        ESTALE
    );
    let own_instance = subject(id, getpid());
    let intermediary = grant(
        parent,
        QUERY_DOMAIN | DELEGATE,
        30_000,
        getpid(),
        own_instance,
    );
    let good = grant(intermediary, QUERY_DOMAIN, 20_000, pid, instance);
    for handle in [
        good,
        grant(parent, DELEGATE, 20_000, pid, instance),
        grant(parent, QUERY_DOMAIN, 200, pid, instance),
        grant(parent, QUERY_DOMAIN, 20_000, pid, instance),
        grant(parent, QUERY_DOMAIN, 20_000, pid, instance),
    ] {
        send(parent_out, handle);
    }
    assert_eq!(receive(parent_in), 1);
    assert_eq!(
        revoke(good),
        ENOENT,
        "recipient handles belong to the Worker space"
    );
    assert_eq!(revoke(intermediary), 0);
    assert_eq!(revoke(intermediary), EALREADY);
    send(parent_out, 1);
    assert_eq!(receive(parent_in), 1);

    // A second live Worker signals the owner that the pre-rotation tests ended.
    let marker = fork();
    assert!(marker >= 0);
    if marker == 0 {
        until(|| (self_domain().generation == 2).then_some(()));
        exit(0);
    }
    send(
        parent_out,
        grant(parent, ROTATE_DOMAIN, 20_000, pid, instance),
    );
    join(marker, 0);
    assert_eq!(inspect(parent, &mut CapabilityInfo::default()), ESTALE);
    let current = next_handle();
    send(
        parent_out,
        grant(current, QUERY_DOMAIN, 20_000, pid, instance),
    );
    assert_eq!(receive(parent_in), 1);
    exit(0);
}

fn owner() -> i32 {
    let pid = sys_agent_create("cap_smoke", AgentType::General, 8);
    assert!(pid > 0);
    let mut info = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(pid as usize, &mut info), 0);
    let id = info.domain_id;
    let root = create_cap(id, 1, QUERY_DOMAIN | DELEGATE | ROTATE_DOMAIN);
    assert!(root > 0);
    assert_eq!(create_cap(id, 1, 8), EINVAL);
    // A second real Domain supplies a live cross-Domain delegation target.
    let outsider = sys_agent_create("cap_smoke", AgentType::General, 8);
    assert!(outsider > 0);
    let mut other = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(outsider as usize, &mut other), 0);
    let other_subject = subject(other.domain_id, outsider);
    assert_eq!(
        delegate(root as u64, QUERY_DOMAIN, 500, outsider, other_subject),
        EACCES
    );
    assert_eq!(query(root as u64, other.domain_id, 1), EACCES);
    assert_eq!(kill(outsider as usize, SignalFlags::SIGINT.bits()), 0);
    join(outsider, -2);
    assert_eq!(sys_agent_domain_release(other.domain_id), 0);

    let instance = subject(id, pid);
    grant(
        root as u64,
        QUERY_DOMAIN | DELEGATE | ROTATE_DOMAIN,
        40_000,
        pid,
        instance,
    );
    until(|| (owned_domain(id).generation == 2).then_some(()));
    assert_eq!(revoke(root as u64), ESTALE);
    assert_eq!(query(root as u64, id, 1), ESTALE);
    let root2 = create_cap(id, 2, QUERY_DOMAIN | DELEGATE);
    assert!(root2 > 0);
    grant(root2 as u64, QUERY_DOMAIN | DELEGATE, 40_000, pid, instance);
    join(pid, 0);
    until(|| (owned_domain(id).member_count == 0).then_some(()));
    assert_eq!(owned_domain(id).state, AgentDomainState::Completed as u32);
    assert_eq!(sys_agent_domain_release(id), 0);
    assert_eq!(
        inspect(root2 as u64, &mut CapabilityInfo::default()),
        ENOENT
    );
    println!("[capability-smoke] PASS");
    0
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut info = AgentDomainInfo::default();
    match sys_agent_domain_info(0, &mut info) {
        0 => primary(info.domain_id),
        EINVAL => owner(),
        error => panic!("unexpected Domain query result {}", error),
    }
}
