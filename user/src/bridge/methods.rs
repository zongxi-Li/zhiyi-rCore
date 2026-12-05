//! Translate explicit RPC methods into the existing userspace ABI.
use super::json::{Json, Text, quote};
use alloc::vec;
use core::fmt::Write;
use user_lib::capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, get_time, getpid, sys_agent_create,
    sys_agent_domain_info, sys_agent_domain_info_by_id, sys_agent_domain_release, sys_agent_info,
};
use user_lib::{agent_runtime_abi as abi, tool};

pub type Body = Text<1024>;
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

const FEATURES: &str = concat!(
    "[\"system.hello\",\"system.ping\",\"system.capabilities\",",
    "\"agent.create\",\"agent.info\",\"domain.info\",\"domain.release\",\"capability.call\",",
    "\"agent.bind\",\"tool.list\",\"tool.call\",\"context.query\",\"file.query\",\"file.read\",",
    "\"file.write\",\"agent.message\",\"agent.loop.info\"]",
);
const ABI: &str = r#"{"agent":1,"domain":1,"capability":1,"runtime":1}"#;

#[derive(Clone, Copy)]
pub enum Method<'a> {
    Hello,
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
        matches!(self, Self::Runtime { .. } | Self::LoopInfo(_))
    }

    pub fn modifies(&self) -> bool {
        matches!(
            self,
            Self::AgentCreate { .. }
                | Self::DomainRelease(_)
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
    pub fn invoke(self, boot_id: &str, body: &mut Body) -> Result<(), Error> {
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
            Self::Ping => write!(body, r#"{{"pong":true,"uptime_ms":{}}}"#, get_time()),
            Self::Capabilities => write!(body, r#"{{"abi":{ABI},"features":{FEATURES}}}"#),
            Self::AgentCreate {
                path,
                agent_type,
                pages,
            } => {
                let pid = checked(sys_agent_create(path.as_str(), agent_type, pages))?;
                write!(body, r#"{{"pid":{pid}}}"#)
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
            Self::LoopInfo(target) => {
                check_identity(target)?;
                return Self::AgentInfo(0).invoke(boot_id, body);
            }
        };
        written.map_err(|_| BUSY)
    }
}

struct Args<'a> {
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
    body.write_str("\"}")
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
