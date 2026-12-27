//! Bounded owner-only continuous queries. The sorted anchor index is also
//! the handle table. Open/close are cold paths, writes probe old and new keys.
use super::{FS_TAGS, FS_TYPE, Filter, Key, Row, keys, owner, parse_filters, with_catalog};
use crate::{
    agent_wait,
    collab::*,
    mm::{try_copy_from_user, try_copy_to_user, validate_user_write},
    p11_stats as stats,
    sync::UPIntrFreeCell,
    task::ProcessControlBlock,
};
use alloc::{collections::VecDeque, sync::Arc, vec::Vec};

const LIMIT: usize = 64;
const QUEUE: usize = 32;
type Anchor = ([u8; 16], Option<Key>);
// Identical bytecode in one authorization scope shares a compiled plan.
// Cursors, overflow state and delivery queues always belong to one subscriber.
struct Rule {
    field: u8,
    value: Option<core::ops::Range<usize>>,
}
struct Plan {
    raw: Vec<u8>,
    evaluations: core::sync::atomic::AtomicUsize,
    rules: Vec<Rule>,
    last: UPIntrFreeCell<(u64, bool)>,
}
impl Plan {
    fn compile(raw: Vec<u8>) -> Result<Self, isize> {
        let (filters, n) = parse_filters(&raw)?;
        let mut rules = Vec::new();
        rules.try_reserve_exact(n).map_err(|_| -12isize)?;
        for f in &filters[..n] {
            let value = f.value.map(|v| {
                let start = v.as_ptr() as usize - raw.as_ptr() as usize;
                start..start + v.len()
            });
            rules.push(Rule {
                field: f.field,
                value,
            });
        }
        Ok(Self {
            raw,
            rules,
            evaluations: core::sync::atomic::AtomicUsize::new(0),
            last: unsafe { UPIntrFreeCell::new((0, false)) },
        })
    }
    fn filters(&self) -> impl Iterator<Item = Filter<'_>> {
        self.rules.iter().map(|r| Filter {
            field: r.field,
            value: r.value.clone().map(|range| &self.raw[range]),
        })
    }
    fn matches(&self, row: &Row, scope: &[u8; 16]) -> bool {
        row.active() && row.owner() == scope && self.filters().all(|f| f.matches(row))
    }
    fn changed(&self, row: &Row, scope: &[u8; 16], revision: u64) -> bool {
        let mut last = self.last.exclusive_access();
        if last.0 != revision {
            if cfg!(feature = "collab-metrics") {
                self.evaluations
                    .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
            stats::inc(stats::PREDICATE_EVALS);
            *last = (revision, self.matches(row, scope));
        }
        last.1
    }
}
struct Subscription {
    anchor: Anchor,
    domain: u64,
    instance: u64,
    handle: u64,
    plan: Arc<Plan>,
    bitmap: [u8; 128],
    revision: u64,
    changes: VecDeque<[u64; 4]>,
    dirty: bool,
}
static TABLE: UPIntrFreeCell<Vec<Subscription>> = unsafe { UPIntrFreeCell::new(Vec::new()) };
static NEXT: UPIntrFreeCell<u64> = unsafe { UPIntrFreeCell::new(1) };

