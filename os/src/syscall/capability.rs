use super::agent::copy_agent_domain_info;
use crate::capability::{self, CapabilityHandle, CapabilityRights};
use crate::mm::{try_copy_from_user, try_copy_to_user};
use crate::sync::UPIntrFreeCell;
use crate::task::{current_process, current_user_token};

pub fn sys_capability(version: usize, operation: usize, request: usize) -> isize {
    call(version, operation, request).unwrap_or_else(|error| error)
}

fn call(version: usize, operation: usize, request: usize) -> Result<isize, isize> {
    if version != 1 || operation > 8 {
        return Err(-22);
    }
    if request == 0 {
        return Err(-14);
    }
    let token = current_user_token();
    let mut bytes = [0u8; 64];
    try_copy_from_user(token, request as *const u8, &mut bytes)?;
    let words: [u64; 8] =
        core::array::from_fn(|i| u64::from_le_bytes(bytes[i * 8..(i + 1) * 8].try_into().unwrap()));
    let [
        handle,
        domain_id,
        generation,
        rights,
        ttl,
        target_pid,
        instance,
        output,
    ] = words;
    let handle = CapabilityHandle(handle);
    let parse_rights = || CapabilityRights::from_bits(rights).ok_or(-22isize);
    // The operation and its authorization run in one single-core section.
    static OPERATION: UPIntrFreeCell<()> = unsafe { UPIntrFreeCell::new(()) };
    let _guard = OPERATION.exclusive_access();
    let caller = current_process();
    match operation {
        0 => capability::create(&caller, domain_id, generation, parse_rights()?, ttl),
        1 => {
            if output == 0 {
                return Err(-14);
            }
            let info = capability::info(&caller, handle)?;
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    core::ptr::from_ref(&info).cast(),
                    core::mem::size_of_val(&info),
                )
            };
            try_copy_to_user(token, output as *mut u8, bytes)?;
            Ok(0)
        }
        2 => capability::delegate(
            &caller,
            handle,
            parse_rights()?,
            ttl,
            target_pid as usize,
            instance,
        ),
        3 => capability::restrict(&caller, handle, parse_rights()?, ttl),
        4 => capability::revoke(&caller, handle),
        5 => {
            if output == 0 {
                return Err(-14);
            }
            let snapshot = capability::query_domain(&caller, handle, domain_id, generation)?;
            Ok(copy_agent_domain_info(output as usize, snapshot, 0))
        }
        6 => capability::subject(&caller, domain_id, target_pid as usize),
        7 => capability::next(&caller, handle),
        8 => capability::rotate(&caller, handle, domain_id, generation),
        _ => unreachable!(),
    }
}
