#![no_std]
#![no_main]

extern crate alloc;
use alloc::vec;
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, ContextNode,
    agent_runtime_abi::*,
    capability::{CapabilityOp, CapabilityRequest, capability_call},
    collab::*,
    context_clear, context_push, context_query, fork, pipe, println, read, sleep, sys_agent_create,
    sys_agent_domain_info, sys_agent_domain_release, sys_agent_info,
    tool::{self, Argument::Number},
    waitpid, write,
};

fn peer(pid: isize) -> u64 {
    let mut buf = vec![0; TOOL_MAX_OUTPUT];
    let reply = tool::call(QUERY_AGENT, 0, &[Number(pid as u64)], &mut buf).unwrap();
    assert_eq!(reply.error, 0);
    le_u64(reply.data, 8).unwrap()
}
fn wait(pid: isize) {
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
}
fn handle() -> u64 {
    for _ in 0..200 {
        let rc = capability_call(CapabilityOp::Next, &CapabilityRequest::default());
        if rc > 0 {
            return rc as u64;
        }
        sleep(5);
    }
    panic!("missing snapshot grant")
}
fn verify(cap: u64) -> usize {
    let [base, size, head, count, _, next] = snapshot_attach(cap).unwrap();
    assert_eq!(size, 8 * 4096);
    assert_eq!(count, 1);
    let address = base as usize + head as usize * size_of::<ContextNode>();
    // This test inspects a live read-only mapping before the synchronization barrier.
    let node = unsafe { (address as *const ContextNode).read_volatile() };
    assert_eq!(node.sequence + 1, next);
    assert_eq!(&node.request[..node.request_len as usize], b"frozen");
    assert_eq!(snapshot_attach(cap), Err(-16));
    address
}
// Copy from an untrusted virtual address through the checked write syscall.
// No Rust reference is formed for a stale or intentionally absent mapping.
fn probe(address: usize) -> isize {
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    let mut rc = fds[1] as isize;
    unsafe {
        core::arch::asm!("ecall",inlateout("a0")rc,in("a1")address,in("a2")1usize,in("a7")64usize);
    }
    user_lib::close(fds[0]);
    user_lib::close(fds[1]);
    rc
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut info = AgentInfo::default();
    assert_eq!(sys_agent_info(0, &mut info), 0);
    if info.agent_type == AgentType::Worker as u32 {
        let cap = handle();
        let base = verify(cap);
        assert_eq!(probe(base), 1);
        // Copying into a snapshot must fail even for a kernel-mediated write.
        let mut fds = [0; 2];
        assert_eq!(pipe(&mut fds), 0);
        assert_eq!(write(fds[1], &[42]), 1);
        let mut rc = fds[0] as isize;
        unsafe {
            core::arch::asm!("ecall",inlateout("a0")rc,in("a1")base,in("a2")1usize,in("a7")63usize);
        }
        assert_eq!(rc, -14);
        user_lib::close(fds[0]);
        user_lib::close(fds[1]);
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            assert_eq!(probe(base), -14);
            assert!(snapshot_attach(cap).is_err());
            return 0;
        }
        wait(child);
        snapshot_detach().unwrap();
        assert_eq!(probe(base), -14);
        verify(cap);
        sleep(700);
        assert_eq!(probe(base), -14);
        assert!(snapshot_attach(cap).is_err());
        return 0;
    }
    if stats().is_ok() {
        for _ in 0..17 {
            context_push(b"fault-check", b"value", 0).unwrap();
        }
        let held = snapshot_create().unwrap();
        let old = *context_query(None).unwrap().info();
        for k in 1..=3 {
            fail_cow_at(k).unwrap();
            assert_eq!(context_clear(), Err(-12));
            assert_eq!(*context_query(None).unwrap().info(), old);
            for node in context_query(None).unwrap().iter() {
                assert_eq!(&node.unwrap().request[..11], b"fault-check");
            }
        }
        fail_cow_at(1).unwrap();
        let mut out = vec![0; TOOL_MAX_OUTPUT];
        let create = [tool::Argument::Text("preflight")];
        assert_eq!(tool::call(FS_CREATE, 0, &create, &mut out).err(), Some(-12));
        assert_eq!(
            tool::call(FS_CREATE, 0, &create, &mut out).unwrap().error,
            0
        );
        snapshot_release(held).unwrap();
        context_clear().unwrap();
        println!("SNAPSHOT_FAULT stages=3 tool_preflight=ok");
    }
    let seq = context_push(b"frozen", b"source", 0).unwrap();
    let id = snapshot_create().unwrap();
    let mut extra = [0; 3];
    for item in &mut extra {
        *item = snapshot_create().unwrap();
    }
    assert_eq!(snapshot_create(), Err(-28));
    for item in extra {
        snapshot_release(item).unwrap();
    }
    context_clear().unwrap();
    let fresh = context_push(b"current", b"later", 0).unwrap();
    let branch = snapshot_branch(id).unwrap() as isize;
    if branch == 0 {
        assert_eq!(context_query(None).unwrap().info().count, 1);
        assert!(context_query(Some(seq)).is_ok());
        assert!(context_query(Some(fresh)).is_err());
        assert_eq!(snapshot_release(id), Err(-2));
        context_push(b"branch", b"", 0).unwrap();
        return 0;
    }
    wait(branch);
    assert!(context_query(Some(seq)).is_err());
    assert!(context_query(Some(fresh)).is_ok());
    let pid = sys_agent_create("agent_snapshot", AgentType::Worker, 1);
    assert!(pid > 0);
    let mut domain = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(pid as usize, &mut domain), 0);
    let instance = peer(pid);
    assert_eq!(snapshot_grant(id, pid as u64, instance + 1, 500), Err(-116));
    snapshot_grant(id, pid as u64, instance, 500).unwrap();
    wait(pid);
    assert_eq!(sys_agent_domain_release(domain.domain_id), 0);
    let mut ack = [0; 2];
    let mut resume = [0; 2];
    assert_eq!(pipe(&mut ack), 0);
    assert_eq!(pipe(&mut resume), 0);
    let reader = fork();
    assert!(reader >= 0);
    if reader == 0 {
        let granted = handle();
        let address = verify(granted);
        assert_eq!(write(ack[1], &[1]), 1);
        assert_eq!(read(resume[0], &mut [0]), 1);
        assert_eq!(probe(address), -14);
        assert!(snapshot_attach(granted).is_err());
        return 0;
    }
    let grant = snapshot_grant(id, reader as u64, peer(reader), 3000).unwrap();
    assert_eq!(read(ack[0], &mut [0]), 1);
    assert_eq!(
        capability_call(
            CapabilityOp::Revoke,
            &CapabilityRequest {
                handle: grant,
                ..Default::default()
            }
        ),
        0
    );
    assert_eq!(write(resume[1], &[1]), 1);
    wait(reader);
    snapshot_release(id).unwrap();
    assert_eq!(snapshot_branch(id), Err(-2));
    println!("SNAPSHOT_VERIFY branch=ok cross_domain=ok expiry=ok revoke=ok quota=ok");
    0
}