impl Subscription {
    fn set(&mut self, id: u64, matched: bool) -> bool {
        let offset = (id - 1) as usize;
        let byte = &mut self.bitmap[offset / 8];
        let bit = 1 << (offset % 8);
        let old = *byte & bit != 0;
        if matched {
            *byte |= bit
        } else {
            *byte &= !bit
        }
        old
    }
    fn snapshot(&self, boot: u64, token: usize, out: u64, len: u64) -> Result<(), isize> {
        if len < SNAPSHOT_BYTES as u64 {
            return Err(-105);
        }
        let mut bytes = [0; SNAPSHOT_BYTES];
        bytes[..8].copy_from_slice(&boot.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.revision.to_le_bytes());
        bytes[16..].copy_from_slice(&self.bitmap);
        try_copy_to_user(token, out as *mut u8, &bytes)
    }
    fn apply(&mut self, row: &Row, revision: u64) {
        if self.revision >= revision {
            return;
        }
        self.revision = revision;
        let matched = self.plan.changed(row, &self.anchor.0, revision);
        if matched {
            stats::inc(stats::QUERY_MATCHES);
        }
        let old = self.set(row.id(), matched);
        if self.dirty || (!old && !matched) {
            return;
        }
        let kind = if !old {
            ADD
        } else if !matched {
            REMOVE
        } else {
            UPDATE
        };
        let notify = self.changes.is_empty();
        if self.changes.len() == QUEUE {
            self.changes.clear();
            self.dirty = true;
            stats::inc(stats::QUERY_OVERFLOW);
        } else {
            self.changes.push_back([revision, row.id(), revision, kind]);
            stats::inc(stats::QUERY_DELTAS);
        }
        // Only enqueue the blocked task. No context switch or catalog access.
        if notify || self.dirty {
            stats::inc(stats::QUERY_NOTIFIES);
            agent_wait::notify(self.instance, self.handle);
        }
    }
}
pub(super) fn change(old: Option<&Row>, new: &Row, revision: u64) {
    let mut table = TABLE.exclusive_access();
    if table.is_empty() {
        return;
    }
    for row in old
        .into_iter()
        .chain(core::iter::once(new))
        .filter(|r| r.active())
    {
        let scope: [u8; 16] = row.owner().try_into().unwrap();
        let mut visit = |anchor: Anchor| {
            let first = table.partition_point(|s| s.anchor < anchor);
            for sub in table[first..].iter_mut().take_while(|s| s.anchor == anchor) {
                stats::inc(stats::QUERY_CANDIDATES);
                sub.apply(new, revision);
            }
        };
        visit((scope, None));
        keys(row, |key| visit((scope, Some(key))));
    }
}

#[cfg(feature = "oscode")]
pub(crate) fn count(domain: u64) -> u64 {
    TABLE.exclusive_access().iter().filter(|s| s.domain == domain).count() as u64
}

pub(crate) fn plan_count() -> usize {
    let table = TABLE.exclusive_access();
    let mut n = 0;
    for (i, sub) in table.iter().enumerate() {
        if !table[..i].iter().any(|other| Arc::ptr_eq(&other.plan, &sub.plan)) {
            n += 1;
        }
    }
    n
}

pub(crate) fn subscription_count() -> usize {
    TABLE.exclusive_access().len()
}

pub(crate) fn metrics(domain: u64, evals: bool) -> isize {
    let table = TABLE.exclusive_access();
    let mut sum = 0;
    for (i, sub) in table.iter().enumerate() {
        if sub.domain == domain
            && !table[..i]
                .iter()
                .any(|other| Arc::ptr_eq(&other.plan, &sub.plan))
        {
            sum += if evals {
                sub.plan
                    .evaluations
                    .load(core::sync::atomic::Ordering::Relaxed)
            } else {
                1
            };
        }
    }
    sum as isize
}

pub(crate) fn cleanup(instance: Option<u64>, domain: Option<u64>) {
    TABLE
        .exclusive_access()
        .retain(|s| Some(s.instance) != instance && Some(s.domain) != domain);
}

