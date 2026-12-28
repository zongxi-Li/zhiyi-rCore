//! Two top-level CPU groups, observed by their ordinary process owner.
use super::{Policy, config, executor};
use crate::{
    AgentDomainInfo, AgentType, SignalFlags, collab, context_clear, get_time, kill, sleep,
    sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, waitpid, yield_,
};
use crate::{OpenFlags, close, getpid, open, read, write};

pub fn compete() -> i32 {
    let end = get_time() + 10000;
    let mut x = 1u64;
    while get_time() < end {
        for _ in 0..50000 {
            x = core::hint::black_box(x.wrapping_mul(33).wrapping_add(7));
        }
        yield_();
    }
    1
}

// After reading the arguments, reuse the owner's config for the ready/stop byte.
fn marker(owner: usize, publish: Option<u8>) -> Result<u8, isize> {
    let fd = open(
        &config(owner),
        if publish.is_some() {
            OpenFlags::WRONLY
        } else {
            OpenFlags::RDONLY
        },
    );
    if fd < 0 {
        return Err(fd);
    }
    let mut byte = [0];
    let n = match publish {
        Some(val) => write(fd as usize, &[val]),
        None => read(fd as usize, &mut byte),
    };
    close(fd as usize);
    if n == 1 { Ok(byte[0]) } else { Err(-5) }
}

pub fn graphs(mode: &str, policy: Policy, owner: usize) -> Result<(), isize> {
    if !policy.experiment() {
        return Err(-22);
    }
    let start = collab::metric(2)?;
    let limit = get_time() + 7000;
    let mut runs = 0;
    loop {
        runs += 1;
        let case = if matches!(policy, Policy::Run(_)) {
            "stall"
        } else {
            "wide"
        };
        executor::sample(case, mode, policy, runs, false)?;
        context_clear()?;
        if runs == 1 {
            marker(owner, Some(b'R'))?;
        }
        if marker(owner, None)? == b'S' {
            break;
        }
        if get_time() > limit {
            return Err(-110);
        }
    }
    println!(
        "ACG_LOAD start={} end={} runs={}",
        start,
        collab::metric(2)?,
        runs
    );
    Ok(())
}

struct Team {
    pid: usize,
    dom: AgentDomainInfo,
}
impl Team {
    fn launch(role: AgentType) -> Result<Self, isize> {
        let pid = sys_agent_create("acg_bench", role, 8);
        if pid <= 0 {
            return Err(pid);
        }
        let mut dom = AgentDomainInfo::default();
        let rc = sys_agent_domain_info(pid as usize, &mut dom);
        if rc != 0 {
            kill(pid as usize, SignalFlags::SIGINT.bits());
            waitpid(pid as usize, &mut 0);
            return Err(rc);
        }
        Ok(Self {
            pid: pid as usize,
            dom,
        })
    }
    fn cpu(&self, weight: u64) -> Result<[u64; 6], isize> {
        collab::cpu(self.dom.domain_id, self.dom.generation, weight)
    }
    fn stats(&self, reset: bool) -> Result<[u64; 4], isize> {
        collab::group_stats(self.dom.domain_id, self.dom.generation, reset)
    }
    fn finish(self, stop: bool) -> bool {
        let sent = !stop || kill(self.pid, SignalFlags::SIGINT.bits()) == 0;
        let mut code = 1;
        let reaped = waitpid(self.pid, &mut code) == self.pid as isize;
        let release = sys_agent_domain_release(self.dom.domain_id);
        sent && reaped && release == 0 && code == if stop { -2 } else { 0 }
    }
}

fn measure(a: &Team, b: &Team, weight: u64) -> Result<alloc::string::String, isize> {
    if a.dom.domain_id == b.dom.domain_id || a.cpu(weight)?[5] != 1 {
        return Err(-5);
    }
    let owner = getpid() as usize;
    let limit = get_time() + 3000;
    while marker(owner, None)? != b'R' || b.cpu(0)?[0] == 0 {
        if get_time() > limit {
            return Err(-110);
        }
        yield_();
    }
    sleep(150);
    a.stats(true)?;
    b.stats(true)?;
    let start = collab::metric(2)?;
    let a0 = a.cpu(0)?;
    let b0 = b.cpu(0)?;
    let o0 = collab::cpu(0, 0, 0)?;
    sleep(600);
    let a1 = a.cpu(0)?;
    let b1 = b.cpu(0)?;
    let o1 = collab::cpu(0, 0, 0)?;
    let end = collab::metric(2)?;
    let ga = a.stats(false)?;
    let gb = b.stats(false)?;
    if a1[2] != weight || b1[2] != 1 || a1[0] <= a0[0] || b1[0] <= b0[0] {
        return Err(-5);
    }
    Ok(alloc::format!(
        "ACG_FAIR start={} end={} hz={} a_weight={} b_weight={} a_ticks={} b_ticks={} ordinary_ticks={} a_max_ms={} b_max_ms={} a_dispatch={} b_dispatch={}",
        start,
        end,
        a1[4],
        a1[2],
        b1[2],
        a1[0] - a0[0],
        b1[0] - b0[0],
        o1[0] - o0[0],
        ga[0],
        gb[0],
        a1[1] - a0[1],
        b1[1] - b0[1]
    ))
}

pub fn launch(case: &str, mode: &str) -> Result<(), isize> {
    let weight = if case == "fair2" { 2 } else { 1 };
    let b = Team::launch(AgentType::Worker)?;
    let result = (|| {
        let a = Team::launch(AgentType::General)?;
        let measured = measure(&a, &b, weight);
        let stop = marker(getpid() as usize, Some(b'S'));
        let clean = a.finish(false);
        stop?;
        if clean { measured } else { Err(-5) }
    })();
    let stopped = b.finish(true);
    let line = result?;
    if !stopped {
        return Err(-5);
    }
    println!("{}", line);
    println!(
        "ACG_END case={} mode={} exit=0 domain_release=0 released=2",
        case, mode
    );
    Ok(())
}
