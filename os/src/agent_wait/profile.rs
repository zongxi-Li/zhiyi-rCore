//! Per-call observation. No process-global history and no user pointers in WAITS.
use super::{Process, Target};
use crate::{agent_loop, collab::*, mm, task, timer};

pub(super) struct Trace {
    pub keys: [[u64; 3]; ACG_MAX_REPLIES],
    count: usize,
    out: usize,
    result: JoinProfile,
    #[cfg(feature = "acg-adaptive")]
    pub session: Option<super::adaptive::Session>,
}

impl Trace {
    // Translate the selected policy into bounded ordering scores. The regular
    // P14 checks still enforce identity, authority and the wait lifecycle.
    pub fn prepare(a: &mut Args, id: usize) -> Result<Self, isize> {
        #[cfg(feature = "acg-adaptive")]
        let session = if id == ACG_WAIT_RUN {
            Some(super::adaptive::Session::prepare(a)?)
        } else {
            None
        };
        #[cfg(not(feature = "acg-adaptive"))]
        let _ = id;
        let [_, count, _, hints, selector, out] = *a;
        if !(1..=ACG_MAX_REPLIES as u64).contains(&count) {
            return Err(-22);
        }
        let mode = selector & 255;
        let prior = selector >> 8;
        match mode {
            PROFILE_OBSERVE | PROFILE_HEIGHT | PROFILE_WORK if prior == 0 => (),
            PROFILE_TAIL if (1..=count).contains(&prior) => (),
            _ => return Err(-22),
        }
        let lanes = hints.to_le_bytes();
        let mut scores = [0u8; 8];
        for i in 0..ACG_MAX_REPLIES {
            let (height, work) = (lanes[i], lanes[i + ACG_MAX_REPLIES]);
            if i >= count as usize {
                if height | work != 0 {
                    return Err(-22);
                }
                continue;
            }
            if !(1..=ACG_MAX_HEIGHT).contains(&height) || !(1..=ACG_MAX_HEIGHT).contains(&work) {
                return Err(-22);
            }
            scores[i] = match mode {
                PROFILE_WORK => work,
                PROFILE_TAIL => 1 + u8::from(i as u64 + 1 == prior),
                _ => height,
            };
        }
        mm::validate_user_write(
            task::current_user_token(),
            out as *mut u8,
            size_of::<JoinProfile>(),
        )?;
        a[3] = u64::from_le_bytes(scores);
        a[4] = u64::from(mode != PROFILE_OBSERVE);
        a[5] = 0;
        Ok(Self {
            keys: [[0; 3]; ACG_MAX_REPLIES],
            count: count as usize,
            out: out as usize,
            result: JoinProfile::default(),
            #[cfg(feature = "acg-adaptive")]
            session,
        })
    }

    pub fn checked(&mut self, pending: &[Target]) {
        self.result.checked = timer::get_time() as u64;
        self.result.missing = self.mask(pending, false);
    }

    #[cfg(feature = "acg-adaptive")]
    pub fn attach(&self, pending: &[Target]) -> Result<(), isize> {
        if let Some(session) = &self.session {
            session.attach(pending, &self.keys[..self.count], self.result.checked)?;
        }
        Ok(())
    }

    pub fn lent(&mut self, pending: &[Target]) {
        self.result.initial = self.mask(pending, true);
    }

    fn mask(&self, pending: &[Target], only_lent: bool) -> u64 {
        let mut mask = 0;
        for (i, &[_, instance, tag]) in self.keys[..self.count].iter().enumerate() {
            if pending
                .iter()
                .any(|t| t.key == (instance, tag) && (!only_lent || t.lent))
            {
                mask |= 1 << i;
            }
        }
        mask
    }

    pub fn resumed(&mut self) {
        self.result.resumed = timer::get_time() as u64;
    }

    pub fn publish(mut self, p: &Process, domain: u64, generation: u64) -> Result<isize, isize> {
        let r = &mut self.result;
        agent_loop::stamp_replies(p, domain, generation, &self.keys[..self.count], r)?;
        #[cfg(feature = "acg-adaptive")]
        if let Some(session) = self.session {
            return session.publish(*r, self.out);
        }
        let mut bytes = [0; size_of::<JoinProfile>()];
        let words = [r.checked, r.resumed, r.missing, r.initial]
            .into_iter()
            .chain(r.queued)
            .chain(r.messages);
        for (chunk, word) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        mm::try_copy_to_user(task::current_user_token(), self.out as *mut u8, &bytes)?;
        Ok(0)
    }
}
