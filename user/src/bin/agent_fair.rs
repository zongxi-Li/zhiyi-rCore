#![no_std]
#![no_main]
//! Same program acts as the ordinary controller and two sized Agent teams.
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, collab::cpu, fork, get_time, println, sys_agent_create,
    sys_agent_domain_info, sys_agent_domain_release, sys_agent_info, waitpid, yield_,
};

fn join(pid: isize) {
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
}
fn busy(ms: isize) {
    let end = get_time() + ms;
    let mut v = 7u64;
    while get_time() < end {
        for _ in 0..30000 {
            v = core::hint::black_box(v.wrapping_mul(17).wrapping_add(9));
        }
        yield_();
    }
}
fn team(size: usize) {
    let mut children = [0; 7];
    for item in &mut children[..size - 1] {
        *item = fork();
        assert!(*item >= 0);
        if *item == 0 {
            busy(1450);
            return;
        }
    }
    busy(1450);
    for pid in &children[..size - 1] {
        join(*pid);
    }
}
fn start(kind: AgentType) -> (isize, AgentDomainInfo) {
    let pid = sys_agent_create("agent_fair", kind, 1);
    assert!(pid > 0);
    let mut d = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(pid as usize, &mut d), 0);
    (pid, d)
}
fn sample(a: &AgentDomainInfo, b: &AgentDomainInfo) -> [u64; 3] {
    [
        cpu(a.domain_id, a.generation, 0).unwrap()[0],
        cpu(b.domain_id, b.generation, 0).unwrap()[0],
        cpu(0, 0, 0).unwrap()[0],
    ]
}
fn measure(a: &AgentDomainInfo, b: &AgentDomainInfo, weight: u64) {
    let base = sample(a, b);
    busy(400);
    let end = sample(a, b);
    let delta: [u64; 3] = core::array::from_fn(|i| end[i] - base[i]);
    let total = delta.iter().sum::<u64>();
    let shares = delta.map(|n| n * 1000 / total);
    println!(
        "CPU_SAMPLE weight={} one={} eight={} ordinary={} ticks={}",
        weight, shares[0], shares[1], shares[2], total
    );
    assert!(shares.iter().all(|&s| s > 0));
    if cpu(0, 0, 0).unwrap()[5] != 0 {
        for (n, w) in shares.iter().zip([weight, 1, 1]) {
            assert!(n.abs_diff(1000 * w / (weight + 2)) < 90);
        }
    }
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) == 0 {
        assert_eq!(cpu(0, 0, 2), Err(-13));
        team(if info.agent_type == AgentType::Worker as u32 {
            8
        } else {
            1
        });
        return 0;
    }
    let (p, a) = start(AgentType::General);
    let (q, b) = start(AgentType::Worker);
    let limit = get_time() + 350;
    let mut live = b;
    while live.member_count != 8 {
        assert!(get_time() < limit);
        yield_();
        assert_eq!(sys_agent_domain_info(q as usize, &mut live), 0);
    }
    assert_eq!(cpu(a.domain_id, a.generation + 1, 2), Err(-116));
    assert_eq!(cpu(a.domain_id, a.generation, 17), Err(-22));
    measure(&a, &b, 1);
    if cpu(0, 0, 0).unwrap()[5] != 0 {
        assert_eq!(cpu(a.domain_id, a.generation, 2).unwrap()[2], 2);
        measure(&a, &b, 2);
    }
    for (pid, d) in [(p, a), (q, b)] {
        join(pid);
        assert_eq!(sys_agent_domain_release(d.domain_id), 0);
        assert_eq!(cpu(d.domain_id, d.generation, 0), Err(-2));
    }
    println!("CPU_VERIFY domains=2 released=2");
    0
}
