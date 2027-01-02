//! Guest-only bounded ACG execution. The shell process owns the AgentDomain.
mod executor;
mod fair;
mod graph;
mod plan_probe;
mod probe;
mod profile;
mod worker;
mod workload;

const _: () = assert!(graph::WIDTH <= crate::collab_abi::ACG_MAX_REPLIES);

use crate::{
    AgentDomainInfo, AgentInfo, AgentType, OpenFlags, close, collab, getpid, open, read,
    sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, sys_agent_info, waitpid,
    write,
};
use alloc::{format, string::String};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Policy {
    Original,
    Height,
    Cached,
    Pooled,
    Combined,
    Priority,
    Barrier,
    Control,
    Validate,
    Equal,
    Ranked,
    Profile { selector: u64, prior: u8 },
    Run(u64),
}

impl Policy {
    fn parse(mode: &str) -> Result<Self, isize> {
        Ok(match mode {
            "b1" => Self::Original,
            "b2" => Self::Height,
            "cache" => Self::Cached,
            "pool" => Self::Pooled,
            "both" => Self::Combined,
            "b3" => Self::Priority,
            "k" => Self::Barrier,
            "k0" => Self::Control,
            "kn" => Self::Validate,
            "kf" => Self::Equal,
            "kp" => Self::Ranked,
            "ks" => Self::Run(crate::collab_abi::RUN_FIXED),
            "ka" => Self::Run(crate::collab_abi::RUN_READY),
            "ko" | "kh" | "kw" | "kt" => Self::Profile {
                selector: profile::selector(mode)?,
                prior: 0,
            },
            _ => return Err(-22),
        })
    }
    fn plan(self) -> bool {
        matches!(self, Self::Validate | Self::Equal | Self::Ranked)
    }
    fn experiment(self) -> bool {
        self == Self::Control || self.plan() || matches!(self, Self::Profile { .. } | Self::Run(_))
    }
    fn barrier(self) -> bool {
        self == Self::Barrier || self.experiment()
    }
}

fn config(owner: usize) -> String {
    format!("acg{}.cfg\0", owner)
}

fn check_run(selector: u64) -> Result<(), isize> {
    match collab::wait_run(&[], 0, selector) {
        Err(-22) => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(-5),
    }
}

fn agent(bench: bool) -> Result<(), isize> {
    let mut domain = AgentDomainInfo::default();
    let status = sys_agent_domain_info(0, &mut domain);
    if status != 0 {
        return Err(status);
    }
    let fd = open(&config(domain.owner_pid), OpenFlags::RDONLY);
    if fd < 0 {
        return Err(fd);
    }
    let mut buf = [0; 64];
    let n = read(fd as usize, &mut buf);
    close(fd as usize);
    if n <= 0 || n as usize >= buf.len() {
        return Err(-22);
    }
    let mut args = core::str::from_utf8(&buf[..n as usize])
        .map_err(|_| -22isize)?
        .split_ascii_whitespace();
    let case = args.next().ok_or(-22isize)?;
    let mode = args.next().ok_or(-22isize)?;
    let reps = args
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or(-22isize)?;
    let policy = Policy::parse(mode)?;
    if args.next().is_some() || !(1..=50).contains(&reps) {
        return Err(-22);
    }
    if matches!(policy, Policy::Cached | Policy::Pooled | Policy::Combined) {
        if !bench || !matches!(case, "chain" | "wide" | "strict" | "diamond" | "patrol" | "failure") {
            return Err(-22);
        }
        return executor::series(case, mode, policy, reps);
    }
    if let Policy::Run(selector) = policy {
        check_run(selector)?;
        if case == "probe" && !bench && mode == "ka" {
            return plan_probe::run_probe();
        }
        if bench && matches!(case, "fair" | "fair2") {
            return fair::graphs(mode, policy, domain.owner_pid);
        }
        if !profile::adaptive(case) {
            return Err(-22);
        }
        for i in 0..reps {
            executor::sample(
                case,
                "ks",
                Policy::Run(crate::collab_abi::RUN_FIXED),
                2 * i + 1,
                true,
            )?;
            crate::context_clear()?;
            executor::sample(case, mode, policy, 2 * i + 2, true)?;
            crate::context_clear()?;
        }
        return Ok(());
    }
    if profile::adaptive(case) {
        return Err(-22);
    }
    if matches!(policy, Policy::Profile { .. }) || profile::controlled(case) {
        return profile::run(case, mode, policy, bench, reps);
    }
    if policy.barrier() {
        // Probe even for a chain, whose batches never invoke a barrier.
        let check = if policy.plan() {
            collab::wait_plan(&[], 0, &[], 0)
        } else {
            collab::wait_all(&[], 0)
        };
        match check {
            Err(-22) => (),
            Err(e) => return Err(e),
            Ok(()) => return Err(-5),
        }
    }
    if case == "probe" && mode == "k" && !bench {
        return probe::run();
    }
    if !bench && mode == "kp" {
        match case {
            "probe" => return plan_probe::run(),
            "rotate" => return plan_probe::rotation(),
            _ => (),
        }
    }
    if bench && matches!(case, "fair" | "fair2") {
        return fair::graphs(mode, policy, domain.owner_pid);
    }
    for index in 1..=reps {
        executor::sample(case, mode, policy, index, !bench)?;
    }
    Ok(())
}

