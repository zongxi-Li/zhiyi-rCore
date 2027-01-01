//! Translate explicit RPC methods into the existing userspace ABI.
use super::json::{Json, Text, quote};
use alloc::vec;
use core::fmt::Write;
use user_lib::capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call};
use user_lib::tool::Argument::{Bytes, Number, Text as ToolText};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, context_query, get_time, getpid, sys_agent_create,
    sys_agent_domain_info, sys_agent_domain_info_by_id, sys_agent_domain_release, sys_agent_info,
};
use user_lib::{OpenFlags, agent_runtime_abi as abi, close, guest_root_list, open, read, tool};

// Three role records, recovery evidence and four bounded AgentFS names.
pub type Body = Text<1536>;
const ENCODING: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Copy)]
pub struct Error {
    pub code: &'static str,
    pub message: &'static str,
    pub retryable: bool,
    pub errno: Option<isize>,
}

impl Error {
    pub const fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code,
            message,
            retryable: false,
            errno: None,
        }
    }

    fn kernel(errno: isize) -> Self {
        let mut error = if matches!(errno, -1 | -13) {
            Self::new("NOT_AUTHORIZED", "Kernel denied the operation")
        } else {
            Self::new("KERNEL_ERRNO", "Kernel rejected the operation")
        };
        error.errno = Some(errno);
        error.retryable = matches!(errno, -11 | -16);
        error
    }
}

pub const INVALID_PARAMS: Error =
    Error::new("INVALID_PARAMS", "Invalid parameters for this method");
pub const NOT_FOUND: Error = Error::new("METHOD_NOT_FOUND", "Unknown RPC method");
pub const BUSY: Error = Error {
    retryable: true,
    ..Error::new("BRIDGE_BUSY", "Bridge response capacity exhausted")
};

#[path = "inference.rs"]
pub mod inference;
#[path = "team.rs"]
pub mod team;
#[path = "patrol.rs"]
pub mod patrol;

const FEATURES: &str = concat!(
    "[\"lab.sample\",\"lab.tune\",\"system.hello\",\"system.ping\",\"system.capabilities\",",
    "\"patrol.start\",\"patrol.poll\",\"patrol.cancel\",",
    "\"team.graph\",\"team.admit\",\"team.resume\",\"team.replan\",\"team.registry\",\"team.plan\",\"team.checklist\",\"team.start\",\"team.poll\",\"team.reply\",\"team.cancel\",",
    "\"inference.start\",\"inference.poll\",\"inference.reply\",\"inference.cancel\",",
    "\"agent.create\",\"agent.info\",\"domain.info\",\"domain.release\",\"capability.call\",",
    "\"agent.bind\",\"tool.list\",\"tool.call\",\"context.query\",\"file.query\",\"file.read\",",
    "\"file.write\",\"agent.message\",\"agent.loop.info\",",
    "\"terminal.open\",\"terminal.exchange\",\"shell.start\",\"shell.poll\",\"watch.start\",\"watch.status\",\"watch.cancel\",",
    "\"fs.list\",\"fs.read\",\"agent.programs\",\"agent.subject\",\"file.search\",\"file.grant_read\",\"file.create\",\"file.read_content\",\"file.write_text\",\"file.set_attribute\",\"context.record\",\"agent.worker_receipt\",\"agent.worker_snapshot\",\"agent.loop_trace\"]",
);
pub struct GuestTerminal {
    pid: usize,
    input: usize,
    output: usize,
    exit_code: Option<i32>,
}

impl GuestTerminal {
    #[inline(never)]
    fn start(command: Option<&str>) -> Result<Self, Error> {
        use user_lib::{dup, exec, exit, fork, pipe_with_nonblocking_ends};
        let (mut stdin, mut stdout) = ([0; 2], [0; 2]);
        let status = pipe_with_nonblocking_ends(&mut stdin, false, true);
        if status < 0 {
            return Err(Error::kernel(status));
        }
        let status = pipe_with_nonblocking_ends(&mut stdout, true, false);
        if status < 0 {
            stdin.into_iter().for_each(|fd| { close(fd); });
            return Err(Error::kernel(status));
        }
        let pid = fork();
        if pid == 0 {
            close(0);
            close(1);
            close(2);
            if dup(stdin[0]) != 0 || dup(stdout[1]) != 1 || dup(stdout[1]) != 2 {
                exit(126);
            }
            stdin.into_iter().chain(stdout).for_each(|fd| { close(fd); });
            if let Some(command) = command {
                let mut argument = vec![0u8; command.len() + 1];
                argument[..command.len()].copy_from_slice(command.as_bytes());
                exec("user_shell\0", &[
                    b"user_shell\0".as_ptr(), b"-c\0".as_ptr(), argument.as_ptr(), core::ptr::null(),
                ]);
            } else {
                exec("user_shell\0", &[core::ptr::null()]);
            }
            exit(127);
        }
        close(stdin[0]);
        close(stdout[1]);
        if pid < 0 {
            close(stdin[1]);
            close(stdout[0]);
            return Err(Error::kernel(pid));
        }
        Ok(Self { pid: pid as usize, input: stdin[1], output: stdout[0], exit_code: None })
    }

    pub fn observe_exit(&mut self, pid: usize, code: i32) {
        if self.pid == pid {
            self.exit_code = Some(code);
        }
    }

