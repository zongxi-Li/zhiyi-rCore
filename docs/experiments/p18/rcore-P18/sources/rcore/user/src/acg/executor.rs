use super::{
    Policy,
    graph::nodes,
    worker::{self, Counts, Job},
    workload::Workload,
};
use crate::collab_abi::{ACG_GRANTS, ACG_PLANS, ACG_REFILLS, ACG_RETURNS};
use crate::{agent_loop, collab, context_push, get_time, team_ipc::Peer};
use alloc::{vec, vec::Vec};

struct Event {
    step: usize,
    round: u16,
    batch: u16,
    committed: u16,
    replies: Vec<worker::Answer>,
}

fn snapshot() -> Option<Vec<u64>> {
    let mut words = vec![0; crate::collab_abi::STATS_WORDS];
    collab::stats_snapshot(&mut words).ok()?;
    Some(words)
}
fn now() -> u64 {
    collab::metric(2)
        .map(|n| n as u64)
        .unwrap_or_else(|_| get_time() as u64)
}

struct Run {
    pool: worker::Pool,
    parent: Peer,
    index: usize,
    counts: Counts,
    retries: usize,
    events: Vec<Event>,
    committed: u16,
    steps: usize,
    staged: u16,
    dispatched: u16,
}
impl Run {
    #[inline(never)]
    fn execute(&mut self, work: &Workload<'_>, policy: Policy) -> Result<u64, isize> {
        let mut state = work.graph.start();
        let mut cursor = 0;
        let mut values = vec![0; work.graph.parents.len()];
        let mut attempts = vec![0u8; values.len()];
        while state.round != 0 {
            let round_id = ((self.index as u64) << 8) | state.step as u64;
            let seq = context_push(&round_id.to_le_bytes(), &state.committed.to_le_bytes(), 0)?;
            let step = state.step;
            while state.step == step {
                let mut jobs = Vec::new();
                let mut batch = 0;
                let mut ids = if let Some(plan) = &work.batches {
                    cursor += 1;
                    plan.get(cursor - 1).ok_or(-22isize)?.clone()
                } else {
                    state.batch(policy != Policy::Original)
                };
                // Same members and fork order across all four P14 arms.
                if policy.experiment() {
                    ids.sort_unstable();
                }
                for id in ids {
                    if work.graph.parents[id] & !state.committed != 0 {
                        return Err(-5);
                    }
                    attempts[id] += 1;
                    let attempt = attempts[id];
                    batch |= 1 << id;
                    jobs.push(Job {
                        id,
                        attempt,
                        context: seq,
                        input: work.input(id, &values),
                        tag: (round_id << 16) | ((id as u64) << 8) | attempt as u64,
                    });
                }
                self.dispatched |= batch;
                let outcome = if matches!(policy, Policy::Pooled | Policy::Combined) {
                    self.pool.execute(work, self.parent, &jobs, state.committed, &mut self.counts)
                } else {
                    worker::dispatch(work, self.parent, &jobs, policy, &mut self.counts)
                };
                let replies = match outcome {
                    Ok(replies) => replies,
                    Err(e) => {
                        self.events.push(Event {
                            step,
                            round: state.round,
                            batch,
                            committed: state.committed,
                            replies: Vec::new(),
                        });
                        return Err(e);
                    }
                };
                let mut good = 0;
                let mut abort = false;
                for answer in &replies {
                    let id = answer.job.id;
                    if answer.failed {
                        if work.name == "retry" && answer.job.attempt == 1 {
                            self.retries += 1;
                        } else {
                            abort = true;
                        }
                    } else {
                        values[id] = answer.value;
                        good |= 1 << id;
                    }
                }
                self.events.push(Event {
                    step,
                    round: state.round,
                    batch,
                    committed: state.committed,
                    replies,
                });
                if good != 0 {
                    state.accept(good).map_err(|_| -5isize)?;
                    if state.step != step
                        && let Some(phase) = &mut self.counts.phase
                        && phase.commit == 0
                    {
                        phase.commit = collab::metric(2)? as u64;
                    }
                }
                self.committed = state.committed;
                self.staged = state.staged;
                self.steps = state.step;
                if abort {
                    return Err(-125);
                }
            }
        }
        if !work.verify(&values) {
            return Err(-5);
        }
        Ok(*values.last().ok_or(-5isize)?)
    }

    fn trace(&self) {
        for event in &self.events {
            println!(
                "ACG_STEP run={} step={} round={} batch={} committed={}",
                self.index, event.step, event.round, event.batch, event.committed
            );
            for r in &event.replies {
                println!(
                    "ACG_NODE run={} step={} node={} attempt={} pid={} instance={} tag={} msg={} failed={} value={}",
                    self.index,
                    event.step,
                    (b'A' + r.job.id as u8) as char,
                    r.job.attempt,
                    r.pid,
                    r.instance,
                    r.job.tag,
                    r.message,
                    r.failed as u8,
                    r.value
                );
            }
        }
    }
}

