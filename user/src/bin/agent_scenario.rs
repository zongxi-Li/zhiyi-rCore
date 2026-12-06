#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, vec, vec::Vec};
use user_lib::agent_loop as events;
use user_lib::agent_runtime_abi::*;
use user_lib::capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call};
use user_lib::tool::{
    self,
    Argument::{self, Bytes, Number, Text},
};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, context_push, context_query, fork, get_time, println,
    sleep, sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, sys_agent_info,
    waitpid, working_context,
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

fn verify_tool_context(a: &mut Agent) -> Outcome<()> {
    let before = context_query(None)?.info().count;
    for _ in 0..2 {
        a.call(QUERY_AGENT, &[Number(0)])?;
        a.call(GET_SYSTEM_STATUS, &[])?;
        a.call(GET_RESOURCE_USAGE, &[])?;
    }
    let path = context_query(None)?;
    assert_eq!(path.info().count, before + 6);
    let node = context_query(Some(path.info().next_sequence - 1))?
        .matched_node()?
        .ok_or(-2isize)?;
    assert_eq!(node.reserved, TOOL_CONTEXT_MARKER);
    assert_eq!(le_u32(&node.request, 8), Some(GET_RESOURCE_USAGE));
    assert_eq!(
        tool::call_named("unknown_tool", 0, &[], &mut a.output)?.error,
        -2
    );
    assert_eq!(
        tool::call(QUERY_AGENT, 0, &[Text("invalid")], &mut a.output)?.error,
        -22
    );
    println!("TOOL_CONTEXT calls=6 tools=3 unknown=-2 invalid_type=-22");
    Ok(())
}

fn scan_for_report(a: &mut Agent, expected: u64) -> Outcome<usize> {
    let mut after = 0;
    let mut scanned = 0;
    let mut matches = 0;
    loop {
        let page = a.call(FS_LIST, &[Number(after), Number(8)])?;
        let next = field(page, 0)?;
        for row in page[16..].chunks_exact(FILE_ROW_SIZE) {
            scanned += 1;
            if row[58] == 6
                && row[96..102] == *b"report"
                && row[59] == 6
                && row[120..126] == *b"target"
            {
                assert_eq!(field(row, 0)?, expected);
                matches += 1;
            }
        }
        if next == 0 {
            break;
        }
        after = next;
    }
    assert_eq!(matches, 1);
    Ok(scanned)
}

fn benchmark(a: &mut Agent) -> Outcome<()> {
    verify_tool_context(a)?;
    const FILES: u64 = 96;
    const ROUNDS: usize = 300;
    let mut expected = 0;
    for index in 0..FILES {
        let selected = index == FILES - 1;
        let tag: &[u8] = if selected { b"target" } else { b"background" };
        let id = a.create(
            &format!("record_{index}"),
            b"report",
            tag,
            b"benchmark entry",
        )?;
        if selected {
            expected = id;
        }
    }
    let mut filters = Vec::new();
    filter(&mut filters, FS_TYPE, b"report");
    filter(&mut filters, FS_TAGS, b"target");
    let mut scan_ms = 0;
    let mut index_ms = 0;
    let mut scanned = 0;

    // Warm both paths, then reverse their order in the second batch.
    assert_eq!(a.lookup(&filters)?, expected);
    assert_eq!(scan_for_report(a, expected)?, FILES as usize);
    for indexed in [false, true, true, false] {
        let start = get_time();
        if indexed {
            for _ in 0..ROUNDS / 2 {
                assert_eq!(a.lookup(&filters)?, expected);
            }
            index_ms += get_time() - start;
        } else {
            for _ in 0..ROUNDS / 2 {
                scanned += scan_for_report(a, expected)?;
            }
            scan_ms += get_time() - start;
        }
    }
    assert_eq!(scanned, FILES as usize * ROUNDS);
    println!(
        "INDEX_BENCH files={} rounds={} scan_ms={} indexed_ms={} scan_rows={} matches_per_query=1",
        FILES, ROUNDS, scan_ms, index_ms, scanned
    );
    Ok(())
}

fn lease_test(a: &mut Agent) -> Outcome<()> {
    let file = a.create("leased_record", b"report", b"patrol", b"scheduler ready")?;
    let pid = checked(sys_agent_create("agent_scenario", AgentType::Worker, 0))?;
    let peer = a.peer(pid)?;
    let mut domain = AgentDomainInfo::default();
    checked(sys_agent_domain_info(pid as usize, &mut domain))?;
    a.call(
        FS_GRANT,
        &[
            Number(file),
            Number(pid),
            Number(peer.instance),
            Number(FILE_READ),
            Number(600),
        ],
    )?;
    reap(peer)?;
    let receipt = a.call(
        READ_WORKER_RECEIPT,
        &[Number(domain.domain_id), Number(domain.generation)],
    )?;
    assert_eq!(field(receipt, 0)?, pid);
    assert_eq!(field(receipt, 8)?, peer.instance);
    assert_eq!(field(receipt, 16)?, file);
    assert_eq!(field(receipt, 32)?, b"scheduler ready".len() as u64);
    assert_ne!(field(receipt, 40)?, 0);
    checked(sys_agent_domain_release(domain.domain_id))?;
    Ok(())
}

fn lease_worker(a: &mut Agent) -> Outcome<()> {
    let mut handle = 0;
    for _ in 0..200 {
        let result = capability_call(CapabilityOp::Next, &CapabilityRequest::default());
        if result > 0 {
            handle = result as u64;
            break;
        }
        sleep(10);
    }
    if handle == 0 {
        return Err(-2);
    }
    let mut info = CapabilityInfo::default();
    checked(capability_call(
        CapabilityOp::Info,
        &CapabilityRequest {
            handle,
            output: (&raw mut info) as u64,
            ..CapabilityRequest::default()
        },
    ))?;
    assert_eq!(info.rights, FILE_READ);
    let read_args = [Number(info.resource_id), Number(0), Number(32)];
    let reply = tool::call(FS_READ, handle, &read_args, &mut a.output)?;
    assert_eq!(reply.error, 0);
    assert_eq!(reply.data, b"scheduler ready");
    let mut self_domain = AgentDomainInfo::default();
    checked(sys_agent_domain_info(0, &mut self_domain))?;
    let forbidden = tool::call(
        READ_WORKER_RECEIPT,
        0,
        &[
            Number(self_domain.domain_id),
            Number(self_domain.generation),
        ],
        &mut a.output,
    )?;
    assert_eq!(forbidden.error, -13);
    let write_args = [Number(info.resource_id), Number(0), Bytes(b"changed")];
    let write = tool::call(FS_WRITE, handle, &write_args, &mut a.output)?;
    assert_eq!(write.error, -13);
    let remaining = info.lease_expiry_ms.saturating_sub(get_time() as u64);
    sleep(remaining as usize + 20);
    let expired = tool::call(FS_READ, handle, &read_args, &mut a.output)?;
    assert!(
        expired.error == -110,
        "expired read returned {}",
        expired.error
    );
    println!(
        "LEASE_TEST read=0 write={} expired={} context_sequence={}",
        -13, expired.error, expired.context_sequence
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
    } else if info.agent_type == AgentType::General as u32 {
        benchmark(&mut agent)
    } else if info.agent_type == AgentType::Auditor as u32 {
        lease_test(&mut agent)
    } else if info.agent_type == AgentType::Worker as u32 {
        lease_worker(&mut agent)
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
