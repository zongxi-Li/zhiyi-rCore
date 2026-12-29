//! Single-hart telemetry. Retain bounded history even when workers exit between samples.
use super::{TaskStatus, manager::PID2PCB};
use crate::{p11_stats as stats, sync::UPIntrFreeCell};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub static ISSUED: AtomicU64 = AtomicU64::new(0);
pub static REVOKED: AtomicU64 = AtomicU64::new(0);
pub static BEAT_WAKE: AtomicU64 = AtomicU64::new(0);
static MESSAGES: AtomicU64 = AtomicU64::new(0);
static EDGES: UPIntrFreeCell<[[u64; 3]; 6]> = unsafe { UPIntrFreeCell::new([[0; 3]; 6]) };
// Slot zero is reserved for ordinary tasks. Keep the seven most recently scheduled domains.
static CPU: UPIntrFreeCell<[[u64; 2]; 8]> = unsafe { UPIntrFreeCell::new([[0; 2]; 8]) };

pub fn charge(id: u64, ticks: u64) {
    let mut slots = CPU.exclusive_access();
    if id == 0 {
        slots[0][1] += ticks;
        return;
    }
    let rows = &mut slots[1..];
    let i = rows
        .iter()
        .position(|r| r[0] == id)
        .unwrap_or(rows.len() - 1);
    if rows[i][0] != id {
        rows[i] = [id, 0]
    }
    rows[i][1] += ticks;
    if i > 0 {
        rows[..=i].rotate_right(1)
    }
}

pub fn sent(from: u64, to: u64) {
    MESSAGES.fetch_add(1, Relaxed);
    let mut rows = EDGES.exclusive_access();
    let i = rows
        .iter()
        .position(|r| r[0] == from && r[1] == to)
        .unwrap_or(rows.len() - 1);
    if rows[i][..2] != [from, to] {
        rows[i] = [from, to, 0]
    }
    rows[i][2] += 1;
    rows[..=i].rotate_right(1);
}

pub fn sample() -> [u64; crate::collab::LAB_WORDS] {
    let mut v = [0; crate::collab::LAB_WORDS];
    let mut frames = alloc::vec::Vec::new();
    for p in PID2PCB.exclusive_access().values() {
        let inner = p.inner_exclusive_access();
        if inner.agent.is_none() || inner.is_zombie {
            continue;
        }
        v[0] += 1;
        for t in inner.tasks.iter().flatten() {
            let state = t.inner_exclusive_access();
            if state.exit_code.is_some() {
                continue;
            }
            v[match state.task_status {
                TaskStatus::Running => 1,
                TaskStatus::Ready => 2,
                TaskStatus::Blocked => 3,
            }] += 1;
        }
        inner.memory_set.collect_path_frames(&mut frames);
        v[4] += inner.memory_set.shared_path_pages() as u64;
    }
    v[5] = frames.len() as u64;
    frames.sort_unstable();
    frames.dedup();
    v[6] = v[5] - frames.len() as u64;
    v[7..14].copy_from_slice(&[
        MESSAGES.load(Relaxed),
        stats::last(stats::INHERIT_PROP),
        ISSUED.load(Relaxed),
        REVOKED.load(Relaxed),
        BEAT_WAKE.load(Relaxed),
        stats::last(stats::COW_SPLITS),
        stats::last(stats::EVENT_DELIVERED),
    ]);
    v[14..30].copy_from_slice(CPU.exclusive_access().as_flattened());
    v[30..].copy_from_slice(EDGES.exclusive_access().as_flattened());
    v
}
