//! One four-child superstep per graph. Always calibrate on a separate neutral
//! graph, including for the controls. The test never sees its own future.
use super::{Policy, executor, plan_probe};
use crate::{collab, collab_abi::*, context_clear};

pub fn adaptive(case: &str) -> bool {
    matches!(case, "stall" | "cpu4")
}

pub fn controlled(case: &str) -> bool {
    matches!(case, "shallow" | "deep" | "flat" | "sleepy")
}

pub fn selector(mode: &str) -> Result<u64, isize> {
    Ok(match mode {
        "ko" => PROFILE_OBSERVE,
        "kh" => PROFILE_HEIGHT,
        "kw" => PROFILE_WORK,
        "kt" => PROFILE_TAIL,
        _ => return Err(-22),
    })
}

pub fn run(case: &str, mode: &str, policy: Policy, bench: bool, reps: usize) -> Result<(), isize> {
    match collab::wait_profile(&[], 0, &[], PROFILE_OBSERVE, 0) {
        Err(-22) => (),
        Err(e) => return Err(e),
        Ok(_) => return Err(-5),
    }
    if case == "probe" && !bench && mode == "kw" {
        return plan_probe::profile_probe();
    }
    if !controlled(case) || !matches!(policy, Policy::Profile { .. } | Policy::Validate) {
        return Err(-22);
    }
    let observe = Policy::Profile {
        selector: PROFILE_OBSERVE,
        prior: 0,
    };
    for i in 0..reps {
        let last = executor::sample(case, "ko", observe, 2 * i + 1, true)?;
        context_clear()?;
        let test = if mode == "kt" {
            Policy::Profile {
                selector: PROFILE_TAIL,
                prior: last,
            }
        } else {
            policy
        };
        executor::sample(case, mode, test, 2 * i + 2, true)?;
        context_clear()?;
    }
    Ok(())
}

pub struct Phase {
    pub release: u64,
    pub trace: JoinProfile,
    pub runtime: Option<alloc::boxed::Box<RunProfile>>,
    pub prior: u8,
    pub commit: u64,
}

impl Phase {
    pub fn report(&self, run: usize, case: &str, mode: &str) -> Result<u8, isize> {
        let t = &self.trace;
        let last = (0..ACG_MAX_REPLIES)
            .max_by_key(|&i| (t.queued[i], t.messages[i]))
            .ok_or(-5isize)?;
        let end = if t.missing == 0 { t.checked } else { t.resumed };
        if (t.missing == 0) != (t.resumed == 0)
            || self.release > t.checked
            || t.checked > end
            || end > self.commit
            || t.queued[last] > end
            || t.queued.iter().any(|&q| q < self.release)
        {
            return Err(-5);
        }
        println!(
            "ACG_PHASE run={} case={} mode={} step=1 batch=30 release={} checked={} missing={} initial={} prior={} q0={} q1={} q2={} q3={} m0={} m1={} m2={} m3={} last={} resumed={} commit={}",
            run,
            case,
            mode,
            self.release,
            t.checked,
            t.missing,
            t.initial,
            self.prior,
            t.queued[0],
            t.queued[1],
            t.queued[2],
            t.queued[3],
            t.messages[0],
            t.messages[1],
            t.messages[2],
            t.messages[3],
            last + 1,
            t.resumed,
            self.commit
        );
        if let Some(data) = &self.runtime {
            for (i, r) in data.lanes.iter().enumerate() {
                println!(
                    "ACG_RESIDENCY run={} lane={} ready={} running={} timer={} message={} other={} blocked_loan={} grants={} ended={}",
                    run,
                    i,
                    r.ready,
                    r.running,
                    r.timer,
                    r.message,
                    r.other,
                    r.blocked_loan,
                    r.grants,
                    r.ended
                );
            }
            println!(
                "ACG_SLOT run={} transfers={} parks={} preemptions={}",
                run, data.transfers, data.parks, data.preemptions
            );
        }
        Ok((last + 1) as u8)
    }
}
