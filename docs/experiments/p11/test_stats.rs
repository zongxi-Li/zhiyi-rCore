//! Host unit test of the real atomic counter implementation, with fixed gauges.
#![allow(dead_code)]
macro_rules! gauge {
    ($name:ident, $value:expr) => {
        pub fn $name() -> usize { $value }
    }
}
mod agent_loop { gauge!(active_agents, 2); gauge!(beat_count, 3); }
mod agent_wait { gauge!(edge_count, 4); }
mod agent_watch { gauge!(entry_count, 5); }
mod agent_fs { pub mod live { gauge!(plan_count, 6); gauge!(subscription_count, 7); } }
mod agent_snapshot { gauge!(object_count, 8); }
mod agent_domain { gauge!(domain_count, 9); }
mod capability { gauge!(entry_count, 10); }
mod mm { gauge!(frames_available, 11); }
#[path="../../../os/src/p11_stats.rs"]
mod stats;

#[test]
fn snapshot_abi() {
    use stats::*;
    let mut a=[0; WORDS];
    let mut b=[0; WORDS];
    snapshot(&mut a);
    inc(FULL_QUERIES);
    add(FULL_QUERIES, 7);
    add(G_LIVE_AGENTS, 99);
    add(WORDS, 1);
    set_last(LAST_WAIT_CREATED_MS, 17);
    note_event_time(33);
    note_event_time(1);
    snapshot(&mut b);
    assert_eq!(b[FULL_QUERIES]-a[FULL_QUERIES],8);
    assert_eq!(b[LAST_WAIT_CREATED_MS],17);
    assert_eq!(&b[48..59], &[2,4,5,6,7,8,3,9,10,11,33]);
    assert_eq!(b[G_MAGIC],0x5031_3153_5441_5431);
}