#[inline(never)]
pub fn sample(
    name: &str,
    mode: &str,
    policy: Policy,
    index: usize,
    verbose: bool,
) -> Result<u8, isize> {
    let total_start = now();
    let mut work = Workload::new(name)?;
    inner(&mut work, mode, policy, index, verbose, total_start)
}

pub fn series(name: &str, mode: &str, policy: Policy, reps: usize) -> Result<(), isize> {
    if policy == Policy::Pooled {
        for index in 1..=reps {
            sample(name, mode, policy, index, false)?;
        }
        return Ok(());
    }
    let start = now();
    let mut work = Workload::new(name)?;
    if matches!(policy, Policy::Cached | Policy::Combined) {
        let mut batches = Vec::new();
        let mut state = work.graph.start();
        while state.round != 0 {
            let ids = state.batch(true);
            let mask = ids.iter().fold(0u16, |m, i| m | (1 << *i));
            state.accept(mask).map_err(|_| -22isize)?;
            batches.push(ids);
        }
        work.batches = Some(batches);
    }
    for index in 1..=reps {
        let begin = if index == 1 { start } else { now() };
        inner(&mut work, mode, policy, index, false, begin)?;
    }
    Ok(())
}

#[inline(never)]
fn inner(work: &mut Workload<'_>, mode: &str, policy: Policy, index: usize, verbose: bool, total_start: u64) -> Result<u8, isize> {
    let name = work.name;
    let mut run = Run {
        pool: worker::Pool::default(),
        parent: worker::peer(0)?,
        index,
        counts: Counts::default(),
        retries: 0,
        events: Vec::new(),
        committed: 0,
        steps: 0,
        staged: 0,
        dispatched: 0,
    };
    let hz = collab::metric(3).unwrap_or(1000);
    let before = snapshot();
    let setup = work
        .setup()
        .and_then(|_| agent_loop::priority(policy == Policy::Priority || policy.experiment()));
    let start = now();
    let result = setup.and_then(|_| run.execute(&work, policy));
    let closed = run.pool.finish(result.is_err(), &mut run.counts);
    let result = closed.and(result);
    let ticks = now().saturating_sub(start);
    let priority = agent_loop::priority(false);
    let cleanup = work.cleanup();
    let after = snapshot();
    let total_ticks = now().saturating_sub(total_start);
    if verbose {
        run.trace();
    }
    let delta = |i: usize| match (&before, &after) {
        (Some(a), Some(b)) => b[i] as i64 - a[i] as i64,
        _ => -1,
    };
    let balanced = before.is_some() == after.is_some()
        && (before.is_none()
            || ([48, 49, 53, 55, 56].iter().all(|&i| delta(i) == 0)
                && delta(0) == delta(1)
                && delta(ACG_GRANTS) == delta(ACG_RETURNS)
                && delta(2) == delta(3) + delta(4) + delta(5) + delta(9)));
    let c = &run.counts;
    let error = result.err().unwrap_or(0);
    let expected = match name {
        "failure" => -125,
        "timeout" => -110,
        "exit" => -32,
        _ => 0,
    };
    let ok = (expected == 0 || run.dispatched == 7)
        && error == expected
        && c.spawned == c.reaped
        && balanced
        && cleanup.is_ok()
        && priority.is_ok()
        && (expected == 0 || (run.committed == 1 && run.steps == 1 && c.spawned == if matches!(policy, Policy::Pooled | Policy::Combined) { 2 } else { 3 }))
        && (name != "failure" || run.staged == 2)
        && (name != "retry" || (run.retries == 1 && c.spawned == 6))
        && (name != "timeout" || c.killed == 1);
    let cancelled = if error == 0 {
        0
    } else {
        nodes((u16::MAX >> (16 - work.graph.parents.len())) & !run.dispatched).count()
    };
    println!(
        "ACG_SAMPLE run={} case={} mode={} steps={} committed={} staged={} cancelled={} retries={} spawned={} reaped={} killed={} joins={} result={} error={} ticks={} hz={} start={} total_ticks={} finished={} requeues={} metrics={} join_blocks={} waits={} boost={} revoke={} plans={} grants={} returns={} refills={} pending_delta={} balanced={} ok={}",
        index,
        name,
        mode,
        run.steps,
        run.committed,
        run.staged,
        cancelled,
        run.retries,
        c.spawned,
        c.reaped,
        c.killed,
        c.joins,
        result.unwrap_or(0),
        error,
        ticks,
        hz,
        start,
        total_ticks,
        delta(9),
        delta(13),
        before.is_some() as u8,
        delta(47),
        delta(2),
        delta(0),
        delta(1),
        delta(ACG_PLANS),
        delta(ACG_GRANTS),
        delta(ACG_RETURNS),
        delta(ACG_REFILLS),
        delta(49),
        if before.is_none() {
            -1
        } else {
            balanced as i32
        },
        ok as u8
    );
    if ok {
        match (&c.phase, policy) {
            (Some(phase), Policy::Profile { .. } | Policy::Run(_)) => {
                phase.report(index, name, mode)
            }
            (None, Policy::Profile { .. } | Policy::Run(_)) => Err(-5),
            _ => Ok(0),
        }
    } else {
        Err(if error == 0 { -5 } else { error })
    }
}