    #[inline(never)]
    fn start_shell(slot: &mut Option<Self>, args: &Args<'_>, body: &mut Body) -> Result<(), Error> {
        if slot.is_some() {
            return Err(Error::new("GUEST_SHELL_BUSY", "Collect the previous Guest command first"));
        }
        let command: Text<256> = args.json.text(args.field("command")?, 255).ok_or(INVALID_PARAMS)?;
        let command = command.as_str();
        if command.trim().is_empty() || command.chars().any(char::is_control) {
            return Err(INVALID_PARAMS);
        }
        let job = Self::start(Some(command))?;
        close(job.input);
        let pid = job.pid;
        *slot = Some(job);
        write!(body, r#"{{"pid":{pid}}}"#).map_err(|_| BUSY)
    }

    #[inline(never)]
    fn poll_shell(slot: &mut Option<Self>, pid: usize, body: &mut Body) -> Result<(), Error> {
        let job = slot.as_ref().filter(|job| job.pid == pid).ok_or(NOT_FOUND)?;
        let mut buffer = [0u8; 384];
        let len = read(job.output, &mut buffer);
        if len < 0 {
            return Err(Error::kernel(len));
        }
        let code = if len == 0 { job.exit_code } else { None };
        if let Some(code) = code {
            close(job.output);
            *slot = None;
            write!(body, r#"{{"pid":{pid},"exit_code":{code},"output_b64":""#).map_err(|_| BUSY)?;
        } else {
            write!(body, r#"{{"pid":{pid},"exit_code":null,"output_b64":""#).map_err(|_| BUSY)?;
        }
        write_base64(&buffer[..len as usize], body).map_err(|_| BUSY)?;
        body.write_str("\"}").map_err(|_| BUSY)
    }

    #[inline(never)]
    fn exchange(slot: &mut Option<Self>, input: &str, body: &mut Body) -> Result<(), Error> {
        use user_lib::{waitpid_nb, write as fd_write};
        let Some(terminal) = slot else {
            return Err(Error::new("GUEST_TERMINAL_CLOSED", "Open the Guest terminal first"));
        };
        let mut buffer = [0u8; 384];
        let len = read(terminal.output, &mut buffer);
        if len < 0 {
            return Err(Error::kernel(len));
        }
        let mut code = 0;
        let closed = len == 0 && waitpid_nb(terminal.pid, &mut code) != -2;
        let consumed = if closed || input.is_empty() { 0 } else { fd_write(terminal.input, input.as_bytes()) };
        if consumed < 0 {
            return Err(Error::kernel(consumed));
        }
        if closed {
            close(terminal.input);
            close(terminal.output);
            *slot = None;
        }
        write!(body, r#"{{"accepted":{consumed},"closed":{closed},"output_b64":""#).map_err(|_| BUSY)?;
        write_base64(&buffer[..len as usize], body).map_err(|_| BUSY)?;
        body.write_str("\"}").map_err(|_| BUSY)
    }
}

const WATCH_EVIDENCE_SIZE: usize = 72;

pub struct FileWatch {
    id: u64,
    pid: usize,
    file_id: u64,
    pipe: Option<usize>,
    evidence: [u8; WATCH_EVIDENCE_SIZE],
    filled: usize,
    exit_code: Option<i32>,
    cancelled: bool,
}

impl FileWatch {
    #[inline(never)]
    fn start(slot: &mut Option<Self>, file_id: u64) -> Result<(), Error> {
        use user_lib::{exit, fork, pipe_with_nonblocking_ends, write as fd_write};
        if let Some(old) = slot.as_mut() {
            old.collect()?;
            if old.exit_code.is_none() {
                return Err(Error::new("GUEST_WATCH_BUSY", "A Guest file watch is already active"));
            }
        }
        let id = slot.as_ref().map_or(1, |watch| watch.id + 1);
        let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
        runtime_reply(abi::FS_READ, &[Number(file_id), Number(0), Number(1)], &mut output)?;
        let mut pipe = [0; 2];
        checked(pipe_with_nonblocking_ends(&mut pipe, true, false))?;
        let pid = fork();
        if pid == 0 {
            close(pipe[0]);
            close(0);
            close(1);
            close(2);
            let result = Self::wait_for_file(file_id, &mut output).and_then(|evidence| {
                let mut bytes = [0u8; WATCH_EVIDENCE_SIZE];
                for (chunk, value) in bytes.chunks_exact_mut(8).zip(evidence) {
                    chunk.copy_from_slice(&value.to_le_bytes());
                }
                if fd_write(pipe[1], &bytes) != bytes.len() as isize {
                    return Err(Error::kernel(-5));
                }
                Ok(())
            });
            close(pipe[1]);
            exit(if result.is_ok() { 0 } else { 1 });
        }
        close(pipe[1]);
        if pid < 0 {
            close(pipe[0]);
            return Err(Error::kernel(pid));
        }
        if let Some(old) = slot.as_mut() {
            old.close_pipe();
        }
        *slot = Some(Self {
            id, pid: pid as usize, file_id, pipe: Some(pipe[0]), evidence: [0; WATCH_EVIDENCE_SIZE],
            filled: 0, exit_code: None, cancelled: false,
        });
        Ok(())
    }

    #[inline(never)]
    fn wait_for_file(file_id: u64, output: &mut [u8]) -> Result<[u64; WATCH_EVIDENCE_SIZE / 8], Error> {
        use user_lib::agent_loop;
        let subject = runtime_reply(abi::QUERY_AGENT, &[Number(0)], output)?;
        let instance = number(subject.data, 8)?;
        let domain = number(subject.data, 16)?;
        let generation = number(subject.data, 24)?;
        agent_loop::watch_file(file_id as usize).map_err(Error::kernel)?;
        let before = runtime_reply(abi::GET_RESOURCE_USAGE, &[], output)?;
        let wait_ms = number(before.data, 64)?;
        let dispatches = number(before.data, 48)?;
        let event = agent_loop::wait().map_err(Error::kernel)?;
        if event.kind != abi::FILE_CHANGED || event.source != file_id {
            return Err(Error::kernel(-5));
        }
        let after = runtime_reply(abi::GET_RESOURCE_USAGE, &[], output)?;
        Ok([
            event.source, event.value, event.timestamp_ms, instance, domain, generation,
            number(after.data, 64)?.saturating_sub(wait_ms),
            dispatches, number(after.data, 48)?,
        ])
    }

    fn close_pipe(&mut self) {
        if let Some(fd) = self.pipe.take() {
            close(fd);
        }
    }

    fn collect(&mut self) -> Result<(), Error> {
        if let Some(fd) = self.pipe {
            let received = read(fd, &mut self.evidence[self.filled..]);
            if received < 0 {
                return Err(Error::kernel(received));
            }
            self.filled += received as usize;
            if self.filled == self.evidence.len() || self.exit_code.is_some() {
                self.close_pipe();
            }
        }
        Ok(())
    }

    pub fn observe_exit(&mut self, pid: usize, code: i32) {
        if self.pid == pid {
            self.exit_code = Some(code);
        }
    }

    #[inline(never)]
    fn status(slot: &mut Option<Self>, body: &mut Body) -> Result<(), Error> {
        let Some(watch) = slot.as_mut() else {
            return body.write_str(r#"{"state":"idle"}"#).map_err(|_| BUSY);
        };
        watch.collect()?;
        let triggered = watch.filled == watch.evidence.len();
        let state = if watch.cancelled {
            "cancelled"
        } else if triggered {
            "triggered"
        } else if watch.exit_code.is_some() {
            "failed"
        } else {
            let mut info = AgentInfo::default();
            if sys_agent_info(watch.pid, &mut info) == 0 && info.loop_state == 3 {
                "waiting"
            } else {
                "starting"
            }
        };
        write!(body, r#"{{"watch_id":{},"file_id":{},"pid":{},"state":"{state}""#, watch.id, watch.file_id, watch.pid).map_err(|_| BUSY)?;
        if triggered && !watch.cancelled {
            for (index, name) in [
                "event_source", "version", "event_timestamp_ms", "instance", "domain_id",
                "generation", "wait_ms", "dispatches_before_wait", "dispatches_after_resume",
            ].into_iter().enumerate() {
                write!(body, r#","{name}":{}"#, number(&watch.evidence, index * 8)?).map_err(|_| BUSY)?;
            }
        }
        body.write_char('}').map_err(|_| BUSY)
    }

    fn cancel(slot: &mut Option<Self>, id: u64, body: &mut Body) -> Result<(), Error> {
        let watch = slot.as_mut().filter(|watch| watch.id == id).ok_or(NOT_FOUND)?;
        watch.collect()?;
        if watch.exit_code.is_none() && watch.filled != watch.evidence.len() {
            let result = user_lib::kill(watch.pid, user_lib::SignalFlags::SIGINT.bits());
            if result < 0 {
                return Err(Error::kernel(result));
            }
            watch.cancelled = true;
        }
        Self::status(slot, body)
    }
}

const ABI: &str = r#"{"agent":1,"domain":1,"capability":1,"runtime":1}"#;

#[derive(Clone, Copy)]
pub enum Method<'a> {
    Hello,
    LabSample,
    LabTune { boot: Text<17>, domain: u64, generation: u64, weight: u64, heartbeat: Option<u64> },
    Ping,
    Capabilities,
    AgentCreate {
        path: Text<128>,
        agent_type: AgentType,
        pages: usize,
    },
    AgentInfo(usize),
    DomainByPid(usize),
    DomainById(u64),
    DomainRelease(u64),
    Capability(CapabilityOp, CapabilityRequest),
    Bind,
    ToolList(usize),
    Runtime {
        target: [u64; 3],
        packet: &'a str,
        required_tool: u32,
    },
    LoopInfo([u64; 3]),
    LoopTrace {
        domain_id: u64,
        generation: u64,
        event: u32,
    },
    FileList(usize),
    FileRead(Text<128>, usize, usize),
    Programs,
    Team(&'a str, Args<'a>),
    Inference(&'a str, Args<'a>),
    WatchStart(u64),
    WatchStatus,
    WatchCancel(u64),
    TerminalOpen,
    TerminalExchange(Text<33>),
    ShellStart(Args<'a>),
    ShellPoll(usize),
    CreateFile(Text<64>),
    ReadContent {
        file_id: u64,
        offset: u64,
        limit: u64,
    },
    WriteText {
        file_id: u64,
        args: Args<'a>,
    },
    SetFileAttribute {
        file_id: u64,
        args: Args<'a>,
    },
    Subject(u64),
    ContextRecord(u64),
    WorkerReceipt {
        domain_id: u64,
        generation: u64,
        snapshot: bool,
    },
    Search {
        after: u64,
        args: Args<'a>,
    },
    GrantRead {
        file_id: u64,
        pid: u64,
        instance: u64,
        lease_ms: u64,
    },
}

impl<'a> Method<'a> {
    pub fn parse(name: &str, json: Json<'a>, params: usize) -> Result<Self, Error> {
        let args = Args {
            json,
            object: params,
        };
        match name {
            "system.hello" | "system.ping" | "system.capabilities" => {
                args.only(&[])?;
                Ok(match name {
                    "system.hello" => Self::Hello,
                    "system.ping" => Self::Ping,
                    _ => Self::Capabilities,
                })
            }
            "lab.sample" => {
                args.only(&[])?;
                Ok(Self::LabSample)
            }
            "lab.tune" => {
                args.only(&["boot_id", "domain_id", "generation", "weight", "heartbeat_ms"])?;
                let boot = json.text(args.field("boot_id")?, 16).ok_or(INVALID_PARAMS)?;
                let (weight, heartbeat) = if json.field(params,"weight").is_some() {
                    let w = args.positive("weight")?;
                    if w > 16 || json.field(params,"heartbeat_ms").is_some() { return Err(INVALID_PARAMS); }
                    (w, None)
                } else {
                    let ms = args.number("heartbeat_ms")?;
                    if ms != 0 && !(10..=60000).contains(&ms) { return Err(INVALID_PARAMS); }
                    (0, Some(ms))
                };
                Ok(Self::LabTune {boot,domain:args.positive("domain_id")?,generation:args.positive("generation")?,weight,heartbeat})
            }
            "agent.create" => {
                args.only(&["path", "agent_type", "context_pages"])?;
                let path: Text<128> = json.text(args.field("path")?, 127).ok_or(INVALID_PARAMS)?;
                if !path
                    .as_str()
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                {
                    return Err(INVALID_PARAMS);
                }
                let agent_type = match args.optional("agent_type", 0)? {
                    0 => AgentType::General,
                    1 => AgentType::Monitor,
                    2 => AgentType::Worker,
                    3 => AgentType::Coordinator,
                    4 => AgentType::Auditor,
                    _ => return Err(INVALID_PARAMS),
                };
                let pages = args.optional("context_pages", 0)?;
                if pages > 16 {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::AgentCreate {
                    path,
                    agent_type,
                    pages: pages as usize,
                })
            }
            "agent.info" => {
                args.only(&["pid"])?;
                Ok(Self::AgentInfo(args.number("pid")? as usize))
            }
            "domain.info" => {
                args.only(&["pid", "domain_id"])?;
                match (json.field(params, "pid"), json.field(params, "domain_id")) {
                    (Some(_), None) => Ok(Self::DomainByPid(args.number("pid")? as usize)),
                    (None, Some(_)) => Ok(Self::DomainById(args.number("domain_id")?)),
                    _ => Err(INVALID_PARAMS),
                }
            }
            "domain.release" => {
                args.only(&["domain_id"])?;
                Ok(Self::DomainRelease(args.number("domain_id")?))
            }
            "capability.call" => {
                args.only(&["operation", "request"])?;
                let req = Args {
                    json,
                    object: args.field("request")?,
                };
                let (op, request) = parse_capability(args.number("operation")?, req)?;
                Ok(Self::Capability(op, request))
            }
            "fs.list" => {
                args.only(&["offset"])?;
                let offset = args.optional("offset", 0)?;
                if offset > 4096 {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::FileList(offset as usize))
            }
            "fs.read" => {
                args.only(&["path", "offset", "limit"])?;
                let path: Text<128> = json.text(args.field("path")?, 127).ok_or(INVALID_PARAMS)?;
                let name = path.as_str();
                let offset = args.optional("offset", 0)?;
                let limit = args.optional("limit", 256)?;
                if name.is_empty()
                    || matches!(name, "." | "..")
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
                    || offset > 1_048_576
                    || !(1..=256).contains(&limit)
                {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::FileRead(path, offset as usize, limit as usize))
            }
            "agent.programs" => {
                args.only(&[])?;
                Ok(Self::Programs)
            }
            "agent.subject" => {
                args.only(&["pid"])?;
                Ok(Self::Subject(args.positive("pid")?))
            }
            "agent.loop_trace" => {
                args.only(&["domain_id", "generation", "event"])?;
                let event: Text<16> = json.text(args.field("event")?, 15).ok_or(INVALID_PARAMS)?;
                let event = match event.as_str() {
                    "heartbeat" => abi::HEARTBEAT,
                    "file_changed" => abi::FILE_CHANGED,
                    _ => return Err(INVALID_PARAMS),
                };
                Ok(Self::LoopTrace {
                    domain_id: args.positive("domain_id")?,
                    generation: args.positive("generation")?,
                    event,
                })
            }
            "agent.worker_receipt" | "agent.worker_snapshot" => {
                args.only(&["domain_id", "generation"])?;
                Ok(Self::WorkerReceipt {
                    domain_id: args.positive("domain_id")?,
                    generation: args.positive("generation")?,
                    snapshot: name == "agent.worker_snapshot",
                })
            }
            "context.record" => {
                args.only(&["sequence"])?;
                Ok(Self::ContextRecord(args.positive("sequence")?))
            }
            "file.search" => {
                args.only(&["after", "kind", "tag", "keyword", "name"])?;
                Ok(Self::Search {
                    after: args.optional("after", 0)?,
                    args,
                })
            }
            "file.create" => {
                args.only(&["name"])?;
                let name: Text<64> = json.text(args.field("name")?, 63).ok_or(INVALID_PARAMS)?;
                if name.as_str().is_empty() {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::CreateFile(name))
            }
            "file.read_content" => {
                args.only(&["file_id", "offset", "limit"])?;
                let offset = args.optional("offset", 0)?;
                let limit = args.optional("limit", 480)?;
                if offset > 64 * 1024 || !(1..=480).contains(&limit) {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::ReadContent {
                    file_id: args.positive("file_id")?,
                    offset,
                    limit,
                })
            }
            "file.write_text" => {
                args.only(&["file_id", "content"])?;
                args.field("content")?;
                Ok(Self::WriteText {
                    file_id: args.positive("file_id")?,
                    args,
                })
            }
            "file.set_attribute" => {
                args.only(&["file_id", "attribute", "value"])?;
                args.field("attribute")?;
                args.field("value")?;
                Ok(Self::SetFileAttribute {
                    file_id: args.positive("file_id")?,
                    args,
                })
            }
            "file.grant_read" => {
                args.only(&["file_id", "pid", "instance", "lease_ms"])?;
                let lease_ms = args.positive("lease_ms")?;
                if lease_ms > 60_000 {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::GrantRead {
                    file_id: args.positive("file_id")?,
                    pid: args.positive("pid")?,
                    instance: args.positive("instance")?,
                    lease_ms,
                })
            }
            "patrol.start" => Ok(Self::Team("patrol.start", args)),
            "patrol.poll" => Ok(Self::Team("patrol.poll", args)),
            "patrol.cancel" => Ok(Self::Team("patrol.cancel", args)),
            "team.registry" => Ok(Self::Team("team.registry", args)),
            "team.replan" => Ok(Self::Team("team.replan", args)),
            "team.resume" => Ok(Self::Team("team.resume", args)),
            "team.graph" => Ok(Self::Team("team.graph", args)),
            "team.admit" => Ok(Self::Team("team.admit", args)),
            "team.plan" => Ok(Self::Team("team.plan", args)),
            "team.checklist" => Ok(Self::Team("team.checklist", args)),
            "team.start" => Ok(Self::Team("team.start", args)),
            "team.poll" => Ok(Self::Team("team.poll", args)),
            "team.reply" => Ok(Self::Team("team.reply", args)),
            "team.cancel" => Ok(Self::Team("team.cancel", args)),
            "inference.start" => Ok(Self::Inference("inference.start", args)),
            "inference.poll" => Ok(Self::Inference("inference.poll", args)),
            "inference.reply" => Ok(Self::Inference("inference.reply", args)),
            "inference.cancel" => Ok(Self::Inference("inference.cancel", args)),
            "watch.start" => {
                args.only(&["file_id"])?;
                Ok(Self::WatchStart(args.positive("file_id")?))
            }
            "watch.status" => {
                args.only(&[])?;
                Ok(Self::WatchStatus)
            }
            "watch.cancel" => {
                args.only(&["watch_id"])?;
                Ok(Self::WatchCancel(args.positive("watch_id")?))
            }
            "shell.start" => {
                args.only(&["command"])?;
                args.field("command")?;
                Ok(Self::ShellStart(args))
            }
            "shell.poll" => {
                args.only(&["pid"])?;
                Ok(Self::ShellPoll(args.positive("pid")? as usize))
            }
            "terminal.open" => {
                args.only(&[])?;
                Ok(Self::TerminalOpen)
            }
            "terminal.exchange" => {
                args.only(&["input"])?;
                let field = args.field("input")?;
                let input = if json.raw(field) == "\"\"" {
                    Text::new()
                } else {
                    json.text(field, 32).ok_or(INVALID_PARAMS)?
                };
                Ok(Self::TerminalExchange(input))
            }
            "agent.bind" => {
                args.only(&[])?;
                Ok(Self::Bind)
            }
            "tool.list" => {
                args.only(&["index"])?;
                Ok(Self::ToolList(args.number("index")? as usize))
            }
            "agent.loop.info" => {
                args.only(&["pid", "domain_id", "generation"])?;
                Ok(Self::LoopInfo(args.target()?))
            }
            "tool.call" | "context.query" | "file.query" | "file.read" | "file.write"
            | "agent.message" => {
                args.only(&["pid", "domain_id", "generation", "packet_b64"])?;
                let packet = json
                    .raw(args.field("packet_b64")?)
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .ok_or(INVALID_PARAMS)?;
                let required_tool = match name {
                    "context.query" => abi::READ_CONTEXT,
                    "file.query" => abi::QUERY_FILE,
                    "file.read" => abi::FS_READ,
                    "file.write" => abi::FS_WRITE,
                    "agent.message" => abi::SEND_MESSAGE,
                    _ => 0,
                };
                Ok(Self::Runtime {
                    target: args.target()?,
                    packet,
                    required_tool,
                })
            }
            _ => Err(NOT_FOUND),
        }
    }

    pub fn needs_binding(&self) -> bool {
        if matches!(self, Self::Team("team.registry", _)) {
            return false;
        }
        matches!(
            self,
            Self::LabSample | Self::LabTune { .. }
                | Self::Runtime { .. }
                | Self::WatchStart(_)
                | Self::Team(..)
                | Self::Inference(..)
                | Self::WatchStatus
                | Self::WatchCancel(_)
                | Self::TerminalOpen
                | Self::TerminalExchange(_)
                | Self::ShellStart(_)
                | Self::ShellPoll(_)
                | Self::LoopInfo(_)
                | Self::LoopTrace { .. }
                | Self::Subject(_)
                | Self::Search { .. }
                | Self::ReadContent { .. }
                | Self::GrantRead { .. }
                | Self::CreateFile(_)
                | Self::WriteText { .. }
                | Self::SetFileAttribute { .. }
                | Self::ContextRecord(_)
                | Self::WorkerReceipt { .. }
        )
    }

    pub fn modifies(&self) -> bool {
        matches!(
            self,
            Self::Team("patrol.start" | "patrol.cancel" | "team.checklist" | "team.start" | "team.resume" | "team.replan" | "team.reply" | "team.cancel", _)
                | Self::Inference("inference.start" | "inference.reply" | "inference.cancel", _)
                | Self::LabTune { .. }
                | Self::AgentCreate { .. }
                | Self::WatchStart(_)
                | Self::WatchCancel(_)
                | Self::TerminalOpen
                | Self::TerminalExchange(_)
                | Self::ShellStart(_)
                | Self::ShellPoll(_)
                | Self::DomainRelease(_)
                | Self::GrantRead { .. }
                | Self::CreateFile(_)
                | Self::WriteText { .. }
                | Self::SetFileAttribute { .. }
                | Self::Bind
                | Self::Runtime { .. }
                | Self::Capability(
                    CapabilityOp::Create
                        | CapabilityOp::Delegate
                        | CapabilityOp::Restrict
                        | CapabilityOp::Revoke
                        | CapabilityOp::Rotate,
                    _
                )
        )
    }

    #[inline(never)]
    pub fn invoke(self, boot_id: &str, body: &mut Body, terminal: &mut Option<GuestTerminal>, shell: &mut Option<GuestTerminal>, watch: &mut Option<FileWatch>, job: &mut Option<inference::Job>, team: &mut Option<team::Team>, patrol: &mut Option<patrol::Patrol>) -> Result<(), Error> {
        let written = match self {
            Self::Hello => (|| {
                body.write_str(r#"{"protocol":"aob.rpc.v1","guest_os":"zhiyi-rCore","boot_id":"#)?;
                quote(boot_id, body)?;
                write!(
                    body,
                    r#","bridge_pid":{},"bridge_version":"0.1.0","abi":{ABI},"features":{FEATURES}}}"#,
                    getpid()
                )
            })(),
            Self::LabSample => return lab(boot_id, body, 0, None),
            Self::LabTune { boot,domain,generation,weight,heartbeat } => {
                let [_,d,g] = identity()?;
                if boot.as_str() != boot_id || (domain,generation) != (d,g) {
                    return Err(Error::new("LAB_STALE", "Refresh the Guest sample before tuning"));
                }
                return lab(boot_id, body, weight, heartbeat);
            }
            Self::Ping => write!(body, r#"{{"pong":true,"uptime_ms":{}}}"#, get_time()),
            Self::Capabilities => write!(body, r#"{{"abi":{ABI},"features":{FEATURES}}}"#),
            Self::AgentCreate {
                path,
                agent_type,
                pages,
            } => {
                let pid = checked(sys_agent_create(path.as_str(), agent_type, pages))?;
                let mut domain = AgentDomainInfo::default();
                if sys_agent_domain_info(pid, &mut domain) == 0 {
                    write!(
                        body,
                        r#"{{"pid":{pid},"domain_id":{},"generation":{}}}"#,
                        domain.domain_id, domain.generation
                    )
                } else {
                    write!(body, r#"{{"pid":{pid}}}"#)
                }
            }
            Self::AgentInfo(pid) => {
                let mut info = AgentInfo::default();
                checked(sys_agent_info(pid, &mut info))?;
                // AgentInfo.context_base is deliberately absent from the wire representation.
                write!(
                    body,
                    concat!(
                        r#"{{"abi_version":{},"pid":{},"agent_type":{},"loop_state":{},"heartbeat_interval_ms":{},"#,
                        r#""context_size":{},"context_pages":{},"context_count":{},"context_version":{}}}"#
                    ),
                    info.abi_version,
                    info.pid,
                    info.agent_type,
                    info.loop_state,
                    info.heartbeat_interval_ms,
                    info.context_size,
                    info.context_pages,
                    info.context_count,
                    info.context_version
                )
            }
            Self::DomainByPid(pid) => {
                let mut info = AgentDomainInfo::default();
                checked(sys_agent_domain_info(pid, &mut info))?;
                write_domain(body, &info)
            }
            Self::DomainById(id) => {
                let mut info = AgentDomainInfo::default();
                checked(sys_agent_domain_info_by_id(id, &mut info))?;
                write_domain(body, &info)
            }
            Self::DomainRelease(id) => {
                checked(sys_agent_domain_release(id))?;
                body.write_str(r#"{"released":true}"#)
            }
            Self::Capability(op, request) => return invoke_capability(op, request, body),
            Self::FileList(offset) => return invoke_file_list(offset, body),
            Self::FileRead(path, offset, limit) => {
                return invoke_file_read(path, offset, limit, body);
            }
            Self::Programs => return list_programs(body),
            Self::Team(op, args) if op.starts_with("patrol.") => return patrol::Patrol::invoke(patrol, args, op, boot_id, body),
            Self::Team(op, args) => return team::Team::invoke(team, patrol, args, op, boot_id, body),
            Self::Inference(op, args) => return inference::Job::invoke(job, args, op, boot_id, body),
            Self::WatchStart(file_id) => {
                FileWatch::start(watch, file_id)?;
                return FileWatch::status(watch, body);
            }
            Self::WatchStatus => return FileWatch::status(watch, body),
            Self::WatchCancel(id) => return FileWatch::cancel(watch, id, body),
            Self::ShellStart(args) => return GuestTerminal::start_shell(shell, &args, body),
            Self::ShellPoll(pid) => return GuestTerminal::poll_shell(shell, pid, body),
            Self::TerminalOpen => {
                if terminal.is_none() {
                    *terminal = Some(GuestTerminal::start(None)?);
                }
                write!(body, r#"{{"pid":{}}}"#, terminal.as_ref().unwrap().pid)
            }
            Self::TerminalExchange(input) => {
                return GuestTerminal::exchange(terminal, input.as_str(), body);
            }
            Self::CreateFile(name) => return create_file(name.as_str(), body),
            Self::ReadContent { file_id, offset, limit } => {
                return read_content(file_id, offset, limit, body);
            }
            Self::WriteText { file_id, args } => return write_text(file_id, &args, body),
            Self::SetFileAttribute { file_id, args } => {
                return set_file_attribute(file_id, &args, body);
            }
            Self::Subject(pid) => return inspect_subject(pid, body),
            Self::ContextRecord(sequence) => return read_context_record(sequence, body),
            Self::WorkerReceipt {
                domain_id,
                generation,
                snapshot,
            } => return worker_receipt(domain_id, generation, snapshot, body),
            Self::Search { after, args } => return search_files(after, &args, body),
            Self::GrantRead {
                file_id,
                pid,
                instance,
                lease_ms,
            } => {
                return grant_read(file_id, pid, instance, lease_ms, body);
            }
            Self::Bind => {
                let [pid, domain, generation] = identity()?;
                write!(
                    body,
                    r#"{{"pid":{pid},"domain_id":{domain},"generation":{generation}}}"#
                )
            }
            Self::ToolList(index) => {
                let mut descriptor = [0; abi::TOOL_DESCRIPTOR_SIZE];
                if !tool::list(index, &mut descriptor).map_err(Error::kernel)? {
                    body.write_str(r#"{"done":true}"#)
                } else {
                    write_blob("descriptor_b64", &descriptor, body)
                }
            }
            Self::Runtime {
                target,
                packet,
                required_tool,
            } => {
                check_identity(target)?;
                return invoke_runtime(packet, required_tool, body);
            }
            Self::LoopTrace {
                domain_id,
                generation,
                event,
            } => {
                return monitor_trace(domain_id, generation, event, body);
            }
            Self::LoopInfo(target) => {
                check_identity(target)?;
                return Self::AgentInfo(0).invoke(boot_id, body, terminal, shell, watch, job, team, patrol);
            }
        };
        written.map_err(|_| BUSY)
    }
}

#[inline(never)]
fn invoke_file_list(offset: usize, body: &mut Body) -> Result<(), Error> {
    let mut listing = [0u8; 1024];
    let count = checked(guest_root_list(offset, &mut listing))?;
    let entries = listing[..count.min(listing.len())]
        .split(|byte| *byte == b'\n')
        .filter(|name| !name.is_empty());
    let has_more = entries.clone().count() > 6;
    let visible = entries.clone().take(6);
    body.write_str(r#"{"path":".","offset":"#)
        .and_then(|_| {
            write!(
                body,
                "{offset},\"next_offset\":{},\"has_more\":{has_more},\"entries\":[",
                offset + visible.clone().count()
            )
        })
        .map_err(|_| BUSY)?;
    for (index, raw_name) in visible.enumerate() {
        if index > 0 {
            body.write_char(',').map_err(|_| BUSY)?;
        }
        let name = core::str::from_utf8(raw_name)
            .map_err(|_| Error::new("FILE_NAME_INVALID", "Guest file name is not UTF-8"))?;
        body.write_str(r#"{"name":"#).map_err(|_| BUSY)?;
        quote(name, body).map_err(|_| BUSY)?;
        body.write_str(r#","type":"file"}"#).map_err(|_| BUSY)?;
    }
    body.write_str("]}").map_err(|_| BUSY)
}

#[inline(never)]
fn invoke_file_read(
    path: Text<128>,
    offset: usize,
    limit: usize,
    body: &mut Body,
) -> Result<(), Error> {
    let fd = open(path.as_str(), OpenFlags::RDONLY);
    if fd < 0 {
        return Err(Error::new("FILE_NOT_FOUND", "Guest file does not exist"));
    }
    let mut buffer = [0u8; 512];
    let mut skipped = offset;
    let mut output = [0u8; 256];
    let mut count = 0usize;
    while count < limit {
        let read_count = read(fd as usize, &mut buffer);
        if read_count <= 0 {
            break;
        }
        let read_count = read_count as usize;
        if skipped >= read_count {
            skipped -= read_count;
            continue;
        }
        let start = skipped;
        skipped = 0;
        let copy_count = (read_count - start).min(limit - count);
        output[count..count + copy_count].copy_from_slice(&buffer[start..start + copy_count]);
        count += copy_count;
    }
    let _ = close(fd as usize);
    if output[..count].iter().any(|byte| {
        *byte == 0 || (*byte < 0x20 && !matches!(*byte, b'\t' | b'\n' | b'\r')) || *byte == 0x7f
    }) {
        return Err(Error::new("FILE_BINARY", "Guest file is not UTF-8 text"));
    }
    let valid_count = (0..=count)
        .rev()
        .find(|&end| core::str::from_utf8(&output[..end]).is_ok())
        .ok_or_else(|| Error::new("FILE_BINARY", "Guest file is not UTF-8 text"))?;
    if count > 0 && valid_count == 0 {
        return Err(Error::new("FILE_BINARY", "Guest file is not UTF-8 text"));
    }
    let content = core::str::from_utf8(&output[..valid_count])
        .map_err(|_| Error::new("FILE_BINARY", "Guest file is not UTF-8 text"))?;
    let next_offset = offset.saturating_add(valid_count);
    write!(body, r#"{{"path":"#).map_err(|_| BUSY)?;
    quote(path.as_str(), body).map_err(|_| BUSY)?;
    write!(
        body,
        r#","offset":{offset},"next_offset":{next_offset},"eof":{},"content":"#,
        count < limit
    )
    .map_err(|_| BUSY)?;
    quote(content, body).map_err(|_| BUSY)?;
    body.write_str("}").map_err(|_| BUSY)
}

#[derive(Clone, Copy)]
pub struct Args<'a> {
    json: Json<'a>,
    object: usize,
}

impl Args<'_> {
    fn target(&self) -> Result<[u64; 3], Error> {
        Ok([
            self.number("pid")?,
            self.number("domain_id")?,
            self.number("generation")?,
        ])
    }
    fn only(&self, fields: &[&str]) -> Result<(), Error> {
        self.json
            .allows(self.object, fields)
            .then_some(())
            .ok_or(INVALID_PARAMS)
    }

    fn field(&self, name: &str) -> Result<usize, Error> {
        self.json.field(self.object, name).ok_or(INVALID_PARAMS)
    }

    fn number(&self, name: &str) -> Result<u64, Error> {
        self.json.uint(self.field(name)?).ok_or(INVALID_PARAMS)
    }

    fn positive(&self, name: &str) -> Result<u64, Error> {
        let value = self.number(name)?;
        if value == 0 {
            Err(INVALID_PARAMS)
        } else {
            Ok(value)
        }
    }
    fn optional(&self, name: &str, default: u64) -> Result<u64, Error> {
        match self.json.field(self.object, name) {
            Some(index) => self.json.uint(index).ok_or(INVALID_PARAMS),
            None => Ok(default),
        }
    }
}

fn identity() -> Result<[u64; 3], Error> {
    let mut domain = AgentDomainInfo::default();
    checked(sys_agent_domain_info(0, &mut domain))?;
    Ok([getpid() as u64, domain.domain_id, domain.generation])
}

fn check_identity(expected: [u64; 3]) -> Result<(), Error> {
    if expected == identity()? {
        Ok(())
    } else {
        Err(Error::kernel(-13))
    }
}

fn write_blob(key: &str, bytes: &[u8], body: &mut Body) -> core::fmt::Result {
    write!(body, r#"{{"{key}":""#)?;
    write_base64(bytes, body)?;
    body.write_str("\"}")
}

fn write_base64(bytes: &[u8], body: &mut Body) -> core::fmt::Result {
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as usize;
        let b = *chunk.get(1).unwrap_or(&0) as usize;
        let c = *chunk.get(2).unwrap_or(&0) as usize;
        for (i, value) in [
            a >> 2,
            ((a & 3) << 4) | (b >> 4),
            ((b & 15) << 2) | (c >> 6),
            c & 63,
        ]
        .into_iter()
        .enumerate()
        {
            body.write_char(if i > chunk.len() {
                '='
            } else {
                char::from(ENCODING[value])
            })?;
        }
    }
    Ok(())
}

#[inline(never)]
fn invoke_runtime(encoded: &str, required: u32, body: &mut Body) -> Result<(), Error> {
    if encoded.is_empty() || encoded.len() > 3000 || !encoded.len().is_multiple_of(4) {
        return Err(INVALID_PARAMS);
    }
    let mut input = vec![0; encoded.len() / 4 * 3];
    let mut len = 0;
    for (i, chunk) in encoded.as_bytes().chunks_exact(4).enumerate() {
        let last = i + 1 == encoded.len() / 4;
        let pad = if chunk[2..] == *b"==" {
            2
        } else if chunk[3] == b'=' {
            1
        } else {
            0
        };
        if !last && pad != 0 {
            return Err(INVALID_PARAMS);
        }
        let mut word = 0u32;
        for (pos, &b) in chunk.iter().enumerate() {
            let value = if pos >= 4 - pad {
                0
            } else {
                ENCODING
                    .iter()
                    .position(|n| *n == b)
                    .ok_or(INVALID_PARAMS)? as u32
            };
            word = (word << 6) | value;
        }
        if (pad == 2 && word & 0xf000 != 0) || (pad == 1 && word & 0xc0 != 0) {
            return Err(INVALID_PARAMS);
        }
        let n = 3 - pad;
        input[len..len + n].copy_from_slice(&word.to_be_bytes()[1..1 + n]);
        len += n;
    }
    input.truncate(len);
    let id = abi::le_u32(&input, 8).ok_or(INVALID_PARAMS)?;
    if id == 0 || (required != 0 && required != id) {
        return Err(INVALID_PARAMS);
    }
    if matches!(id, abi::FS_RECOVERY_KEY | abi::FS_RECOVER) {
        return Err(Error::kernel(-13));
    }
    // Limit the read-only operations whose native maximum exceeds one AOB response.
    if matches!(id, abi::FS_READ | abi::QUERY_FILE | abi::FS_LIST) {
        let num_at = if id == abi::FS_READ { 60 } else { 48 };
        let limit = if id == abi::FS_READ { 640 } else { 2 };
        if abi::le_u64(&input, num_at).is_none_or(|v| v > limit) {
            return Err(INVALID_PARAMS);
        }
    }
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = tool::call_packet(&mut input, &mut output).map_err(Error::kernel)?;
    write_blob("reply_b64", reply, body).map_err(|_| BUSY)
}

fn parse_capability(
    operation: u64,
    args: Args<'_>,
) -> Result<(CapabilityOp, CapabilityRequest), Error> {
    let mut req = CapabilityRequest::default();
    let op = match operation {
        0 => {
            args.only(&["domain_id", "generation", "rights", "lease_ms"])?;
            req.domain_id = args.number("domain_id")?;
            req.generation = args.number("generation")?;
            req.rights = args.number("rights")?;
            req.lease_ms = args.number("lease_ms")?;
            CapabilityOp::Create
        }
        1 | 4 => {
            args.only(&["handle"])?;
            req.handle = args.number("handle")?;
            if operation == 1 {
                CapabilityOp::Info
            } else {
                CapabilityOp::Revoke
            }
        }
        2 => {
            args.only(&[
                "handle",
                "rights",
                "lease_ms",
                "target_pid",
                "target_instance",
            ])?;
            req.handle = args.number("handle")?;
            req.rights = args.number("rights")?;
            req.lease_ms = args.number("lease_ms")?;
            req.target_pid = args.number("target_pid")?;
            req.target_instance = args.number("target_instance")?;
            CapabilityOp::Delegate
        }
        3 => {
            args.only(&["handle", "rights", "lease_ms"])?;
            req.handle = args.number("handle")?;
            req.rights = args.number("rights")?;
            req.lease_ms = args.optional("lease_ms", 0)?;
            CapabilityOp::Restrict
        }
        5 | 8 => {
            args.only(&["handle", "domain_id", "generation"])?;
            req.handle = if operation == 8 {
                args.optional("handle", 0)?
            } else {
                args.number("handle")?
            };
            req.domain_id = args.number("domain_id")?;
            req.generation = args.number("generation")?;
            if operation == 5 {
                CapabilityOp::QueryDomain
            } else {
                CapabilityOp::Rotate
            }
        }
        6 => {
            args.only(&["domain_id", "target_pid"])?;
            req.domain_id = args.number("domain_id")?;
            req.target_pid = args.number("target_pid")?;
            CapabilityOp::Subject
        }
        7 => {
            args.only(&["handle"])?;
            req.handle = args.optional("handle", 0)?;
            CapabilityOp::Next
        }
        _ => return Err(INVALID_PARAMS),
    };
    Ok((op, req))
}

fn invoke_capability(
    op: CapabilityOp,
    mut request: CapabilityRequest,
    body: &mut Body,
) -> Result<(), Error> {
    let written = match op {
        CapabilityOp::Info => {
            let mut info = CapabilityInfo::default();
            request.output = core::ptr::from_mut(&mut info).addr() as u64;
            checked(capability_call(op, &request))?;
            write!(
                body,
                concat!(
                    r#"{{"version":{},"capability_id":{},"domain_id":{},"generation":{},"rights":{},"#,
                    r#""resource_type":{},"resource_id":{},"lease_expiry_ms":{},"delegation_depth":{},"revoked":{}}}"#
                ),
                info.version,
                info.capability_id,
                info.domain_id,
                info.generation,
                info.rights,
                info.resource_type,
                info.resource_id,
                info.lease_expiry_ms,
                info.delegation_depth,
                info.revoked != 0
            )
        }
        CapabilityOp::QueryDomain => {
            let mut info = AgentDomainInfo::default();
            request.output = core::ptr::from_mut(&mut info).addr() as u64;
            checked(capability_call(op, &request))?;
            write_domain(body, &info)
        }
        _ => {
            let result = checked(capability_call(op, &request))?;
            let field = match op {
                CapabilityOp::Create | CapabilityOp::Delegate | CapabilityOp::Next => "handle",
                CapabilityOp::Subject => "target_instance",
                CapabilityOp::Rotate => "generation",
                _ => "value",
            };
            write!(body, r#"{{"{field}":{result}}}"#)
        }
    };
    written.map_err(|_| BUSY)
}

fn write_domain(body: &mut impl Write, info: &AgentDomainInfo) -> core::fmt::Result {
    write!(
        body,
        concat!(
            r#"{{"abi_version":{},"state":{},"domain_id":{},"generation":{},"process_generation":{},"#,
            r#""owner_pid":{},"primary_pid":{},"member_count":{},"last_exit_code":{},"has_exit_code":{}}}"#
        ),
        info.abi_version,
        info.state,
        info.domain_id,
        info.generation,
        info.process_generation,
        info.owner_pid,
        info.primary_pid,
        info.member_count,
        info.last_exit_code,
        info.has_exit_code != 0
    )
}

fn checked(result: isize) -> Result<usize, Error> {
    if result < 0 {
        Err(Error::kernel(result))
    } else {
        Ok(result as usize)
    }
}

#[derive(Clone, Copy)]
struct FileFilters {
    len: usize,
    bytes: [u8; 240],
}

impl Default for FileFilters {
    fn default() -> Self {
        Self {
            len: 0,
            bytes: [0; 240],
        }
    }
}

impl FileFilters {
    fn add(&mut self, args: &Args<'_>, name: &str, field: u8, max: usize) -> Result<(), Error> {
        let Some(index) = args.json.field(args.object, name) else {
            return Ok(());
        };
        let word: Text<80> = args.json.text(index, max).ok_or(INVALID_PARAMS)?;
        let bytes = word.as_str().as_bytes();
        if bytes.is_empty() {
            return Err(INVALID_PARAMS);
        }
        let end = self.len + 4 + bytes.len();
        let filter = self.bytes.get_mut(self.len..end).ok_or(INVALID_PARAMS)?;
        filter[..2].copy_from_slice(&[field, 0]);
        filter[2..4].copy_from_slice(&(bytes.len() as u16).to_le_bytes());
        filter[4..].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

fn installed_program(path: &str) -> bool {
    let fd = open(path, OpenFlags::RDONLY);
    if fd < 0 {
        return false;
    }
    let mut header = [0; 20];
    let count = read(fd as usize, &mut header);
    close(fd as usize);
    count == 20 && header[..6] == *b"\x7fELF\x02\x01" && header[18..20] == [243, 0]
}

fn list_programs(body: &mut Body) -> Result<(), Error> {
    let programs = [
        (
            "agent_file_worker\0",
            r#"{"path":"agent_file_worker","agent_type":"worker","purpose":"read a file authorized by a short lease"}"#,
        ),
        (
            "agent_loop_monitor\0",
            r#"{"path":"agent_loop_monitor","agent_type":"monitor","purpose":"create a test patrol file and verify file-change and heartbeat wakeups"}"#,
        ),
    ];
    body.write_str(r#"{"programs":["#).map_err(|_| BUSY)?;
    let mut separator = "";
    for (path, descriptor) in programs {
        if installed_program(path) {
            body.write_str(separator).map_err(|_| BUSY)?;
            body.write_str(descriptor).map_err(|_| BUSY)?;
            separator = ",";
        }
    }
    body.write_str("]}").map_err(|_| BUSY)
}

fn runtime_reply<'a>(
    id: u32,
    args: &[tool::Argument<'_>],
    output: &'a mut [u8],
) -> Result<tool::Reply<'a>, Error> {
    let reply = tool::call(id, 0, args, output).map_err(Error::kernel)?;
    if reply.error != 0 {
        return Err(Error::kernel(reply.error as isize));
    }
    Ok(reply)
}

fn number(bytes: &[u8], offset: usize) -> Result<u64, Error> {
    abi::le_u64(bytes, offset).ok_or_else(|| Error::kernel(-5))
}

#[inline(never)]
fn inspect_subject(pid: u64, body: &mut Body) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(abi::QUERY_AGENT, &[Number(pid)], &mut output)?;
    write!(
        body,
        r#"{{"pid":{},"instance":{},"domain_id":{},"generation":{},"agent_type":{}}}"#,
        number(reply.data, 0)?,
        number(reply.data, 8)?,
        number(reply.data, 16)?,
        number(reply.data, 24)?,
        number(reply.data, 40)?
    )
    .map_err(|_| BUSY)
}

#[inline(never)]
fn search_files(after: u64, args: &Args<'_>, body: &mut Body) -> Result<(), Error> {
    let mut filters = FileFilters::default();
    filters.add(args, "kind", abi::FS_TYPE, 24)?;
    filters.add(args, "tag", abi::FS_TAGS, 64)?;
    filters.add(args, "keyword", abi::FS_KEYWORD, 72)?;
    filters.add(args, "name", abi::FS_NAME, 63)?;
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(
        abi::QUERY_FILE,
        &[
            Number(after),
            Number(1),
            Bytes(&filters.bytes[..filters.len]),
        ],
        &mut output,
    )?;
    render_search(reply, body)
}

fn render_search(reply: tool::Reply<'_>, body: &mut impl Write) -> Result<(), Error> {
    let next = number(reply.data, 0)?;
    let count = number(reply.data, 8)?;
    write!(
        body,
        r#"{{"next":{next},"context_sequence":{},"files":["#,
        reply.context_sequence
    )
    .map_err(|_| BUSY)?;
    if count == 1 {
        let row = reply
            .data
            .get(16..16 + abi::FILE_ROW_SIZE)
            .ok_or_else(|| Error::kernel(-5))?;
        write!(
            body,
            r#"{{"file_id":{},"owner_domain_id":{},"version":{}"#,
            number(row, 0)?,
            number(row, 16)?,
            number(row, 24)?
        )
        .map_err(|_| BUSY)?;
        for (key, start, len) in [
            ("name", 72, row[57]),
            ("kind", 96, row[58]),
            ("tags", 120, row[59]),
        ] {
            let value = row
                .get(start..start + len as usize)
                .ok_or_else(|| Error::kernel(-5))?;
            let value = core::str::from_utf8(value).map_err(|_| Error::kernel(-5))?;
            write!(body, ",\"{key}\":").map_err(|_| BUSY)?;
            quote(value, body).map_err(|_| BUSY)?;
        }
        body.write_char('}').map_err(|_| BUSY)?;
    }
    body.write_str("]}").map_err(|_| BUSY)
}

#[inline(never)]
fn create_file(name: &str, body: &mut Body) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(abi::FS_CREATE, &[ToolText(name)], &mut output)?;
    write!(body, r#"{{"file_id":{}}}"#, number(reply.data, 0)?).map_err(|_| BUSY)
}

#[inline(never)]
fn read_content(file_id: u64, offset: u64, limit: u64, body: &mut Body) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let args = [Number(file_id), Number(offset), Number(limit)];
    let reply = runtime_reply(abi::FS_READ, &args, &mut output)?;
    let bytes_read = reply.data.len() as u64;
    write!(
        body,
        concat!(
            r#"{{"file_id":{file_id},"offset":{offset},"bytes_read":{bytes_read},"next_offset":{},"#,
            r#""eof":{},"context_sequence":{},"content_b64":""#
        ),
        offset + bytes_read,
        bytes_read < limit,
        reply.context_sequence,
        file_id = file_id,
        offset = offset,
        bytes_read = bytes_read,
    )
    .map_err(|_| BUSY)?;
    write_base64(reply.data, body).map_err(|_| BUSY)?;
    body.write_str("\"}").map_err(|_| BUSY)
}

#[inline(never)]
fn write_text(file_id: u64, args: &Args<'_>, body: &mut Body) -> Result<(), Error> {
    let content: Text<256> = args
        .json
        .text(args.field("content")?, 255)
        .ok_or(INVALID_PARAMS)?;
    let content = content.as_str();
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let args = [Number(file_id), Number(0), Bytes(content.as_bytes())];
    let reply = runtime_reply(abi::FS_WRITE, &args, &mut output)?;
    write!(
        body,
        r#"{{"file_id":{file_id},"bytes_written":{},"version":{},"context_sequence":{}}}"#,
        number(reply.data, 0)?,
        number(reply.data, 8)?,
        reply.context_sequence,
    )
    .map_err(|_| BUSY)
}

#[inline(never)]
fn set_file_attribute(file_id: u64, args: &Args<'_>, body: &mut Body) -> Result<(), Error> {
    let attribute: Text<8> = args
        .json
        .text(args.field("attribute")?, 7)
        .ok_or(INVALID_PARAMS)?;
    let attribute = attribute.as_str();
    let key = match attribute {
        "kind" => abi::FS_TYPE,
        "tags" => abi::FS_TAGS,
        _ => return Err(INVALID_PARAMS),
    };
    let value: Text<65> = args
        .json
        .text(args.field("value")?, 64)
        .ok_or(INVALID_PARAMS)?;
    let value = value.as_str();
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(
        abi::FS_ATTR_SET,
        &[
            Number(file_id),
            Number(u64::from(key)),
            Bytes(value.as_bytes()),
        ],
        &mut output,
    )?;
    write!(
        body,
        r#"{{"file_id":{file_id},"attribute":"{attribute}","context_sequence":{},"value":"#,
        reply.context_sequence
    )
    .map_err(|_| BUSY)?;
    quote(value, body).map_err(|_| BUSY)?;
    body.write_char('}').map_err(|_| BUSY)
}

#[inline(never)]
fn grant_read(
    file_id: u64,
    pid: u64,
    instance: u64,
    lease_ms: u64,
    body: &mut Body,
) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let subject = runtime_reply(abi::QUERY_AGENT, &[Number(pid)], &mut output)?;
    if number(subject.data, 8)? != instance || number(subject.data, 40)? != AgentType::Worker as u64
    {
        return Err(Error::kernel(-13));
    }
    let domain_id = number(subject.data, 16)?;
    let generation = number(subject.data, 24)?;
    let args = [
        Number(file_id),
        Number(pid),
        Number(instance),
        Number(abi::FILE_READ),
        Number(lease_ms),
    ];
    let grant = runtime_reply(abi::FS_GRANT, &args, &mut output)?;
    write!(
        body,
        concat!(
            r#"{{"handle":{},"file_id":{},"pid":{},"instance":{},"domain_id":{},"generation":{},"#,
            r#""rights":["FILE_READ"],"lease_ms":{},"context_sequence":{}}}"#
        ),
        number(grant.data, 0)?,
        file_id,
        pid,
        instance,
        domain_id,
        generation,
        lease_ms,
        grant.context_sequence
    )
    .map_err(|_| BUSY)
}

#[inline(never)]
fn read_context_record(sequence: u64, body: &mut Body) -> Result<(), Error> {
    let path = context_query(Some(sequence)).map_err(Error::kernel)?;
    let node = path
        .matched_node()
        .map_err(Error::kernel)?
        .ok_or_else(|| Error::kernel(-2))?;
    if node.reserved != abi::TOOL_CONTEXT_MARKER {
        return Err(Error::kernel(-22));
    }
    let tool_id = abi::le_u32(&node.request, 8).ok_or_else(|| Error::kernel(-5))?;
    let errno = abi::le_u32(&node.result, 0).ok_or_else(|| Error::kernel(-5))? as i32;
    write!(
        body,
        r#"{{"sequence":{},"timestamp_ms":{},"tool_id":{tool_id},"errno":{errno}"#,
        node.sequence, node.timestamp,
    )
    .map_err(|_| BUSY)?;
    let mut descriptor = [0; abi::TOOL_DESCRIPTOR_SIZE];
    for index in 0.. {
        if !tool::list(index, &mut descriptor).map_err(Error::kernel)? {
            break;
        }
        if abi::le_u32(&descriptor, 0) == Some(tool_id) {
            let end = 16 + descriptor[14] as usize;
            let name_bytes = descriptor.get(16..end).ok_or_else(|| Error::kernel(-5))?;
            let name = core::str::from_utf8(name_bytes).map_err(|_| Error::kernel(-5))?;
            body.write_str(r#","tool_name":"#).map_err(|_| BUSY)?;
            quote(name, body).map_err(|_| BUSY)?;
            break;
        }
    }
    body.write_char('}').map_err(|_| BUSY)
}

#[inline(never)]
fn worker_receipt(domain_id: u64, generation: u64, snapshot: bool, body: &mut Body) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(
        if snapshot { abi::READ_WORKER_SNAPSHOT } else { abi::READ_WORKER_RECEIPT },
        &[Number(domain_id), Number(generation)],
        &mut output,
    )?;
    write!(
        body,
        r#"{{"domain_id":{domain_id},"generation":{generation},"receipt":"#
    )
    .map_err(|_| BUSY)?;
    if reply.data.is_empty() {
        return body.write_str("null}").map_err(|_| BUSY);
    }
    write!(
        body,
        r#"{{"pid":{},"instance":{},"file_id":{},"handle":{},"bytes_read":{},"worker_context_sequence":{}"#,
        number(reply.data, 0)?, number(reply.data, 8)?, number(reply.data, 16)?,
        number(reply.data, 24)?, number(reply.data, 32)?, number(reply.data, 40)?
    ).map_err(|_| BUSY)?;
    if snapshot {
        write!(body, r#","version":{},"file_size":{},"content_b64":""#,
            number(reply.data, 48)?, number(reply.data, 56)?
        ).map_err(|_| BUSY)?;
        write_base64(reply.data.get(64..).ok_or_else(|| Error::kernel(-5))?, body).map_err(|_| BUSY)?;
        body.write_char('"').map_err(|_| BUSY)?;
    }
    body.write_str("}}").map_err(|_| BUSY)
}

#[inline(never)]
fn monitor_trace(
    domain_id: u64,
    generation: u64,
    event: u32,
    body: &mut Body,
) -> Result<(), Error> {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let reply = runtime_reply(
        abi::READ_MONITOR_TRACE_CONTEXT,
        &[
            Number(domain_id),
            Number(generation),
            Number(u64::from(event)),
        ],
        &mut output,
    )?;
    write!(
        body,
        r#"{{"domain_id":{domain_id},"generation":{generation},"trace":"#
    )
    .map_err(|_| BUSY)?;
    if reply.data.is_empty() {
        return body.write_str("null}").map_err(|_| BUSY);
    }
    let event = match number(reply.data, 16)? {
        kind if kind == u64::from(abi::FILE_CHANGED) => "file_changed",
        kind if kind == u64::from(abi::HEARTBEAT) => "heartbeat",
        _ => return Err(Error::kernel(-5)),
    };
    write!(body, r#"{{"event":"{event}""#).map_err(|_| BUSY)?;
    for (key, offset) in [
        ("pid", 0),
        ("instance", 8),
        ("event_source", 24),
        ("waiting_since_ms", 32),
        ("event_timestamp_ms", 40),
        ("dispatches_at_wait", 48),
        ("dispatches_at_wake", 56),
        ("wakeups", 64),
        ("dispatches_at_query", 72),
        ("file_id", 80),
        ("match_count", 88),
        ("monitor_context_sequence", 96),
    ] {
        write!(body, r#","{key}":{}"#, number(reply.data, offset)?).map_err(|_| BUSY)?;
    }
    let wait_ms = number(reply.data, 40)?.saturating_sub(number(reply.data, 32)?);
    let pid = number(reply.data, 0)?;
    let instance = number(reply.data, 8)?;
    let primary_pid = number(reply.data, 104)?;
    let role = match number(reply.data, 112)? {
        0 => "primary",
        1 => "worker",
        _ => return Err(Error::kernel(-5)),
    };
    let context_domain_id = number(reply.data, 120)?;
    let context_generation = number(reply.data, 128)?;
    let context_sequence = number(reply.data, 96)?;
    let version = number(reply.data, 136)?;
    let timestamp_ms = number(reply.data, 144)?;
    let tool_id = number(reply.data, 152)?;
    let errno = number(reply.data, 160)? as i64;
    write!(body, r#","wait_ms":{wait_ms},"primary_pid":{primary_pid},"domain_role":"{role}","context":{{"space":"agent_context_path","pid":{pid},"instance":{instance},"domain_id":{context_domain_id},"generation":{context_generation},"sequence":{context_sequence}"#)
        .map_err(|_| BUSY)?;
    write!(body, r#","version":{version},"timestamp_ms":{timestamp_ms},"tool_id":{tool_id},"errno":{errno}"#)
        .map_err(|_| BUSY)?;
    body.write_str("}}}").map_err(|_| BUSY)
}

#[inline(never)]
pub fn lab(boot_id: &str, body: &mut Body, weight: u64, heartbeat: Option<u64>) -> Result<(),Error> {
    use user_lib::{agent_loop, collab};
    let mut domain = AgentDomainInfo::default();
    checked(sys_agent_domain_info(0, &mut domain))?;
    let values = collab::lab_sample_extended(domain.domain_id, domain.generation, weight).map_err(Error::kernel)?;
    let [frames, shared, queries, plans, snapshots, grants, wakeups, wait_ms] = values[..8] else {
        return Err(INVALID_PARAMS);
    };
    if let Some(ms) = heartbeat {
        if ms == 0 { agent_loop::heartbeat_stop() } else { agent_loop::heartbeat_set(ms as usize) }
            .map_err(Error::kernel)?;
    }
    let [ticks, dispatches, current, handoffs, hz, fair] = collab::cpu(0,0,0).map_err(Error::kernel)?;
    let mut info = AgentInfo::default();
    checked(sys_agent_info(0,&mut info))?;
    write!(body,r#"{{"boot_id":"{boot_id}","uptime_ms":{},"pid":{},"domain_id":{},"generation":{},"members":{},"#,
        get_time(),getpid(),domain.domain_id,domain.generation,domain.member_count).map_err(|_|BUSY)?;
    write!(body,r#""ticks":{ticks},"dispatches":{dispatches},"weight":{current},"handoffs":{handoffs},"hz":{hz},"fair":{fair},"#).map_err(|_|BUSY)?;
    write!(body,r#""frames":{frames},"shared":{shared},"queries":{queries},"plans":{plans},"snapshots":{snapshots},"grants":{grants},"wakeups":{wakeups},"wait_ms":{wait_ms},"#).map_err(|_|BUSY)?;
    body.write_str(r#""telemetry_v1":["#).map_err(|_|BUSY)?;
    for (i, value) in values[8..].iter().enumerate() {
        if i != 0 { body.write_char(',').map_err(|_|BUSY)?; }
        write!(body, "{value}").map_err(|_|BUSY)?;
    }
    body.write_str("],").map_err(|_|BUSY)?;
    write!(body,r#""heartbeat_ms":{},"pages":{},"nodes":{},"version":{}}}"#,
        info.heartbeat_interval_ms,info.context_pages,info.context_count,info.context_version).map_err(|_|BUSY)
}