pub fn main(args: &[&str], bench: bool) -> i32 {
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) == 0 {
        // The OSCODE shell forks an existing Agent. Its exec child already
        // has a domain and a pipe to the Bridge, but no launcher config file.
        // Only the explicit probe runs here. Agent-created workers have no argv.
        #[cfg(feature = "oscode")]
        if !bench && args == ["acg_demo", "probe", "ka"] {
            return match check_run(crate::collab_abi::RUN_READY)
                .and_then(|_| plan_probe::run_probe())
            {
                Ok(()) => 0,
                Err(e) => {
                    println!("ACG_ERROR code={}", e);
                    1
                }
            };
        }
        if info.agent_type == AgentType::Monitor as u32 {
            crate::sleep(150);
            return 0;
        }
        if bench && info.agent_type == AgentType::Worker as u32 {
            return fair::compete();
        }
        return match agent(bench) {
            Ok(()) => 0,
            Err(e) => {
                println!("ACG_ERROR code={}", e);
                1
            }
        };
    }
    let program = if bench { "acg_bench" } else { "acg_demo" };
    let case = args
        .get(1)
        .copied()
        .unwrap_or(if bench { "wide" } else { "patrol" });
    let mode = args.get(2).copied().unwrap_or("b1");
    let reps = args
        .get(3)
        .copied()
        .unwrap_or(if bench { "5" } else { "1" });
    let cfg = format!("{} {} {}", case, mode, reps);
    if args.len() > if bench { 4 } else { 3 } || cfg.len() >= 64 {
        return 2;
    }
    let fd = open(
        &config(getpid() as usize),
        OpenFlags::CREATE | OpenFlags::WRONLY | OpenFlags::TRUNC,
    );
    if fd < 0 {
        return 2;
    }
    let n = write(fd as usize, cfg.as_bytes());
    close(fd as usize);
    if n != cfg.len() as isize {
        return 2;
    }
    if bench && matches!(case, "fair" | "fair2") {
        if args.len() != 3 {
            return 2;
        }
        return match fair::launch(case, mode) {
            Ok(()) => 0,
            Err(e) => {
                println!("ACG_ERROR code={}", e);
                1
            }
        };
    }
    let pid = sys_agent_create(program, AgentType::General, 8);
    if pid <= 0 {
        println!("ACG_ERROR create={}", pid);
        return 1;
    }
    let mut dom = AgentDomainInfo::default();
    let info = sys_agent_domain_info(pid as usize, &mut dom);
    let rotated = case != "rotate"
        || mode != "kp"
        || bench
        || (info == 0 && plan_probe::rotate(pid as usize, dom).is_ok());
    let mut code = 1;
    let reaped = waitpid(pid as usize, &mut code);
    let release = if info == 0 {
        sys_agent_domain_release(dom.domain_id)
    } else {
        info
    };
    println!(
        "ACG_END case={} mode={} exit={} domain_release={}",
        case, mode, code, release
    );
    if rotated && reaped == pid && code == 0 && release == 0 {
        0
    } else {
        1
    }
}
