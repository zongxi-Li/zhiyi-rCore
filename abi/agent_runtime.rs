//! Shared RV64 Agent runtime ABI. Wire integers are little endian.

pub const RUNTIME_ABI_VERSION: u32 = 1;
pub const SYSCALL_WORKING_CONTEXT: usize = 4204;
pub const SYSCALL_GUEST_ROOT_LIST: usize = 4205;
pub const SYSCALL_TOOL_CALL: usize = 4300;
pub const SYSCALL_TOOL_LIST: usize = 4301;
pub const SYSCALL_HEARTBEAT_SET: usize = 4400;
pub const SYSCALL_HEARTBEAT_STOP: usize = 4401;
pub const SYSCALL_AGENT_WATCH: usize = 4402;
pub const SYSCALL_AGENT_WAIT: usize = 4403;
pub const SYSCALL_AGENT_UNWATCH: usize = 4404;
pub const SYSCALL_AGENT_LOOP: usize = 4405;
pub const SYSCALL_AGENT_PRIORITY: usize = 4406;
pub const HEARTBEAT: u32 = 1;
pub const MESSAGE_RECEIVED: u32 = 2;
pub const FILE_CHANGED: u32 = 3;
pub const EVENT_MASK: u32 = 7;
pub const fn event_mask(kind: u32) -> u32 {
    if kind >= 1 && kind <= 3 {
        1 << (kind - 1)
    } else {
        0
    }
}
pub const LOOP_CONTINUE: usize = 0;
pub const LOOP_WAIT: usize = 1;
pub const LOOP_COMPLETE: usize = 2;
pub const LOOP_FAIL: usize = 3;
pub const SEND_MESSAGE: u32 = 21;
pub const RECEIVE_MESSAGE: u32 = 22;
pub const RECEIVE_FROM: u32 = 28;
pub const IPC_GRANT: u32 = 23;
pub const MESSAGE_HEADER: usize = 64;
pub const MESSAGE_PAYLOAD_MAX: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AgentEvent {
    pub abi_version: u32,
    pub kind: u32,
    pub timestamp_ms: u64,
    pub source: u64,
    pub value: u64,
    pub dropped: u64,
}
const _: () = assert!(core::mem::size_of::<AgentEvent>() == 40);

pub const TOOL_REQUEST_HEADER: usize = 32;
pub const TOOL_RESPONSE_HEADER: usize = 40;
pub const TOOL_MAX_INPUT: usize = 4096;
pub const TOOL_MAX_OUTPUT: usize = 4096;
pub const TOOL_MAX_ARGS: usize = 8;
pub const TOOL_DESCRIPTOR_SIZE: usize = 256;
pub const ARG_U64: u8 = 1;
pub const ARG_TEXT: u8 = 2;
pub const ARG_BYTES: u8 = 3;
pub const RESULT_RECORD: u32 = 1;
pub const RESULT_BYTES: u32 = 2;
pub const RESULT_PAGE: u32 = 3;
// ContextNode.reserved is zero for an explicit user summary.
pub const TOOL_CONTEXT_MARKER: [u8; 8] = *b"TOOLv1\0\0";

pub const QUERY_PROCESS: u32 = 1;
pub const GET_SYSTEM_STATUS: u32 = 2;
pub const READ_CONTEXT: u32 = 3;
pub const QUERY_AGENT: u32 = 4;
pub const QUERY_DOMAIN: u32 = 5;
pub const GET_RESOURCE_USAGE: u32 = 6;
pub const READ_WORKER_RECEIPT: u32 = 7;
pub const READ_MONITOR_TRACE: u32 = 8;
pub const READ_MONITOR_TRACE_CONTEXT: u32 = 9;
pub const MONITOR_TRACE_RECORD_SIZE: usize = 13 * 8;
/// The original record followed by process, Domain and Context evidence.
pub const MONITOR_TRACE_CONTEXT_RECORD_SIZE: usize = 21 * 8;
pub const FS_READ: u32 = 10;
pub const FS_WRITE: u32 = 11;
pub const FS_LIST: u32 = 12;
pub const QUERY_FILE: u32 = 13;
pub const FS_CREATE: u32 = 14;
pub const FS_ATTR_GET: u32 = 15;
pub const FS_ATTR_SET: u32 = 16;
pub const FS_ATTR_DELETE: u32 = 17;
pub const FS_REMOVE: u32 = 18;
pub const FS_GRANT: u32 = 19;
pub const FS_TRUNCATE: u32 = 20;
pub const FS_RECOVERY_KEY: u32 = 24;
pub const FS_RECOVER: u32 = 25;
pub const FS_READ_SNAPSHOT: u32 = 26;
pub const READ_WORKER_SNAPSHOT: u32 = 27;
pub const WORKER_SNAPSHOT_BYTES: usize = 128;
pub const FS_TYPE: u8 = 1;
pub const FS_OWNER: u8 = 2;
pub const FS_TAGS: u8 = 3;
pub const FS_PRIORITY: u8 = 4;
pub const FS_CREATED: u8 = 5;
pub const FS_MODIFIED: u8 = 6;
pub const FS_KEYWORD: u8 = 7;
pub const FS_NAME: u8 = 8;
pub const FILE_ROW_SIZE: usize = 256;
pub const FILE_READ: u64 = 1 << 8;
pub const FILE_WRITE: u64 = 1 << 9;
pub const FILE_QUERY: u64 = 1 << 10;
pub const FILE_ATTR: u64 = 1 << 11;

pub fn le_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

pub fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

pub fn le_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WorkingContextInfo {
    pub abi_version: u32,
    pub page_size: u32,
    pub base: u64,
    pub size: u64,
    pub quota_pages: u32,
    pub reserved: u32,
}

const _: () = assert!(core::mem::size_of::<WorkingContextInfo>() == 32);
