//! One forked child per attempt. The pipe gates execution until every request
//! is queued, so QUERY_AGENT cannot race a fast worker exiting.
use super::{Policy, workload::Workload};
use crate::{
    SignalFlags,
    agent_runtime_abi::{MESSAGE_HEADER, QUERY_AGENT, le_u64},
    close, collab, context_push, context_query, exit, fork, get_time, kill, pipe, read,
    team_ipc::{Peer, invoke},
    tool::Argument::Number,
    waitpid, write, yield_,
};
use alloc::vec::Vec;

mod pool;
pub use pool::Pool;

pub fn peer(pid: usize) -> Result<Peer, isize> {
    let row = invoke(QUERY_AGENT, 0, &[Number(pid as u64)])?;
    Ok(Peer {
        pid: le_u64(&row, 0).ok_or(-5isize)?,
        instance: le_u64(&row, 8).ok_or(-5isize)?,
        send_cap: 0,
    })
}

#[derive(Clone, Copy)]
pub struct Job {
    pub id: usize,
    pub attempt: u8,
    pub input: u64,
    pub context: u64,
    pub tag: u64,
}
impl Job {
    fn request(self) -> [u8; 24] {
        let mut bytes = [0; 24];
        bytes[..8].copy_from_slice(&self.tag.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.context.to_le_bytes());
        bytes[16..].copy_from_slice(&self.input.to_le_bytes());
        bytes
    }
    #[inline(never)]
    fn run(self, work: &Workload<'_>, parent: Peer) -> Result<(), isize> {
        let req = parent.take(self.tag)?.ok_or(-5isize)?;
        if req != self.request() {
            return Err(-5);
        }
        self.perform(work, parent, &req)
    }

    fn perform(self, work: &Workload<'_>, parent: Peer, req: &[u8]) -> Result<(), isize> {
        let evidence = context_query(Some(self.context))?
            .matched_node()?
            .ok_or(-5isize)?;
        if evidence.sequence != self.context
            || evidence.request_len != 8
            || le_u64(&evidence.request, 0) != Some(self.tag >> 16)
        {
            return Err(-5);
        }
        if self.id == 2 {
            match work.name {
                "exit" => return Ok(()),
                "timeout" => loop {
                    yield_();
                },
                _ => (),
            }
        }
        let failed =
            self.id == 2 && (work.name == "failure" || (work.name == "retry" && self.attempt == 1));
        let value = if failed {
            0
        } else {
            work.execute(self.id, self.input)?
        };
        let mut out = [0u8; 24];
        out[..8].copy_from_slice(&self.tag.to_le_bytes());
        out[8..16].copy_from_slice(&value.to_le_bytes());
        out[16..].copy_from_slice(&(failed as u64).to_le_bytes());
        context_push(req, &out, 0)?;
        parent.send(self.tag, &out)?;
        Ok(())
    }
}

pub struct Answer {
    pub job: Job,
    pub pid: u64,
    pub instance: u64,
    pub value: u64,
    pub failed: bool,
    pub message: u64,
}

fn receive(job: Job, child: Peer, timeout: u64) -> Result<Answer, isize> {
    let mut buf = [0u8; MESSAGE_HEADER + 24];
    let n = collab::wait_reply(child.pid, child.instance, job.tag, timeout, &mut buf)?;
    let data = &buf[MESSAGE_HEADER..];
    if n != buf.len()
        || le_u64(data, 0) != Some(job.tag)
        || !matches!(le_u64(data, 16), Some(0 | 1))
    {
        return Err(-5);
    }
    Ok(Answer {
        job,
        pid: child.pid,
        instance: child.instance,
        value: le_u64(data, 8).ok_or(-5isize)?,
        failed: data[16] == 1,
        message: le_u64(&buf, 0).ok_or(-5isize)?,
    })
}

#[derive(Default)]
pub struct Counts {
    pub spawned: usize,
    pub reaped: usize,
    pub joins: usize,
    pub killed: usize,
    pub phase: Option<alloc::boxed::Box<super::profile::Phase>>,
}

