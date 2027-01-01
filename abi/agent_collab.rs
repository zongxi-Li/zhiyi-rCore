//! RV64 collaboration ABI v1. Six u64 words, all unused fields must be zero.
pub const VERSION: usize = 1;
pub const WAIT_REPLY: usize = 4500;
pub const QUERY_OPEN: usize = 4501;
pub const QUERY_WAIT: usize = 4502;
pub const QUERY_READ: usize = 4503;
pub const QUERY_CLOSE: usize = 4504;
pub const STATS: usize = 4505;
/// Optional OSCODE extension: 14 gauges/counters, 8 CPU pairs, 6 IPC triples.
pub const LAB_WORDS: usize = 48;
pub const LAB_SAMPLE: usize = 4507;
/// Read-only LAB_SAMPLE with zero weight: [domain capacity, occupied slots].
pub const LAB_DOMAIN_WORDS: usize = 2;
/// [pointer to [pid, instance, tag] triples, count, timeout_ms, 0, 0, 0].
pub const ACG_WAIT_ALL: usize = 4508;
pub const ACG_MAX_REPLIES: usize = 4;
/// Same triples as WAIT_ALL. Words 3..5 are packed heights, loan slots, zero.
pub const ACG_WAIT_PLAN: usize = 4509;
pub const ACG_MAX_LOANS: usize = 2;
pub const ACG_MAX_HEIGHT: u8 = 16;
// Cumulative counters in the reserved tail of the v1 metrics snapshot.
pub const ACG_PLANS: usize = 59;
pub const ACG_GRANTS: usize = 60;
pub const ACG_RETURNS: usize = 61;
pub const ACG_REFILLS: usize = 62;
pub const DOMAIN_CPU: usize = 4506;
pub const SNAP_CREATE: usize = 4510;
pub const SNAP_GRANT: usize = 4511;
pub const SNAP_ATTACH: usize = 4512;
pub const SNAP_DETACH: usize = 4513;
pub const SNAP_RELEASE: usize = 4514;
pub const SNAP_BRANCH: usize = 4515;
pub const SNAPSHOT_BYTES: usize = 144;
pub const DELTA_BYTES: usize = 32;
pub const ADD: u64 = 1;
pub const UPDATE: u64 = 2;
pub const REMOVE: u64 = 3;
pub const READY: isize = 1;
pub const RESYNC: isize = 2;
// Extended test-only STATS selectors, available when built with collab-metrics.
pub const STATS_SNAPSHOT: u64 = 8;
pub const STATS_GROUP: u64 = 9;
pub const STATS_FEATURES: u64 = 10;
pub const STATS_WORDS: usize = 64;
pub const FEATURE_DEP_BOOST: u64 = 1 << 0;
pub const FEATURE_PATH_COW: u64 = 1 << 1;
pub const FEATURE_LIVE_QUERY: u64 = 1 << 2;
pub const FEATURE_DOMAIN_FAIR: u64 = 1 << 3;
pub const FEATURE_SLICE_HANDOFF: u64 = 1 << 4;
pub const FEATURE_WATCH_INDEX: u64 = 1 << 5;
pub const FEATURE_COLLAB_METRICS: u64 = 1 << 6;
pub type Args = [u64; 6];

/// P15 [triples, count, timeout_ms, heights | work << 32, policy | prior << 8, out].
/// Byte lanes are in ABI order. Prior is the 1-based previous last responder
/// for TAIL only. All lending policies have one slot. Unused bits are zero.
pub const ACG_WAIT_PROFILE: usize = 4516;
pub const PROFILE_OBSERVE: u64 = 0;
pub const PROFILE_HEIGHT: u64 = 1;
pub const PROFILE_WORK: u64 = 2;
pub const PROFILE_TAIL: u64 = 3;
/// One RV64 clock for all instants. Zero resume means no blocking took place.
/// Masks refer to input positions, and message IDs break same-tick ties.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct JoinProfile {
    pub checked: u64,
    pub resumed: u64,
    pub missing: u64,
    pub initial: u64,
    pub queued: [u64; ACG_MAX_REPLIES],
    pub messages: [u64; ACG_MAX_REPLIES],
}
const _: () = assert!(size_of::<JoinProfile>() == 12 * 8);

/// P16 [triples, count, timeout_ms, 0, fixed/ready, out]. One slot, input order.
pub const ACG_WAIT_RUN: usize = 4517;
pub const RUN_FIXED: u64 = 0;
pub const RUN_READY: u64 = 1;
/// Scheduler residency from checked to reply notification, in RV64 ticks.
/// Early and unused lanes are zero. Blocked-loan ticks overlap blocked time.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Residency {
    pub ready: u64,
    pub running: u64,
    pub timer: u64,
    pub message: u64,
    pub other: u64,
    pub blocked_loan: u64,
    pub grants: u64,
    pub ended: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RunProfile {
    pub join: JoinProfile,
    pub lanes: [Residency; ACG_MAX_REPLIES],
    pub transfers: u64,
    pub parks: u64,
    pub preemptions: u64,
}
const _: () = assert!(size_of::<RunProfile>() == 47 * 8);
