#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, vec, vec::Vec};
use user_lib::agent_loop as events;
use user_lib::agent_runtime_abi::*;
use user_lib::tool::{
    self,
    Argument::{self, Bytes, Number, Text},
};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, context_push, context_query, fork, println,
    sys_agent_domain_info, sys_agent_info, waitpid, working_context,
};

type Outcome<T> = Result<T, isize>;

#[derive(Clone, Copy)]
struct Peer {
    pid: u64,
    instance: u64,
}

struct Agent {
    output: Vec<u8>,
}

impl Agent {
    fn new() -> Self {
        Self {
            output: vec![0; TOOL_MAX_OUTPUT],
        }
    }

    fn call(&mut self, tool: u32, args: &[Argument<'_>]) -> Outcome<&[u8]> {
        let reply = tool::call(tool, 0, args, &mut self.output)?;
        if reply.error != 0 {
            return Err(reply.error as isize);
        }
        if reply.context_sequence == 0 {
            return Err(-5);
        }
        Ok(reply.data)
    }

    fn peer(&mut self, pid: u64) -> Outcome<Peer> {
        let data = self.call(QUERY_AGENT, &[Number(pid)])?;
        Ok(Peer {
            pid: field(data, 0)?,
            instance: field(data, 8)?,
        })
    }

    fn send(&mut self, peer: Peer, kind: u64, payload: &[u8]) -> Outcome<()> {
        self.call(
            SEND_MESSAGE,
            &[
                Number(peer.pid),
                Number(peer.instance),
                Number(kind),
                Bytes(payload),
            ],
        )?;
        Ok(())
    }

    fn receive(&mut self, kind: u64, sender: Option<Peer>) -> Outcome<Vec<u8>> {
        loop {
            match self.call(RECEIVE_MESSAGE, &[]) {
                Ok(data) => {
                    if field(data, 32)? != kind {
                        return Err(-22);
                    }
                    if let Some(peer) = sender {
                        if (field(data, 8)?, field(data, 56)?) != (peer.pid, peer.instance) {
                            return Err(-13);
                        }
                    }
                    return Ok(data.get(MESSAGE_HEADER..).ok_or(-5isize)?.to_vec());
                }
                Err(-11) => {
                    events::wait()?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn create(&mut self, name: &str, kind: &[u8], tags: &[u8], contents: &[u8]) -> Outcome<u64> {
        let id = field(self.call(FS_CREATE, &[Text(name)])?, 0)?;
        for (key, value) in [(FS_TYPE, kind), (FS_TAGS, tags)] {
            self.call(FS_ATTR_SET, &[Number(id), Number(key as u64), Bytes(value)])?;
        }
        self.call(FS_WRITE, &[Number(id), Number(0), Bytes(contents)])?;
        Ok(id)
    }

    fn lookup(&mut self, filters: &[u8]) -> Outcome<u64> {
        let mut region = WorkingContextInfo::default();
        checked(working_context(&mut region))?;
        if region.abi_version != RUNTIME_ABI_VERSION || region.size < TOOL_MAX_OUTPUT as u64 {
            return Err(-5);
        }
        // This process owns the checked NX read/write mapping and has one thread.
        let buffer =
            unsafe { core::slice::from_raw_parts_mut(region.base as *mut u8, TOOL_MAX_OUTPUT) };
        let reply = tool::call(
            QUERY_FILE,
            0,
            &[Number(0), Number(2), Bytes(filters)],
            buffer,
        )?;
        if reply.error != 0 {
            return Err(reply.error as isize);
        }
        if field(reply.data, 8)? != 1 {
            return Err(-2);
        }
        field(reply.data, 16)
    }
}

fn field(bytes: &[u8], at: usize) -> Outcome<u64> {
    le_u64(bytes, at).ok_or(-5)
}
fn checked(n: isize) -> Outcome<u64> {
    if n < 0 { Err(n) } else { Ok(n as u64) }
}

fn filter(out: &mut Vec<u8>, key: u8, value: &[u8]) {
    out.extend_from_slice(&[key, 0]);
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
}

fn reap(child: Peer) -> Outcome<()> {
    let mut code = 0;
    checked(waitpid(child.pid as usize, &mut code))?;
    if code != 0 {
        return Err(-10);
    }
    Ok(())
}

fn monitor(a: &mut Agent) -> Outcome<()> {
    let parent = a.peer(0)?;
    events::watch(event_mask(MESSAGE_RECEIVED))?;
    let pid = checked(fork())?;
    if pid == 0 {
        events::watch(event_mask(MESSAGE_RECEIVED))?;
        let notice = a.receive(1, Some(parent))?;
        context_push(b"monitor notification", &notice, 0)?;
        println!(
            "Monitor worker: {}",
            core::str::from_utf8(&notice).unwrap_or("<binary>")
        );
        a.send(parent, 2, b"ack")?;
        a.receive(3, Some(parent))?;
        return Ok(());
    }
    let observer = a.peer(pid)?;
    events::watch(event_mask(HEARTBEAT) | event_mask(FILE_CHANGED))?;
    events::heartbeat_set(100)?;
    events::priority(true)?;
    let mut report = None;
    for round in 0..2 {
        let uptime = field(a.call(GET_SYSTEM_STATUS, &[])?, 0)?;
        a.peer(observer.pid)?;
        let rq = a.call(GET_RESOURCE_USAGE, &[])?;
        let summary = format!(
            "round={round} uptime_ms={uptime} context_nodes={} working_bytes={}",
            field(rq, 8)?,
            field(rq, 16)?
        );
        if round == 0 {
            // The configured monitor rule treats a context quota below 128 KiB as a notice.
            if field(rq, 0)? < 128 * 1024 {
                a.send(observer, 1, summary.as_bytes())?;
            }
            report = Some(a.create("patrol", b"audit", b"monitor", summary.as_bytes())?);
        } else {
            a.call(
                FS_WRITE,
                &[
                    Number(report.ok_or(-5isize)?),
                    Number(256),
                    Bytes(summary.as_bytes()),
                ],
            )?;
        }
        context_push(b"patrol summary", summary.as_bytes(), 0)?;
        println!("Monitor: {}", summary);
        loop {
            let ev = events::wait()?;
            if ev.kind == HEARTBEAT {
                println!(
                    "Monitor: heartbeat timestamp={}, expirations={}",
                    ev.timestamp_ms, ev.value
                );
                break;
            }
        }
    }
    events::heartbeat_stop()?;
    a.receive(2, Some(observer))?;
    a.send(observer, 3, b"stop")?;
    reap(observer)
}

fn knowledge(a: &mut Agent) -> Outcome<()> {
    let coordinator = a.peer(0)?;
    events::watch(event_mask(MESSAGE_RECEIVED))?;
    let explorer = checked(fork())?;
    if explorer == 0 {
        events::watch(event_mask(MESSAGE_RECEIVED))?;
        let keyword = a.receive(10, Some(coordinator))?;
        let mut filters = Vec::new();
        filter(&mut filters, FS_TYPE, b"memory");
        filter(&mut filters, FS_TAGS, b"research");
        filter(&mut filters, FS_KEYWORD, &keyword);
        let id = a.lookup(&filters)?;
        context_push(b"explorer selected file", &id.to_le_bytes(), 0)?;
        println!("Explorer: indexed file {}", id);
        return a.send(coordinator, 11, &id.to_le_bytes());
    }
    let explorer = a.peer(explorer)?;
    let worker = checked(fork())?;
    if worker == 0 {
        events::watch(event_mask(MESSAGE_RECEIVED))?;
        let task = a.receive(12, Some(coordinator))?;
        let file = field(&task, 0)?;
        let contents = a.call(FS_READ, &[Number(file), Number(0), Number(128)])?;
        let words = contents
            .split(|b| b.is_ascii_whitespace())
            .filter(|w| !w.is_empty())
            .count();
        let result = format!("file={file} words={words}");
        context_push(b"worker processed bytes", result.as_bytes(), 0)?;
        println!("Worker: {}", result);
        return a.send(coordinator, 13, result.as_bytes());
    }
    let worker = a.peer(worker)?;
    let auditor = checked(fork())?;
    if auditor == 0 {
        events::watch(event_mask(MESSAGE_RECEIVED))?;
        let request = a.receive(14, Some(coordinator))?;
        let mut filters = Vec::new();
        filter(&mut filters, FS_TYPE, b"report");
        filter(&mut filters, FS_NAME, b"analysis");
        let report = a.lookup(&filters)?;
        if report != field(&request, 0)? {
            return Err(-5);
        }
        let contents = a.call(FS_READ, &[Number(report), Number(0), Number(128)])?;
        context_push(b"audit readback", contents, 0)?;
        println!(
            "Auditor: report {}: {}",
            report,
            core::str::from_utf8(contents).map_err(|_| -22isize)?
        );
        let mut domain = AgentDomainInfo::default();
        checked(sys_agent_domain_info(0, &mut domain))?;
        a.call(
            QUERY_DOMAIN,
            &[Number(domain.domain_id), Number(domain.generation)],
        )?;
        return a.send(coordinator, 15, b"accepted");
    }
    let auditor = a.peer(auditor)?;
    a.create(
        "scheduler",
        b"memory",
        b"research",
        b"scheduler fairness bounded priority and blocking",
    )?;
    a.create(
        "filesystem",
        b"memory",
        b"research",
        b"persistent file attributes and indexed postings",
    )?;
    a.create(
        "readme",
        b"note",
        b"example",
        b"scheduler notes without research tag",
    )?;
    a.send(explorer, 10, b"scheduler")?;
    let selected = a.receive(11, Some(explorer))?;
    a.send(worker, 12, &selected)?;
    let findings = a.receive(13, Some(worker))?;
    let report = a.create("analysis", b"report", b"audited", &findings)?;
    a.send(auditor, 14, &report.to_le_bytes())?;
    let ack = a.receive(15, Some(auditor))?;
    context_push(b"coordinator delivered report", &ack, 0)?;
    for peer in [explorer, worker, auditor] {
        reap(peer)?;
    }
    println!(
        "Coordinator: report {}, path nodes {}",
        report,
        context_query(None)?.info().count
    );
    Ok(())
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) != 0 {
        return 2;
    }
    let mut agent = Agent::new();
    let result = if info.agent_type == AgentType::Monitor as u32 {
        monitor(&mut agent)
    } else if info.agent_type == AgentType::Coordinator as u32 {
        knowledge(&mut agent)
    } else {
        Err(-22)
    };
    match result {
        Ok(()) => {
            let _ = events::complete();
            0
        }
        Err(error) => {
            println!("Agent scenario failed: {}", error);
            let _ = events::fail();
            1
        }
    }
}
