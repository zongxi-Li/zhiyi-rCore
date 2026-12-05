//! Shared RV64 Context Path ABI. The kernel and user library compile this file directly.

pub const CONTEXT_ABI_VERSION: u32 = 1;
pub const CONTEXT_SUMMARY_MAX: usize = 240;
pub const CONTEXT_NO_SLOT: u32 = u32::MAX;

pub const SYSCALL_CONTEXT_PUSH: usize = 4200;
pub const SYSCALL_CONTEXT_QUERY: usize = 4201;
pub const SYSCALL_CONTEXT_ROLLBACK: usize = 4202;
pub const SYSCALL_CONTEXT_CLEAR: usize = 4203;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextNode {
    pub sequence: u64,
    /// Monotonic milliseconds since the kernel's time source started.
    pub timestamp: u64,
    pub request_len: u16,
    pub result_len: u16,
    pub flags: u32,
    pub request: [u8; CONTEXT_SUMMARY_MAX],
    pub result: [u8; CONTEXT_SUMMARY_MAX],
    pub reserved: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ContextPushArgs {
    pub request_ptr: u64,
    pub result_ptr: u64,
    pub request_len: u32,
    pub result_len: u32,
    pub flags: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextPathInfo {
    pub abi_version: u32,
    pub node_size: u32,
    pub base: u64,
    pub size: u64,
    pub version: u64,
    pub next_sequence: u64,
    pub head: u32,
    pub count: u32,
    pub capacity: u32,
    /// Physical slot for a sequence lookup, or CONTEXT_NO_SLOT for a path query.
    pub slot: u32,
}

const _: () = {
    use core::mem::{align_of, offset_of, size_of};

    assert!(size_of::<ContextNode>() == 512 && align_of::<ContextNode>() == 8);
    assert!(offset_of!(ContextNode, sequence) == 0);
    assert!(offset_of!(ContextNode, timestamp) == 8);
    assert!(offset_of!(ContextNode, request_len) == 16);
    assert!(offset_of!(ContextNode, result_len) == 18);
    assert!(offset_of!(ContextNode, flags) == 20);
    assert!(offset_of!(ContextNode, request) == 24);
    assert!(offset_of!(ContextNode, result) == 264);
    assert!(offset_of!(ContextNode, reserved) == 504);

    assert!(size_of::<ContextPushArgs>() == 32 && align_of::<ContextPushArgs>() == 8);
    assert!(offset_of!(ContextPushArgs, request_ptr) == 0);
    assert!(offset_of!(ContextPushArgs, result_ptr) == 8);
    assert!(offset_of!(ContextPushArgs, request_len) == 16);
    assert!(offset_of!(ContextPushArgs, result_len) == 20);
    assert!(offset_of!(ContextPushArgs, flags) == 24);
    assert!(offset_of!(ContextPushArgs, reserved) == 28);

    assert!(size_of::<ContextPathInfo>() == 56 && align_of::<ContextPathInfo>() == 8);
    assert!(offset_of!(ContextPathInfo, abi_version) == 0);
    assert!(offset_of!(ContextPathInfo, node_size) == 4);
    assert!(offset_of!(ContextPathInfo, base) == 8);
    assert!(offset_of!(ContextPathInfo, size) == 16);
    assert!(offset_of!(ContextPathInfo, version) == 24);
    assert!(offset_of!(ContextPathInfo, next_sequence) == 32);
    assert!(offset_of!(ContextPathInfo, head) == 40);
    assert!(offset_of!(ContextPathInfo, count) == 44);
    assert!(offset_of!(ContextPathInfo, capacity) == 48);
    assert!(offset_of!(ContextPathInfo, slot) == 52);
};
