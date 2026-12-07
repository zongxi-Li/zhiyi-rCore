//! Bounded native tool registry and dispatcher.

use crate::agent_runtime_abi::*;
use crate::capability::{self, CapabilityHandle};
use crate::mm::{frames_available, try_copy_from_user, try_copy_to_user, validate_user_write};
use crate::task::{ProcessControlBlock, current_process, current_user_token, pid2process};
use crate::timer::get_time_ms;
use alloc::{sync::Arc, vec::Vec};

pub type Outcome = Result<(), isize>;
pub type Handler = fn(&Arc<ProcessControlBlock>, u64, &Args<'_>, &mut Vec<u8>) -> Outcome;

#[derive(Clone, Copy)]
pub struct ArgDef {
    name: &'static str,
    kind: u8,
    limit: u16,
}

pub const fn arg(name: &'static str, kind: u8, limit: u16) -> ArgDef {
    ArgDef { name, kind, limit }
}

pub struct Tool {
    id: u32,
    name: &'static str,
    args: &'static [ArgDef],
    result_type: u32,
    max_result: usize,
    auth: u8,
    handle: Handler,
}

pub const fn tool(
    id: u32,
    name: &'static str,
    args: &'static [ArgDef],
    result_type: u32,
    max_result: usize,
    auth: u8,
    handle: Handler,
) -> Tool {
    Tool {
        id,
        name,
        args,
        result_type,
        max_result,
        auth,
        handle,
    }
}

pub const SELF_ONLY: u8 = 0;
pub const SCOPED: u8 = 1;

static TOOLS: &[Tool] = &[
    tool(
        QUERY_PROCESS,
        "query_process",
        &[arg("pid", ARG_U64, 8)],
        RESULT_RECORD,
        64,
        SCOPED,
        query_process,
    ),
    tool(
        GET_SYSTEM_STATUS,
        "get_system_status",
        &[],
        RESULT_RECORD,
        24,
        SELF_ONLY,
        system_status,
    ),
    tool(
        READ_CONTEXT,
        "read_context",
        &[arg("sequence", ARG_U64, 8)],
        RESULT_RECORD,
        512,
        SELF_ONLY,
        read_context,
    ),
    tool(
        QUERY_AGENT,
        "query_agent",
        &[arg("pid", ARG_U64, 8)],
        RESULT_RECORD,
        64,
        SCOPED,
        query_agent,
    ),
    tool(
        QUERY_DOMAIN,
        "query_domain",
        &[arg("domain", ARG_U64, 8), arg("generation", ARG_U64, 8)],
        RESULT_RECORD,
        48,
        SCOPED,
        query_domain,
    ),
    tool(
        READ_MONITOR_TRACE,
        "read_monitor_trace",
        &[arg("domain", ARG_U64, 8), arg("generation", ARG_U64, 8), arg("kind", ARG_U64, 8)],
        RESULT_RECORD,
        MONITOR_TRACE_RECORD_SIZE,
        SELF_ONLY,
        read_monitor_trace::<false>,
    ),
    tool(
        READ_MONITOR_TRACE_CONTEXT,
        "read_monitor_trace_context",
        &[arg("domain", ARG_U64, 8), arg("generation", ARG_U64, 8), arg("kind", ARG_U64, 8)],
        RESULT_RECORD,
        MONITOR_TRACE_CONTEXT_RECORD_SIZE,
        SELF_ONLY,
        read_monitor_trace::<true>,
    ),
    tool(
        READ_WORKER_RECEIPT,
        "read_worker_receipt",
        &[arg("domain", ARG_U64, 8), arg("generation", ARG_U64, 8)],
        RESULT_RECORD,
        48,
        SELF_ONLY,
        read_worker_receipt::<false>,
    ),
    tool(
        READ_WORKER_SNAPSHOT,
        "read_worker_snapshot",
        &[arg("domain", ARG_U64, 8), arg("generation", ARG_U64, 8)],
        RESULT_RECORD,
        64 + WORKER_SNAPSHOT_BYTES,
        SELF_ONLY,
        read_worker_receipt::<true>,
    ),
    tool(
        GET_RESOURCE_USAGE,
        "get_resource_usage",
        &[],
        RESULT_RECORD,
        72,
        SELF_ONLY,
        usage,
    ),
];

fn registry() -> impl Iterator<Item = &'static Tool> {
    TOOLS
        .iter()
        .chain(crate::agent_fs::TOOLS)
        .chain(crate::agent_loop::TOOLS)
}