pub(crate) fn call(p: &Arc<ProcessControlBlock>, id: usize, a: Args) -> Result<isize, isize> {
    let instance = p.capability_space.instance();
    let token = p.inner_exclusive_access().memory_set.token();
    if id == QUERY_OPEN {
        stats::inc(stats::QUERY_OPENS);
        let [input, size, out, len, r1, r2] = a;
        if size > 8 * 76 || r1 | r2 != 0 {
            return Err(-22);
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(size as usize).map_err(|_| -12isize)?;
        raw.resize(size as usize, 0);
        if size != 0 {
            try_copy_from_user(token, input as *const u8, &mut raw)?;
        }
        let mut changes = VecDeque::new();
        changes.try_reserve_exact(QUEUE).map_err(|_| -12isize)?;
        return with_catalog(|cat| {
            let scope = owner(p, cat.boot)?;
            let domain = u64::from_le_bytes(scope[8..].try_into().unwrap());
            let mut table = TABLE.exclusive_access();
            if table.len() >= LIMIT
                || table.iter().filter(|s| s.domain == domain).count() >= 16
                || table.iter().filter(|s| s.instance == instance).count() >= 4
            {
                return Err(-28);
            }
            table.try_reserve(1).map_err(|_| -12isize)?;
            let mut next = NEXT.exclusive_access();
            let handle = *next;
            if handle > isize::MAX as u64 {
                return Err(-75);
            }
            let (plan, key, bitmap) = if let Some(peer) = table
                .iter()
                .find(|s| s.anchor.0 == scope && s.plan.raw == raw)
            {
                (peer.plan.clone(), peer.anchor.1, peer.bitmap)
            } else {
                let plan = Arc::new(Plan::compile(raw)?);
                let key = plan
                    .filters()
                    .filter_map(|f| match f.field {
                        FS_TYPE | FS_TAGS => Key::new(f.field, f.value?),
                        _ => None,
                    })
                    .min_by_key(|key| cat.posting(*key).len());
                let mut bitmap = [0; 128];
                let mut visit = |row: &Row| {
                    if plan.matches(row, &scope) {
                        let bit = row.id() as usize - 1;
                        bitmap[bit / 8] |= 1 << (bit % 8);
                    }
                };
                if let Some(anchor) = key {
                    for &(_, id) in cat.posting(anchor) {
                        visit(&cat.rows[id - 1]);
                    }
                } else {
                    cat.rows.iter().for_each(visit);
                }
                (plan, key, bitmap)
            };
            let sub = Subscription {
                anchor: (scope, key),
                domain,
                instance,
                handle,
                plan,
                bitmap,
                revision: cat.revision,
                changes,
                dirty: false,
            };
            sub.snapshot(cat.boot, token, out, len)?;
            let pos = table.partition_point(|s| s.anchor < sub.anchor);
            table.insert(pos, sub);
            *next += 1;
            Ok(handle as isize)
        });
    }
    let [handle, mode, out, len, r1, r2] = a;
    if r1 | r2 != 0 {
        return Err(-22);
    }
    let mut table = TABLE.exclusive_access();
    let i = table
        .iter()
        .position(|s| s.handle == handle && s.instance == instance)
        .ok_or(-116isize)?;
    let sub = &mut table[i];
    match id {
        QUERY_CLOSE if mode | out | len == 0 => {
            stats::inc(stats::QUERY_CLOSES);
            table.remove(i);
            Ok(0)
        }
        QUERY_WAIT if out | len == 0 => {
            stats::inc(stats::QUERY_WAITS);
            Ok(if sub.dirty {
                RESYNC
            } else if sub.changes.is_empty() {
                0
            } else {
                READY
            })
        }
        QUERY_READ if mode == 1 => {
            if sub.dirty {
                stats::inc(stats::RESYNC_READS);
            }
            stats::inc(stats::QUERY_SNAPSHOTS);
            let boot = u64::from_le_bytes(sub.anchor.0[..8].try_into().unwrap());
            sub.snapshot(boot, token, out, len)?;
            sub.changes.clear();
            sub.dirty = false;
            Ok(1)
        }
        QUERY_READ if mode == 0 => {
            if sub.dirty {
                stats::inc(stats::RESYNC_READS);
                return Err(-75);
            }
            if len < DELTA_BYTES as u64 {
                return Err(-105);
            }
            let count = sub.changes.len().min(len as usize / DELTA_BYTES);
            if count == 0 {
                return Err(-11);
            }
            stats::inc(stats::DELTA_READS);
            validate_user_write(token, out as *mut u8, count * DELTA_BYTES)?;
            for (i, item) in sub.changes.iter().take(count).enumerate() {
                for (j, word) in item.iter().enumerate() {
                    try_copy_to_user(
                        token,
                        (out as usize + i * DELTA_BYTES + j * 8) as *mut u8,
                        &word.to_le_bytes(),
                    )?;
                }
            }
            sub.changes.drain(..count);
            Ok(count as isize)
        }
        _ => Err(-22),
    }
}
