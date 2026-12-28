//! Bounded kernel counters exposed to P11 workshop kernels through STATS.
//! Counters are cumulative; callers take two snapshots and subtract.  The
//! second half of the snapshot contains instantaneous watermarks.
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub const WORDS: usize = 64;

// Cumulative event counters (incremented by the kernel).
pub const INHERIT_PROP: usize = 0;
pub const INHERIT_REVOKE: usize = 1;
pub const WAIT_CREATED: usize = 2;
pub const WAIT_TIMEOUT: usize = 3;
pub const WAIT_INTERRUPT: usize = 4;
pub const WAIT_PEER_EXIT: usize = 5;
pub const WAIT_REPLY_EVENT: usize = 6;
pub const WAIT_CYCLE_REJECT: usize = 7;
pub const WAIT_DEPTH_REJECT: usize = 8;
pub const WAIT_FINISHED_OK: usize = 9;
pub const HANDOFF_VALID: usize = 10;
pub const HANDOFF_STALE: usize = 11;
pub const HEAD_CHANGE: usize = 12;
pub const QUEUE_REQUEUE: usize = 13;
pub const COW_SPLITS: usize = 14;
pub const COW_BYTES: usize = 15;
pub const FORK_CALLS: usize = 16;
pub const FORK_COPY_BYTES: usize = 17;
pub const CATALOG_REVISIONS: usize = 18;
pub const PREDICATE_EVALS: usize = 19;
pub const QUERY_CANDIDATES: usize = 20;
pub const QUERY_MATCHES: usize = 21;
pub const QUERY_DELTAS: usize = 22;
pub const QUERY_OVERFLOW: usize = 23;
pub const QUERY_NOTIFIES: usize = 24;
pub const QUERY_OPENS: usize = 25;
pub const FULL_QUERIES: usize = 26;
pub const FULL_QUERY_ROWS: usize = 27;
pub const DELTA_READS: usize = 28;
pub const RESYNC_READS: usize = 29;
pub const FILE_CHANGED_EVENTS: usize = 30;
pub const WATCH_CANDIDATES: usize = 31;
pub const WATCH_WAKEUPS: usize = 32;
pub const WATCH_MISMATCH: usize = 33;
pub const EVENT_DROPPED: usize = 34;
pub const EVENT_DELIVERED: usize = 35;
pub const HEARTBEAT_FIRES: usize = 36;
pub const HEARTBEAT_CANCELS: usize = 37;
pub const WAIT_TICK_SCANS: usize = 38;
pub const CATALOG_WRITES: usize = 39;
pub const QUERY_CLOSES: usize = 40;
pub const QUERY_WAITS: usize = 41;
pub const QUERY_SNAPSHOTS: usize = 42;
pub const FORK_SHARED_PAGES: usize = 43;
pub const PREDICATE_ROWS: usize = 44;
pub const WAIT_PEER_ENQUEUE: usize = 45;
pub const LAST_WAIT_CREATED_MS: usize = 46;
#[cfg(feature = "acg-wait-all")]
pub const ACG_JOIN_BLOCKED: usize = 47;

// Instantaneous watermarks (filled by snapshot()).
pub const G_LIVE_AGENTS: usize = 48;
pub const G_WAIT_EDGES: usize = 49;
pub const G_WATCH_ENTRIES: usize = 50;
pub const G_LIVE_PLANS: usize = 51;
pub const G_LIVE_SUBS: usize = 52;
pub const G_SNAPSHOT_OBJECTS: usize = 53;
pub const G_HEARTBEATS: usize = 54;
pub const G_DOMAINS: usize = 55;
pub const G_CAPABILITIES: usize = 56;
pub const G_FRAMES_AVAILABLE: usize = 57;
pub const G_LAST_EVENT_MS: usize = 58;
pub const G_MAGIC: usize = 63;
pub const MAGIC: u64 = 0x5031_3153_5441_5431; // "P11STAT1"

static COUNTERS: [AtomicU64; WORDS] = [const { AtomicU64::new(0) }; WORDS];
static LAST_EVENT_MS: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn add(index: usize, value: u64) {
    if index < G_LIVE_AGENTS
        || (crate::collab::ACG_PLANS..=crate::collab::ACG_REFILLS).contains(&index)
    {
        COUNTERS[index].fetch_add(value, Relaxed);
    }
}

#[inline]
pub fn inc(index: usize) {
    add(index, 1);
}

#[inline]
pub fn set_last(index: usize, value: u64) {
    COUNTERS[index].store(value, Relaxed);
}

#[inline]
pub fn last(index: usize) -> u64 {
    COUNTERS[index].load(Relaxed)
}

pub fn note_event_time(ms: u64) {
    LAST_EVENT_MS.fetch_max(ms, Relaxed);
}

pub fn snapshot(out: &mut [u64; WORDS]) {
    for i in 0..G_LIVE_AGENTS {
        out[i] = COUNTERS[i].load(Relaxed);
    }
    for slot in out[G_LIVE_AGENTS..].iter_mut() {
        *slot = 0;
    }
    out[G_LIVE_AGENTS] = crate::agent_loop::active_agents() as u64;
    out[G_WAIT_EDGES] = crate::agent_wait::edge_count() as u64;
    out[G_WATCH_ENTRIES] = crate::agent_watch::entry_count() as u64;
    out[G_LIVE_PLANS] = crate::agent_fs::live::plan_count() as u64;
    out[G_LIVE_SUBS] = crate::agent_fs::live::subscription_count() as u64;
    out[G_SNAPSHOT_OBJECTS] = crate::agent_snapshot::object_count() as u64;
    out[G_HEARTBEATS] = crate::agent_loop::beat_count() as u64;
    out[G_DOMAINS] = crate::agent_domain::domain_count() as u64;
    out[G_CAPABILITIES] = crate::capability::entry_count() as u64;
    out[G_FRAMES_AVAILABLE] = crate::mm::frames_available() as u64;
    out[G_LAST_EVENT_MS] = LAST_EVENT_MS.load(Relaxed);
    #[cfg(feature = "acg-plan")]
    for i in crate::collab::ACG_PLANS..=crate::collab::ACG_REFILLS {
        out[i] = COUNTERS[i].load(Relaxed);
    }
    out[G_MAGIC] = MAGIC;
}
