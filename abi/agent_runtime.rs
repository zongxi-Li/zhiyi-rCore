//! Shared RV64 Agent runtime ABI. Wire integers are little endian.

pub const RUNTIME_ABI_VERSION: u32 = 1;
pub const SYSCALL_WORKING_CONTEXT: usize = 4204;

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
