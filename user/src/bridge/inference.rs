//! One domain-local search worker. No model credentials or arbitrary tool packets.
use super::*;
use alloc::{string::String, vec::Vec};
use user_lib::{SignalFlags, collab::wait_reply, exit, fork, kill};

const REQUEST: u64 = 0x5031_3200;
const RESPONSE: u64 = REQUEST + 32;
const MAX_STEPS: u64 = 8;
const STALE: Error = Error::new("INFERENCE_STALE", "Check boot, worker instance and step");

#[derive(Clone, Copy)]
struct Peer {
    pid: u64,
    instance: u64,
}

impl Peer {
    fn lookup(pid: u64) -> Result<Self, Error> {
        let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
        let r = runtime_reply(abi::QUERY_AGENT, &[Number(pid)], &mut out)?;
        Ok(Self {
            pid: number(r.data, 0)?,
            instance: number(r.data, 8)?,
        })
    }

    fn send(self, tag: u64, data: &[u8]) -> Result<(), Error> {
        let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
        runtime_reply(
            abi::SEND_MESSAGE,
            &[
                Number(self.pid),
                Number(self.instance),
                Number(tag),
                Bytes(data),
            ],
            &mut out,
        )?;
        Ok(())
    }

    fn receive(self, tag: u64, timeout: u64) -> Result<Vec<u8>, isize> {
        let mut out = vec![0; abi::MESSAGE_HEADER + abi::MESSAGE_PAYLOAD_MAX];
        let n = wait_reply(self.pid, self.instance, tag, timeout, &mut out)?;
        Ok(out[abi::MESSAGE_HEADER..n].to_vec())
    }
}

#[inline(never)]
fn run(parent: Peer, goal: &str) -> Result<(), Error> {
    let mut observation = String::new();
    quote(goal, &mut observation).map_err(|_| INVALID_PARAMS)?;
    let mut filters = Vec::new();
    let mut cursor = 0;
    let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
    for step in 1..=MAX_STEPS {
        parent.send(REQUEST + step, observation.as_bytes())?;
        let decision = parent
            .receive(RESPONSE + step, 45000)
            .map_err(Error::kernel)?;
        match decision.as_slice() {
            b"finish" if step > 1 => return Ok(()),
            _ if step == MAX_STEPS => return Err(INVALID_PARAMS),
            b"next" if cursor != 0 => (),
            [field @ (abi::FS_KEYWORD | abi::FS_NAME), value @ ..]
                if !value.is_empty() && value.len() <= 72 =>
            {
                filters.clear();
                filters.extend_from_slice(&[*field, 0, value.len() as u8, 0]);
                filters.extend_from_slice(value);
                cursor = 0;
            }
            _ => return Err(INVALID_PARAMS),
        }
        let reply = runtime_reply(
            abi::QUERY_FILE,
            &[Number(cursor), Number(1), Bytes(&filters)],
            &mut out,
        )?;
        cursor = number(reply.data, 0)?;
        observation.clear();
        render_search(reply, &mut observation)?;
    }
    Err(INVALID_PARAMS)
}

pub struct Job {
    peer: Peer,
    step: u64,
    pending: Option<String>,
    closing: bool,
    cancelled: bool,
    code: Option<i32>,
}

impl Job {
    pub fn observe_exit(&mut self, pid: usize, code: i32) {
        if self.peer.pid == pid as u64 && self.code.is_none() {
            self.code = Some(code);
            // Discard a late request on timeout or cancellation without draining unrelated IPC.
            let _ = self.peer.receive(REQUEST + self.step, 0);
            self.pending = None;
        }
    }

