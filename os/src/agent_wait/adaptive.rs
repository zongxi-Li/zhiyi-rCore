//! Single-hart, per-join scheduler accounting. A state change can happen with
//! WAITS already borrowed, so transitions only touch the TCB and a dirty bit.
use super::{Target, WAITS, adjust};
use crate::{collab::*, mm, p11_stats as stats, sync::UPIntrFreeCell, task, timer};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

static DIRTY: AtomicBool = AtomicBool::new(false);

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum State {
    #[default]
    Ready,
    Running,
    Timer,
    Message,
    Other,
}
impl State {
    fn blocked(self) -> bool {
        !matches!(self, Self::Ready | Self::Running)
    }
}

#[derive(Default)]
pub(crate) struct Runtime {
    state: State,
    meter: Option<Meter>,
}
struct Meter {
    i: usize,
    since: u64,
    lent: bool,
    data: Residency,
}
impl Runtime {
    fn account(&mut self, now: u64) {
        let Some(m) = &mut self.meter else { return };
        let dt = now - m.since;
        m.since = now;
        let bucket = match self.state {
            State::Ready => &mut m.data.ready,
            State::Running => &mut m.data.running,
            State::Timer => &mut m.data.timer,
            State::Message => &mut m.data.message,
            State::Other => &mut m.data.other,
        };
        *bucket += dt;
        if m.lent && self.state.blocked() {
            m.data.blocked_loan += dt;
        }
    }
    pub(crate) fn enter(&mut self, state: State) {
        if self.meter.is_some() {
            self.account(timer::get_time() as u64);
            if self.state.blocked() != state.blocked() {
                DIRTY.store(true, Relaxed);
            }
        }
        self.state = state;
    }
    fn loan(&mut self, lent: bool) {
        self.account(timer::get_time() as u64);
        if let Some(m) = &mut self.meter {
            m.lent = lent;
            m.data.grants += u64::from(lent);
        }
    }
}

// Called with interrupts masked before acquiring the ready queue. No work
// on the ordinary dispatch path except a dirty-bit test.
pub(crate) fn before_dispatch() {
    if !DIRTY.swap(false, Relaxed) {
        return;
    }
    for edge in WAITS.exclusive_access().iter_mut() {
        if let Some(session) = &edge.session
            && session.dynamic
        {
            session.select(&mut edge.pending, true);
        }
    }
}

#[derive(Clone)]
pub(super) struct Session {
    dynamic: bool,
    // Only the blocked syscall and its wait edge share this record. No user
    // pointers or owning task references survive in the scheduler.
    report: Arc<UPIntrFreeCell<RunProfile>>,
}
impl Session {
    pub fn prepare(a: &mut Args) -> Result<Self, isize> {
        let [_, count, _, reserved, policy, out] = *a;
        if reserved != 0
            || !matches!(policy, RUN_FIXED | RUN_READY)
            || !(1..=ACG_MAX_REPLIES as u64).contains(&count)
        {
            return Err(-22);
        }
        mm::validate_user_write(
            task::current_user_token(),
            out as *mut u8,
            size_of::<RunProfile>(),
        )?;
        // Equal scores in input order. Reuse all identity and priority checks.
        let mut packed = [0; 8];
        packed[..count as usize].fill(1);
        packed[4..4 + count as usize].fill(1);
        a[3] = u64::from_le_bytes(packed);
        a[4] = PROFILE_HEIGHT;
        Ok(Self {
            dynamic: policy == RUN_READY,
            report: Arc::new(unsafe { UPIntrFreeCell::new(RunProfile::default()) }),
        })
    }

    pub fn attach(&self, pending: &[Target], keys: &[[u64; 3]], start: u64) -> Result<(), isize> {
        // Validate the entire set before changing any TCB. WAITS pins the
        // single-hart transition through insertion of the new edge.
        for target in pending {
            let task = target.task.upgrade().ok_or(-32isize)?;
            if task.inner_exclusive_access().runtime.meter.is_some() {
                return Err(-16);
            }
        }
        for target in pending {
            let i = keys
                .iter()
                .position(|k| (k[1], k[2]) == target.key)
                .unwrap();
            let task = target.task.upgrade().unwrap();
            task.inner_exclusive_access().runtime.meter = Some(Meter {
                i,
                since: start,
                lent: false,
                data: Residency::default(),
            });
        }
        Ok(())
    }

    pub fn detach(&self, target: &Target) {
        let Some(task) = target.task.upgrade() else {
            return;
        };
        let mut inner = task.inner_exclusive_access();
        let rt = &mut inner.runtime;
        let now = timer::get_time() as u64;
        rt.account(now);
        if let Some(mut m) = rt.meter.take() {
            m.data.ended = now;
            self.report.exclusive_access().lanes[m.i] = m.data;
        }
    }

    // Choose at most one target. A wake can displace a still-ready substitute.
    pub fn select(&self, pending: &mut [Target], refill: bool) {
        let blocked = |t: &Target| {
            t.task.upgrade().is_none_or(|task| {
                let inner = task.inner_exclusive_access();
                inner.res.is_none() || inner.runtime.state.blocked()
            })
        };
        let old = pending.iter().position(|t| t.lent);
        let next = pending.iter().position(|t| !self.dynamic || !blocked(t));
        if old == next {
            return;
        }
        if let Some(i) = old {
            let mut report = self.report.exclusive_access();
            if next.is_none() {
                report.parks += 1;
            } else if blocked(&pending[i]) {
                report.transfers += 1;
            } else {
                report.preemptions += 1;
            }
            if let Some(task) = pending[i].task.upgrade() {
                task.inner_exclusive_access().runtime.loan(false);
            }
            pending[i].release();
        }
        if let Some(i) = next
            && let Some(task) = pending[i].task.upgrade()
        {
            adjust(&task, true);
            task.inner_exclusive_access().runtime.loan(true);
            pending[i].lent = true;
            stats::inc(ACG_GRANTS);
            if refill {
                stats::inc(ACG_REFILLS);
            }
        }
    }

    pub fn publish(&self, join: JoinProfile, out: usize) -> Result<isize, isize> {
        let mut r = self.report.exclusive_access();
        r.join = join;
        // repr(C), RV64 LE, only u64 fields, no padding (ABI size assertion).
        let bytes = unsafe {
            core::slice::from_raw_parts(
                core::ptr::from_ref(&*r).cast::<u8>(),
                size_of::<RunProfile>(),
            )
        };
        mm::try_copy_to_user(task::current_user_token(), out as *mut u8, bytes)?;
        Ok(0)
    }
}