pub struct Args<'a>([&'a [u8]; TOOL_MAX_ARGS]);

impl<'a> Args<'a> {
    pub fn number(&self, index: usize) -> u64 {
        le_u64(self.0[index], 0).unwrap_or_default()
    }
    pub fn bytes(&self, index: usize) -> &'a [u8] {
        self.0[index]
    }
    pub fn text(&self, index: usize) -> &'a str {
        core::str::from_utf8(self.bytes(index)).unwrap_or_default()
    }
}

fn next_arg<'a>(payload: &mut &'a [u8]) -> Result<(u8, &'a [u8]), isize> {
    let header = payload.get(..4).ok_or(-22isize)?;
    let size = le_u16(header, 2).ok_or(-22isize)? as usize;
    if header[1] != 0 {
        return Err(-22);
    }
    let value = payload.get(4..4 + size).ok_or(-22isize)?;
    *payload = &payload[4 + size..];
    Ok((header[0], value))
}

pub fn put(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn descriptor(tool: &Tool) -> [u8; TOOL_DESCRIPTOR_SIZE] {
    let mut out = [0; TOOL_DESCRIPTOR_SIZE];
    out[..4].copy_from_slice(&tool.id.to_le_bytes());
    out[4..8].copy_from_slice(&tool.result_type.to_le_bytes());
    out[8..12].copy_from_slice(&(tool.max_result as u32).to_le_bytes());
    out[12] = tool.args.len() as u8;
    out[13] = tool.auth;
    out[14] = tool.name.len() as u8;
    out[16..16 + tool.name.len()].copy_from_slice(tool.name.as_bytes());
    for (index, arg) in tool.args.iter().enumerate() {
        let base = 48 + index * 26;
        out[base] = arg.kind;
        out[base + 1] = arg.name.len() as u8;
        out[base + 2..base + 4].copy_from_slice(&arg.limit.to_le_bytes());
        out[base + 4..base + 4 + arg.name.len()].copy_from_slice(arg.name.as_bytes());
    }
    out
}

pub fn list(version: usize, index: usize, output: usize) -> isize {
    if version != RUNTIME_ABI_VERSION as usize {
        return -93;
    }
    let Some(tool) = registry().nth(index) else {
        return 0;
    };
    let data = descriptor(tool);
    try_copy_to_user(current_user_token(), output as *mut u8, &data)
        .map_or_else(|error| error, |()| data.len() as isize)
}

pub fn call(input: usize, output: usize, capacity: usize) -> isize {
    dispatch(input, output, capacity).unwrap_or_else(|error| error)
}

fn dispatch(input: usize, output: usize, capacity: usize) -> Result<isize, isize> {
    let caller = current_process();
    let token = current_user_token();
    let mut header = [0; TOOL_REQUEST_HEADER];
    try_copy_from_user(token, input as *const u8, &mut header)?;
    if le_u32(&header, 0) != Some(RUNTIME_ABI_VERSION) {
        return Err(-93);
    }
    let size = le_u32(&header, 4).ok_or(-22isize)? as usize;
    let mut tool_id = le_u32(&header, 8).ok_or(-22isize)?;
    let count = le_u16(&header, 12).ok_or(-22isize)? as usize;
    let request_id = le_u64(&header, 16).ok_or(-22isize)?;
    let cap = le_u64(&header, 24).ok_or(-22isize)?;
    if !(TOOL_REQUEST_HEADER..=TOOL_MAX_INPUT).contains(&size)
        || count > TOOL_MAX_ARGS
        || le_u16(&header, 14) != Some(0)
        || request_id == 0
    {
        return Err(-22);
    }
    {
        let inner = caller.inner_exclusive_access();
        let agent = inner.agent.as_ref().ok_or(-13isize)?;
        if request_id <= agent.last_tool_request {
            return Err(-114);
        }
    }
    let mut input_bytes = Vec::new();
    input_bytes
        .try_reserve_exact(size - TOOL_REQUEST_HEADER)
        .map_err(|_| -12isize)?;
    input_bytes.resize(size - TOOL_REQUEST_HEADER, 0);
    let data_ptr = input.checked_add(TOOL_REQUEST_HEADER).ok_or(-14isize)?;
    try_copy_from_user(token, data_ptr as *const u8, &mut input_bytes)?;
    let mut payload = &input_bytes[..];
    let tool = if tool_id == 0 {
        let (kind, name) = next_arg(&mut payload)?;
        if kind != ARG_TEXT || name.is_empty() || name.len() > 32 {
            return Err(-22);
        }
        registry().find(|tool| tool.name.as_bytes() == name)
    } else {
        registry().find(|tool| tool.id == tool_id)
    };
    let mut params = Args([&[]; TOOL_MAX_ARGS]);
    let parsed = if let Some(tool) = tool {
        tool_id = tool.id;
        (|| {
            if count != tool.args.len() || (tool.auth == SELF_ONLY && cap != 0) {
                return Err(-22isize);
            }
            for (index, schema) in tool.args.iter().enumerate() {
                let (kind, value) = next_arg(&mut payload)?;
                if kind != schema.kind
                    || value.len() > schema.limit as usize
                    || (kind == ARG_U64 && value.len() != 8)
                    || (kind == ARG_TEXT && core::str::from_utf8(value).is_err())
                {
                    return Err(-22);
                }
                params.0[index] = value;
            }
            if !payload.is_empty() {
                return Err(-22);
            }
            Ok(tool)
        })()
    } else {
        Err(-2)
    };
    let max_result = parsed.as_ref().map_or(0, |tool| tool.max_result);
    let needed = TOOL_RESPONSE_HEADER + max_result;
    if needed > TOOL_MAX_OUTPUT {
        return Err(-75);
    }
    if capacity < needed {
        return Err(-105);
    }
    validate_user_write(token, output as *mut u8, needed)?;
    let mut result = Vec::new();
    result.try_reserve_exact(needed).map_err(|_| -12isize)?;
    result.resize(TOOL_RESPONSE_HEADER, 0);
    {
        let mut inner = caller.inner_exclusive_access();
        let inner = &mut *inner;
        let agent = inner.agent.as_mut().ok_or(-13isize)?;
        agent.context.prepare_tool_record(&inner.memory_set)?;
        agent.last_tool_request = request_id;
    }
    let (mut error, result_type) = match parsed {
        Ok(tool) => (
            (tool.handle)(&caller, cap, &params, &mut result)
                .err()
                .unwrap_or(0),
            tool.result_type,
        ),
        Err(error) => (error, 0),
    };
    if result.len() > needed {
        error = -75;
    }
    if error != 0 {
        result.truncate(TOOL_RESPONSE_HEADER);
    }
    let sequence = {
        let mut inner = caller.inner_exclusive_access();
        let inner = &mut *inner;
        let agent = inner.agent.as_mut().ok_or(-13isize)?;
        let summary_input = if matches!(tool_id, FS_RECOVERY_KEY | FS_RECOVER) {
            &[][..]
        } else {
            &input_bytes
        };
        agent
            .context
            .record_tool(
                &inner.memory_set,
                request_id,
                tool_id,
                summary_input,
                error as i32,
                &result[TOOL_RESPONSE_HEADER..],
            )
            .unwrap_or(0)
    };
    let len = (result.len() - TOOL_RESPONSE_HEADER) as u32;
    result[..4].copy_from_slice(&RUNTIME_ABI_VERSION.to_le_bytes());
    result[4..8].copy_from_slice(&tool_id.to_le_bytes());
    result[8..16].copy_from_slice(&request_id.to_le_bytes());
    result[16..20].copy_from_slice(&(u32::from(error != 0)).to_le_bytes());
    result[20..24].copy_from_slice(&(error as i32).to_le_bytes());
    result[24..28].copy_from_slice(&(if error == 0 { result_type } else { 0 }).to_le_bytes());
    result[28..32].copy_from_slice(&len.to_le_bytes());
    result[32..40].copy_from_slice(&(sequence as u64).to_le_bytes());
    try_copy_to_user(token, output as *mut u8, &result)?;
    if matches!(tool_id, FS_READ | FS_READ_SNAPSHOT) && error == 0 && cap != 0 {
        let (bytes_read, snapshot) = if tool_id == FS_READ_SNAPSHOT {
            let data = &result[TOOL_RESPONSE_HEADER..];
            let content = &data[16..];
            let mut snapshot = crate::agent_domain::WorkerReadSnapshot {
                version: le_u64(data, 0).unwrap(),
                file_size: le_u64(data, 8).unwrap(),
                content: [0; WORKER_SNAPSHOT_BYTES],
            };
            snapshot.content[..content.len()].copy_from_slice(content);
            (content.len() as u64, Some(snapshot))
        } else {
            (u64::from(len), None)
        };
        crate::agent_domain::record_worker_read(
            &caller, params.number(0), cap, bytes_read, sequence as u64, snapshot,
        );
    }
    if tool_id == QUERY_FILE && error == 0 && sequence != 0 {
        let matches = le_u64(&result, TOOL_RESPONSE_HEADER + 8).unwrap_or_default();
        let file_id = if matches == 1 {
            le_u64(&result, TOOL_RESPONSE_HEADER + 16).unwrap_or_default()
        } else {
            0
        };
        crate::agent_domain::record_monitor_query(&caller, file_id, matches, sequence as u64);
    }
    Ok(result.len() as isize)
}

fn process_record(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
    agent_only: bool,
) -> Outcome {
    let pid = args.number(0) as usize;
    let target = if pid == 0 || pid == caller.getpid() {
        caller.clone()
    } else {
        let child = caller
            .inner_exclusive_access()
            .children
            .iter()
            .find(|child| child.getpid() == pid)
            .cloned();
        if let Some(child) = child {
            child
        } else {
            if cap == 0 {
                return Err(-13);
            }
            let target = pid2process(pid).ok_or(-2isize)?;
            let binding = target
                .inner_exclusive_access()
                .agent_domain
                .clone()
                .ok_or(-13isize)?;
            capability::query_domain(
                caller,
                CapabilityHandle(cap),
                binding.domain.id(),
                binding.generation,
            )?;
            target
        }
    };
    let inner = target.inner_exclusive_access();
    if inner.is_zombie || (agent_only && inner.agent.is_none()) {
        return Err(-2);
    }
    let (domain, generation) = inner
        .agent_domain
        .as_ref()
        .map_or((0, 0), |b| (b.domain.id(), b.generation));
    put(out, target.getpid() as u64);
    put(out, target.capability_space.instance());
    put(out, domain);
    put(out, generation);
    put(out, inner.thread_count() as u64);
    put(out, inner.agent.map_or(u64::MAX, |a| a.agent_type as u64));
    put(out, inner.agent.map_or(u64::MAX, |a| a.loop_state as u64));
    put(
        out,
        inner.agent.map_or(0, |a| a.heartbeat_interval_ms as u64),
    );
    Ok(())
}

fn query_process(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    process_record(caller, cap, args, out, false)
}

fn query_agent(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    process_record(caller, cap, args, out, true)
}

fn query_domain(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let id = args.number(0);
    let generation = args.number(1);
    let snap = if cap != 0 {
        capability::query_domain(caller, CapabilityHandle(cap), id, generation)?
    } else {
        let binding = caller
            .inner_exclusive_access()
            .agent_domain
            .clone()
            .ok_or(-13isize)?;
        if id == binding.domain.id() && generation == binding.generation {
            binding.domain.snapshot()
        } else {
            let snap = crate::agent_domain::query_owned_agent_domain(id, caller)?;
            if snap.generation != generation {
                return Err(-116);
            }
            snap
        }
    };
    for field in [
        snap.domain_id,
        snap.generation,
        snap.state as u64,
        snap.primary_pid as u64,
        snap.owner_pid as u64,
        snap.member_count as u64,
    ] {
        put(out, field);
    }
    Ok(())
}

fn read_monitor_trace<const INCLUDE_CONTEXT: bool>(
    caller: &Arc<ProcessControlBlock>,
    _: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let domain = crate::agent_domain::find_domain(args.number(0)).ok_or(-2isize)?;
    if let Some(trace) = domain.monitor_trace(caller, args.number(1), args.number(2))? {
        for field in [
            trace.pid,
            trace.instance,
            u64::from(trace.wake.event.kind),
            trace.wake.event.source,
            trace.wake.waiting_since_ms,
            trace.wake.event.timestamp_ms,
            trace.wake.dispatches_at_wait,
            trace.wake.dispatches_at_wake,
            trace.wake.wakeups,
            trace.dispatches_at_query,
            trace.file_id,
            trace.match_count,
            trace.context_sequence,
        ] {
            put(out, field);
        }
        if INCLUDE_CONTEXT {
            for field in [
                trace.primary_pid,
                trace.role as u64,
                trace.domain_id,
                trace.generation,
                trace.context_version,
                trace.context_timestamp_ms,
                trace.context_tool_id,
                trace.context_errno as u64,
            ] {
                put(out, field);
            }
        }
    }
    Ok(())
}

fn read_worker_receipt<const INCLUDE_SNAPSHOT: bool>(
    caller: &Arc<ProcessControlBlock>,
    _: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let domain = crate::agent_domain::find_domain(args.number(0)).ok_or(-2isize)?;
    if let Some(record) = domain.worker_read_receipt(caller, args.number(1))? {
        let snapshot = if INCLUDE_SNAPSHOT {
            let Some(snapshot) = record.snapshot else { return Ok(()) };
            crate::agent_fs::verify_snapshot_reader(caller, record.file_id)?;
            Some(snapshot)
        } else {
            None
        };
        for field in [
            record.pid,
            record.instance,
            record.file_id,
            record.handle,
            record.bytes_read,
            record.context_sequence,
        ] {
            put(out, field);
        }
        if let Some(snapshot) = snapshot {
            put(out, snapshot.version);
            put(out, snapshot.file_size);
            out.extend_from_slice(&snapshot.content[..record.bytes_read as usize]);
        }
    }
    Ok(())
}

fn read_context(
    caller: &Arc<ProcessControlBlock>,
    _: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let inner = caller.inner_exclusive_access();
    let path = &inner.agent.as_ref().ok_or(-13isize)?.context;
    let seq = args.number(0);
    if seq == 0 {
        let row = path.query_context(&inner.memory_set, 0)?;
        // ContextPathInfo has no padding.
        out.extend_from_slice(unsafe {
            core::slice::from_raw_parts(
                core::ptr::from_ref(&row).cast(),
                core::mem::size_of_val(&row),
            )
        });
    } else {
        let row = path.read_node(&inner.memory_set, seq)?;
        // ContextNode has no padding.
        out.extend_from_slice(unsafe {
            core::slice::from_raw_parts(
                core::ptr::from_ref(&row).cast(),
                core::mem::size_of_val(&row),
            )
        });
    }
    Ok(())
}

fn system_status(_: &Arc<ProcessControlBlock>, _: u64, _: &Args<'_>, out: &mut Vec<u8>) -> Outcome {
    put(out, get_time_ms() as u64);
    put(out, frames_available() as u64);
    put(out, crate::config::PAGE_SIZE as u64);
    Ok(())
}

fn usage(caller: &Arc<ProcessControlBlock>, _: u64, _: &Args<'_>, out: &mut Vec<u8>) -> Outcome {
    let inner = caller.inner_exclusive_access();
    let agent = inner.agent.as_ref().ok_or(-13isize)?;
    put(out, agent.context.size as u64);
    put(out, agent.context.count as u64);
    put(out, agent.regions.working_size as u64);
    put(out, inner.thread_count() as u64);
    put(out, inner.fd_table.iter().flatten().count() as u64);
    put(out, agent.last_tool_request);
    if let Some(runtime) = inner.agent_loop.as_ref() {
        put(out, runtime.dispatches);
        put(out, runtime.wakeups);
        put(out, runtime.wait_ms);
    }
    Ok(())
}
