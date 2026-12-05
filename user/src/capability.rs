//! The userspace layout of the Agent capability ABI v1.
pub const ABI_VERSION: usize = 1;
pub const QUERY_DOMAIN: u64 = 1;
pub const DELEGATE: u64 = 2;
pub const ROTATE_DOMAIN: u64 = 4;

#[repr(usize)]
#[derive(Clone, Copy)]
pub enum CapabilityOp {
    Create = 0,
    Info = 1,
    Delegate = 2,
    Restrict = 3,
    Revoke = 4,
    QueryDomain = 5,
    Subject = 6,
    Next = 7,
    Rotate = 8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CapabilityRequest {
    pub handle: u64,
    pub domain_id: u64,
    pub generation: u64,
    pub rights: u64,
    pub lease_ms: u64,
    pub target_pid: u64,
    pub target_instance: u64,
    pub output: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct CapabilityInfo {
    pub version: u64,
    pub capability_id: u64,
    pub domain_id: u64,
    pub generation: u64,
    pub rights: u64,
    pub resource_type: u64,
    pub resource_id: u64,
    pub lease_expiry_ms: u64,
    pub delegation_depth: u32,
    pub revoked: u32,
}

const _: () = {
    assert!(core::mem::size_of::<CapabilityRequest>() == 64);
    assert!(core::mem::align_of::<CapabilityRequest>() == 8);
    assert!(core::mem::size_of::<CapabilityInfo>() == 72);
    assert!(core::mem::align_of::<CapabilityInfo>() == 8);
};

/// Invoke a capability operation. The kernel validates the request and any
/// destination before copying data into userspace.
pub fn capability_call(operation: CapabilityOp, request: &CapabilityRequest) -> isize {
    crate::syscall::sys_capability(ABI_VERSION, operation as usize, request)
}
