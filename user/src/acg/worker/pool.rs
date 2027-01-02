//! A pool lives for one graph only. Each child owns a private context path.
use super::*;
use crate::context_clear;

const COMMAND: u64 = 0x504f4f4c;
const STOP: u64 = 0;
const LEN: usize = 32;

fn serve(work: &Workload<'_>, parent: Peer, run: u64) -> Result<(), isize> {
    let mut seen = 0u16;
    let mut last = 0;
    loop {
        let mut bytes = [0u8; MESSAGE_HEADER + LEN];
        let n = collab::wait_reply(parent.pid, parent.instance, COMMAND, 5000, &mut bytes)?;
        if n != bytes.len() {
            return Err(-5);
        }
        let data = &bytes[MESSAGE_HEADER..];
        let tag = le_u64(data, 0).ok_or(-5isize)?;
        if tag == STOP && data == [0; LEN] {
            return Ok(());
        }
        let id = ((tag >> 8) & 255) as usize;
        let source = le_u64(data, 8).ok_or(-5isize)?;
        let input = le_u64(data, 16).ok_or(-5isize)?;
        let committed = le_u64(data, 24).ok_or(-5isize)?;
        if tag >> 24 != run
            || tag & 255 != 1
            || source < last
            || source == 0
            || id >= work.graph.parents.len()
            || committed > u16::MAX as u64
            || (seen | committed as u16) & (1 << id) != 0
            || work.graph.parents[id] & !(committed as u16) != 0
        {
            return Err(-22);
        }
        last = source;
        seen |= 1 << id;
        // Never treat the fork-time path as the next batch's current path.
        context_clear()?;
        let context = context_push(
            &(tag >> 16).to_le_bytes(),
            &(committed as u16).to_le_bytes(),
            0,
        )?;
        let job = Job {
            id,
            attempt: 1,
            tag,
            input,
            context,
        };
        job.perform(work, parent, &data[..24])?;
    }
}

#[derive(Default)]
pub struct Pool {
    slots: Vec<Peer>,
    pending: Vec<(Peer, u64)>,
}

impl Pool {
    pub fn execute(
        &mut self,
        work: &Workload<'_>,
        parent: Peer,
        jobs: &[Job],
        committed: u16,
        counts: &mut Counts,
    ) -> Result<Vec<Answer>, isize> {
        let first = jobs.first().ok_or(-22isize)?;
        let node = context_query(Some(first.context))?
            .matched_node()?
            .ok_or(-5isize)?;
        if node.sequence != first.context
            || node.request_len != 8
            || le_u64(&node.request, 0) != Some(first.tag >> 16)
        {
            return Err(-5);
        }
        while self.slots.len() < jobs.len() {
            let pid = fork();
            if pid == 0 {
                exit(if serve(work, parent, first.tag >> 24).is_ok() {
                    0
                } else {
                    3
                });
            }
            if pid < 0 {
                return Err(pid);
            }
            counts.spawned += 1;
            match peer(pid as usize) {
                Ok(child) => self.slots.push(child),
                Err(e) => {
                    kill(pid as usize, SignalFlags::SIGINT.bits());
                    if waitpid(pid as usize, &mut 0) == pid {
                        counts.reaped += 1;
                    }
                    return Err(e);
                }
            }
        }
        for (&job, &child) in jobs.iter().zip(&self.slots) {
            let mut data = [0u8; LEN];
            data[..24].copy_from_slice(&job.request());
            data[24..].copy_from_slice(&(committed as u64).to_le_bytes());
            child.send(COMMAND, &data)?;
            self.pending.push((child, job.tag));
        }
        let mut answers = Vec::with_capacity(jobs.len());
        let end = get_time() + 3000;
        for (&job, &child) in jobs.iter().zip(&self.slots) {
            answers.push(receive(job, child, (end - get_time()).max(0) as u64)?);
        }
        self.pending.clear();
        Ok(answers)
    }

    pub fn finish(&mut self, abort: bool, counts: &mut Counts) -> Result<(), isize> {
        let mut ok = true;
        for child in &self.slots {
            if abort || child.send(COMMAND, &[0; LEN]).is_err() {
                if !abort {
                    ok = false;
                }
                if kill(child.pid as usize, SignalFlags::SIGINT.bits()) == 0 {
                    counts.killed += 1;
                }
            }
        }
        for child in self.slots.drain(..) {
            let mut code = 1;
            if waitpid(child.pid as usize, &mut code) == child.pid as isize {
                counts.reaped += 1;
            } else {
                ok = false;
            }
            if !abort && code != 0 {
                ok = false;
            }
        }
        for (peer, tag) in self.pending.drain(..) {
            if peer.take(tag).is_err() {
                ok = false;
            }
        }
        if ok { Ok(()) } else { Err(-5) }
    }
}