#[inline(never)]
pub fn dispatch(
    work: &Workload<'_>,
    parent: Peer,
    jobs: &[Job],
    policy: Policy,
    counts: &mut Counts,
) -> Result<Vec<Answer>, isize> {
    let mut gate = [0; 2];
    let rc = pipe(&mut gate);
    if rc < 0 {
        return Err(rc);
    }
    let mut children = Vec::with_capacity(jobs.len());
    let mut pids = Vec::with_capacity(jobs.len());
    let result = (|| {
        for &job in jobs {
            let pid = fork();
            if pid == 0 {
                close(gate[1]);
                let mut go = [0u8];
                let n = read(gate[0], &mut go);
                close(gate[0]);
                exit(if n == 1 && go == [1] && job.run(work, parent).is_ok() {
                    0
                } else {
                    3
                });
            }
            if pid < 0 {
                return Err(pid);
            }
            counts.spawned += 1;
            pids.push(pid as usize);
            let child = peer(pid as usize)?;
            children.push(child);
            child.send(job.tag, &job.request())?;
        }
        let signal = [1u8; super::graph::WIDTH];
        let release = if matches!(policy, Policy::Profile { .. } | Policy::Run(_)) && jobs.len() > 1
        {
            collab::metric(2)? as u64
        } else {
            0
        };
        if write(gate[1], &signal[..jobs.len()]) != jobs.len() as isize {
            return Err(-5);
        }
        let timeout = if work.name == "timeout" && jobs.iter().any(|j| j.id == 2) {
            80
        } else {
            3000
        };
        let end = get_time() + timeout;
        let join = policy.barrier() && jobs.len() > 1;
        if join {
            let keys: Vec<_> = children
                .iter()
                .zip(jobs)
                .map(|(c, j)| [c.pid, c.instance, j.tag])
                .collect();
            counts.joins += 1;
            if let Policy::Run(selector) = policy {
                if counts.phase.is_some() || jobs.len() != super::graph::WIDTH {
                    return Err(-22);
                }
                let data = collab::wait_run(&keys, timeout as u64, selector)?;
                counts.phase = Some(alloc::boxed::Box::new(super::profile::Phase {
                    release,
                    trace: data.join,
                    prior: 0,
                    commit: 0,
                    runtime: Some(data),
                }));
            } else if let Policy::Profile { selector, prior } = policy {
                if counts.phase.is_some() || jobs.len() != super::graph::WIDTH {
                    return Err(-22);
                }
                let hints = core::array::from_fn::<_, { super::graph::WIDTH }, _>(|i| {
                    let id = jobs[i].id;
                    [work.graph.height(id), work.units(id)]
                });
                let trace = collab::wait_profile(&keys, timeout as u64, &hints, selector, prior)?;
                counts.phase = Some(alloc::boxed::Box::new(super::profile::Phase {
                    release,
                    trace,
                    prior,
                    commit: 0,
                    runtime: None,
                }));
            } else if policy.plan() {
                let mut heights = [1; super::graph::WIDTH];
                if policy != Policy::Equal {
                    for (h, job) in heights.iter_mut().zip(jobs) {
                        *h = work.graph.height(job.id);
                    }
                }
                let slots = if policy == Policy::Validate {
                    0
                } else {
                    crate::collab_abi::ACG_MAX_LOANS
                };
                collab::wait_plan(&keys, timeout as u64, &heights[..jobs.len()], slots)?;
            } else {
                collab::wait_all(&keys, timeout as u64)?;
            }
        }
        let mut answers = Vec::with_capacity(jobs.len());
        for (&child, &job) in children.iter().zip(jobs) {
            let remaining = if join {
                0
            } else {
                (end - get_time()).max(0) as u64
            };
            answers.push(
                receive(job, child, remaining)
                    .map_err(|e| if e == -11 && !join { -110 } else { e })?,
            );
        }
        if join && let Some(phase) = &counts.phase {
            for (answer, message) in answers.iter().zip(phase.trace.messages) {
                if answer.message != message {
                    return Err(-5);
                }
            }
        }
        Ok(answers)
    })();
    close(gate[1]);
    close(gate[0]);
    if result.is_err() {
        for &pid in &pids {
            if kill(pid, SignalFlags::SIGINT.bits()) == 0 {
                counts.killed += 1;
            }
        }
    }
    let mut clean = true;
    for pid in pids {
        let mut code = 0;
        if waitpid(pid, &mut code) == pid as isize {
            counts.reaped += 1;
        } else {
            clean = false;
        }
        if result.is_ok() && code != 0 {
            clean = false;
        }
    }
    if result.is_err() {
        for (child, job) in children.iter().zip(jobs) {
            if child.take(job.tag).is_err() {
                clean = false;
            }
        }
    }
    if clean { result } else { Err(-5) }
}