    #[inline(never)]
    pub fn invoke(
        slot: &mut Option<Self>,
        args: Args<'_>,
        op: &str,
        boot: &str,
        body: &mut Body,
    ) -> Result<(), Error> {
        let text = |key| {
            args.field(key)
                .and_then(|i| args.json.text::<80>(i, 72).ok_or(INVALID_PARAMS))
        };
        if text("boot_id")?.as_str() != boot {
            return Err(STALE);
        }
        if op == "inference.start" {
            args.only(&["boot_id", "goal"])?;
            if slot.as_ref().is_some_and(|j| j.code.is_none()) {
                return Err(Error::new("INFERENCE_BUSY", "A worker is already running"));
            }
            let goal = args
                .json
                .text::<241>(args.field("goal")?, 240)
                .ok_or(INVALID_PARAMS)?;
            if goal.as_str().len() > 240
                || goal.as_str().trim().is_empty()
                || goal.as_str().chars().any(char::is_control)
            {
                return Err(INVALID_PARAMS);
            }
            let parent = Peer::lookup(0)?;
            let pid = checked(fork())?;
            if pid == 0 {
                for fd in 0..3 {
                    close(fd);
                }
                exit(match run(parent, goal.as_str()) {
                    Ok(()) => 0,
                    Err(e) => e.errno.unwrap_or(-1) as i32,
                });
            }
            let peer = Peer::lookup(pid as u64).map_err(|e| {
                kill(pid, SignalFlags::SIGINT.bits());
                e
            })?;
            *slot = Some(Self {
                peer,
                step: 1,
                pending: None,
                closing: false,
                cancelled: false,
                code: None,
            });
        }
        let j = slot.as_mut().ok_or(STALE)?;
        if op != "inference.start" && args.positive("instance")? != j.peer.instance {
            return Err(STALE);
        }
        match op {
            "inference.poll" => {
                args.only(&["boot_id", "instance"])?;
                if j.code.is_none() && !j.closing && j.pending.is_none() {
                    match j.peer.receive(REQUEST + j.step, 0) {
                        Ok(bytes) => {
                            j.pending = Some(String::from_utf8(bytes).map_err(|_| INVALID_PARAMS)?)
                        }
                        Err(-11 | -32 | -35 | -116) => (),
                        Err(e) => return Err(Error::kernel(e)),
                    }
                }
            }
            "inference.reply" => {
                args.only(&["boot_id", "instance", "step", "action", "value"])?;
                if j.pending.is_none() || args.positive("step")? != j.step {
                    return Err(STALE);
                }
                let action = text("action")?;
                if matches!(action.as_str(), "finish" | "next") {
                    args.only(&["boot_id", "instance", "step", "action"])?;
                }
                let mut data = Vec::new();
                match action.as_str() {
                    "finish" if j.step > 1 => data.extend_from_slice(b"finish"),
                    _ if j.step >= MAX_STEPS => return Err(INVALID_PARAMS),
                    "next" if j.step > 1 => data.extend_from_slice(b"next"),
                    "keyword" | "name" => {
                        let value = text("value")?;
                        let bytes = value.as_str().as_bytes();
                        if value.as_str().trim().is_empty()
                            || (action.as_str() == "name" && bytes.len() > 24)
                            || bytes.len() > 72
                            || value.as_str().chars().any(char::is_control)
                        {
                            return Err(INVALID_PARAMS);
                        }
                        data.push(if action.as_str() == "name" {
                            abi::FS_NAME
                        } else {
                            abi::FS_KEYWORD
                        });
                        data.extend_from_slice(bytes);
                    }
                    _ => return Err(INVALID_PARAMS),
                }
                j.peer.send(RESPONSE + j.step, &data)?;
                j.pending = None;
                j.step += 1;
                j.closing = action.as_str() == "finish";
            }
            "inference.cancel" => {
                args.only(&["boot_id", "instance"])?;
                if j.code.is_none() && !j.cancelled {
                    checked(kill(j.peer.pid as usize, SignalFlags::SIGINT.bits()))?;
                    j.cancelled = true;
                    j.closing = true;
                    j.pending = None;
                }
            }
            "inference.start" => (),
            _ => return Err(INVALID_PARAMS),
        }
        let state = match j.code {
            Some(_) if j.cancelled => "cancelled",
            Some(0) if j.closing => "completed",
            Some(_) => "failed",
            None if j.pending.is_some() => "requested",
            None => "running",
        };
        write!(
            body,
            r#"{{"pid":{},"instance":{},"step":{},"state":"{}","observation":{},"exit_code":{}}}"#,
            j.peer.pid,
            j.peer.instance,
            j.step,
            state,
            j.pending.as_deref().unwrap_or("null"),
            j.code
                .map(|code| alloc::format!("{code}"))
                .as_deref()
                .unwrap_or("null")
        )
        .map_err(|_| BUSY)
    }
}
