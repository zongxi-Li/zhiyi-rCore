//! Shared RV64 Agent runtime ABI. Wire integers are little endian.

pub const RUNTIME_ABI_VERSION: u32 = 1;
pub const SYSCALL_WORKING_CONTEXT: usize = 4204;
pub const SYSCALL_TOOL_CALL: usize = 4300;
pub const SYSCALL_TOOL_LIST: usize = 4301;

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
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

pub fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub fn le_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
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
