//! Safe RV64 wrappers. The kernel copies each input/output synchronously.
use crate::{collab_abi::*, syscall::syscall};
fn call(id: usize, a: Args) -> Result<usize, isize> {
    let rc = syscall(id, [VERSION, a.as_ptr() as usize, size_of::<Args>()]);
    if rc < 0 { Err(rc) } else { Ok(rc as usize) }
}
pub fn wait_reply(
    pid: u64,
    instance: u64,
    tag: u64,
    timeout_ms: u64,
    out: &mut [u8],
) -> Result<usize, isize> {
    call(
        WAIT_REPLY,
        [
            pid,
            instance,
            tag,
            timeout_ms,
            out.as_mut_ptr() as u64,
            out.len() as u64,
        ],
    )
}
pub fn query_open(filters: &[u8], snapshot: &mut [u8]) -> Result<u64, isize> {
    call(
        QUERY_OPEN,
        [
            filters.as_ptr() as u64,
            filters.len() as u64,
            snapshot.as_mut_ptr() as u64,
            snapshot.len() as u64,
            0,
            0,
        ],
    )
    .map(|v| v as u64)
}
pub fn query_wait(handle: u64, timeout_ms: u64) -> Result<usize, isize> {
    call(QUERY_WAIT, [handle, timeout_ms, 0, 0, 0, 0])
}
pub fn query_read(handle: u64, snapshot: bool, out: &mut [u8]) -> Result<usize, isize> {
    call(
        QUERY_READ,
        [
            handle,
            snapshot as u64,
            out.as_mut_ptr() as u64,
            out.len() as u64,
            0,
            0,
        ],
    )
}
pub fn query_close(handle: u64) -> Result<(), isize> {
    call(QUERY_CLOSE, [handle, 0, 0, 0, 0, 0]).map(|_| ())
}
pub fn metric(kind: u64) -> Result<usize, isize> {
    call(STATS, [kind, 0, 0, 0, 0, 0])
}
pub fn feature_mask() -> Result<u64, isize> {
    metric(STATS_FEATURES).map(|v| v as u64)
}
pub fn stats_snapshot(out: &mut [u64]) -> Result<(), isize> {
    if out.len() < STATS_WORDS {
        return Err(-22);
    }
    call(
        STATS,
        [
            STATS_SNAPSHOT,
            out.as_mut_ptr() as u64,
            (STATS_WORDS * 8) as u64,
            0,
            0,
            0,
        ],
    )
    .map(|_| ())
}
/// [max_ready_wait_ms, total_ready_wait_ms, handoffs, dispatches]
pub fn group_stats(domain: u64, generation: u64, reset: bool) -> Result<[u64; 4], isize> {
    let mut out = [0u64; 4];
    call(
        STATS,
        [
            STATS_GROUP,
            domain,
            generation,
            out.as_mut_ptr() as u64,
            32,
            reset as u64,
        ],
    )?;
    Ok(out)
}
pub fn stats() -> Result<usize, isize> {
    call(STATS, [0; 6])
}

/// Completed CPU ticks, dispatches, weight, handoffs, clock frequency, fair flag.
pub fn cpu(domain: u64, generation: u64, weight: u64) -> Result<[u64; 6], isize> {
    let mut result = [0u64; 6];
    call(
        DOMAIN_CPU,
        [
            domain,
            generation,
            weight,
            result.as_mut_ptr() as u64,
            48,
            0,
        ],
    )?;
    Ok(result)
}

pub fn lab_sample(domain: u64, generation: u64, weight: u64) -> Result<[u64;8],isize> {
    let mut result = [0u64;8];
    call(LAB_SAMPLE, [domain,generation,weight,result.as_mut_ptr() as u64,64,0])?;
    Ok(result)
}

pub fn snapshot_create() -> Result<u64, isize> {
    call(SNAP_CREATE, [0; 6]).map(|v| v as u64)
}
pub fn snapshot_grant(id: u64, pid: u64, instance: u64, ttl_ms: u64) -> Result<u64, isize> {
    call(SNAP_GRANT, [id, pid, instance, ttl_ms, 0, 0]).map(|v| v as u64)
}
/// Returns base, byte length, head, count, version and next sequence.
/// The read-only mapping may disappear at any trap after expiry or revocation.
pub fn snapshot_attach(handle: u64) -> Result<[u64; 6], isize> {
    let mut fields = [0; 6];
    call(
        SNAP_ATTACH,
        [handle, fields.as_mut_ptr() as u64, 48, 0, 0, 0],
    )?;
    Ok(fields)
}
pub fn snapshot_detach() -> Result<(), isize> {
    call(SNAP_DETACH, [0; 6]).map(|_| ())
}
pub fn snapshot_release(id: u64) -> Result<(), isize> {
    call(SNAP_RELEASE, [id, 0, 0, 0, 0, 0]).map(|_| ())
}
pub fn snapshot_branch(id: u64) -> Result<usize, isize> {
    call(SNAP_BRANCH, [id, 0, 0, 0, 0, 0])
}

/// Only available in measurement kernels. Inject a local, one-shot COW failure.
pub fn fail_cow_at(n: u64) -> Result<usize, isize> {
    call(STATS, [7, n, 0, 0, 0, 0])
}
