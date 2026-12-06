//! Translate explicit RPC methods into the existing userspace ABI.
use super::json::{Json, Text, quote};
use core::fmt::Write;
use user_lib::capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, OpenFlags, close, get_time, getpid, open, read,
    sys_agent_create, sys_agent_domain_info, sys_agent_domain_info_by_id,
    sys_agent_domain_release, sys_agent_info, sys_fs_list,
};

pub type Body = Text<2048>;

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
    "\"fs.list\",\"fs.read\"]",
);
const ABI: &str = r#"{"agent":1,"domain":1,"capability":1}"#;

#[derive(Clone, Copy)]
pub enum Method {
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
    FileList { offset: usize },
    FileRead { path: Text<128>, offset: usize, limit: usize },
}

impl Method {
    pub fn parse(name: &str, json: Json<'_>, params: usize) -> Result<Self, Error> {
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
            "fs.list" => {
                args.only(&["offset"])?;
                let offset = args.optional("offset", 0)?;
                if offset > 4096 {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::FileList { offset: offset as usize })
            }
            "fs.read" => {
                args.only(&["path", "offset", "limit"])?;
                let path: Text<128> = json.text(args.field("path")?, 127).ok_or(INVALID_PARAMS)?;
                if path.as_str() == "." || path.as_str() == ".."
                    || !path.as_str().bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_')) {
                    return Err(INVALID_PARAMS);
                }
                let offset = args.optional("offset", 0)?;
                let limit = args.optional("limit", 256)? as usize;
                if offset > 1_048_576 || limit == 0 || limit > 256 {
                    return Err(INVALID_PARAMS);
                }
                Ok(Self::FileRead { path, offset: offset as usize, limit })
            }
            _ => Err(NOT_FOUND),
        }
    }

    pub fn modifies(&self) -> bool {
        matches!(
            self,
            Self::AgentCreate { .. }
                | Self::DomainRelease(_)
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
            Self::FileList { offset } => return invoke_file_list(offset, body),
            Self::FileRead { path, offset, limit } => return invoke_file_read(path, offset, limit, body),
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
        };
        written.map_err(|_| BUSY)
    }
}

fn invoke_file_list(offset: usize, body: &mut Body) -> Result<(), Error> {
    let mut listing = [0u8; 1024];
    let count = checked(sys_fs_list(offset, &mut listing))?;
    let entries = listing[..count.min(listing.len())]
        .split(|byte| *byte == b'\n')
        .filter(|name| !name.is_empty());
    let has_more = entries.clone().count() > 6;
    let visible = entries.clone().take(6);
    body.write_str(r#"{"path":".","offset":"#)
        .and_then(|_| write!(body, "{offset},\"next_offset\":{},\"has_more\":{has_more},\"entries\":[", offset + visible.clone().count()))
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

fn invoke_file_read(path: Text<128>, offset: usize, limit: usize, body: &mut Body) -> Result<(), Error> {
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
    write!(body, r#","offset":{offset},"next_offset":{next_offset},"eof":{},"content":"#, count < limit)
        .map_err(|_| BUSY)?;
    quote(content, body,).map_err(|_| BUSY)?;
    body.write_str("}").map_err(|_| BUSY)
}

struct Args<'a> {
    json: Json<'a>,
    object: usize,
}

impl Args<'_> {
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
