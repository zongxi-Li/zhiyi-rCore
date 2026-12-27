//! Persistent AgentFS subscription. Only the child waits on kernel events.
//! The manager consumes versioned observations and admits at most two teams.
use super::*;
use alloc::string::String;
use user_lib::{
    SignalFlags, agent_loop, exit, fork, kill, pipe_with_nonblocking_ends,
    team_ipc::{valid_term, verdict},
};
const STALE: Error = Error::new("PATROL_STALE", "No matching live alert");
const TTL: isize = 120_000;

#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub field: String,
    pub id: u64,
    pub version: u64,
}

fn sample(name: &str, field: &str) -> Result<(u64, u64, u8), Error> {
    let mut filter = vec![abi::FS_NAME, 0, name.len() as u8, 0];
    filter.extend_from_slice(name.as_bytes());
    let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
    let r = runtime_reply(
        abi::QUERY_FILE,
        &[Number(0), Number(1), Bytes(&filter)],
        &mut out,
    )?;
    let row = r.data.get(16..16 + abi::FILE_ROW_SIZE).ok_or(STALE)?;
    let len = row[60] as usize;
    let flag = if row[56] & 2 != 0 && abi::le_u32(row, 48) == Some(len as u32) {
        verdict(&row[184..184 + len], field.as_bytes())
    } else {
        b'?'
    };
    Ok((number(row, 0)?, number(row, 24)?, flag))
}

fn listen(target: &Target, fd: usize, deadline: isize) -> Result<(), Error> {
    agent_loop::watch(abi::event_mask(abi::HEARTBEAT)).map_err(Error::kernel)?;
    agent_loop::heartbeat_set(1000).map_err(Error::kernel)?;
    agent_loop::watch_file(target.id as usize).map_err(Error::kernel)?;
    let mut last = 0;
    // Subscribe before sampling. Changes racing the baseline are coalesced.
    while get_time() < deadline {
        let (id, version, flag) = sample(&target.name, &target.field)?;
        if id != target.id {
            return Err(STALE);
        }
        if version > last {
            let mut packet = [flag; 9];
            packet[..8].copy_from_slice(&version.to_le_bytes());
            // A slow consumer cannot pin the listener forever.
            if user_lib::write(fd, &packet) != 9 {
                return Err(BUSY);
            }
            last = version;
        }
        loop {
            let event = agent_loop::wait().map_err(Error::kernel)?;
            if get_time() >= deadline {
                return Ok(());
            }
            if event.kind == abi::FILE_CHANGED && event.source == id {
                break;
            }
        }
    }
    Ok(())
}

pub struct Patrol {
    handle: u64,
    pid: usize,
    pipe: Option<usize>,
    target: Target,
    deadline: isize,
    flag: u8,
    armed: bool,
    pending: bool,
    claimed: u8,
    cancelled: bool,
    exited: bool,
}

impl Patrol {
    fn start(slot: &mut Option<Self>, name: &str, field: &str) -> Result<(), Error> {
        if slot.as_ref().is_some_and(|p| !p.exited) {
            return Err(Error::new("PATROL_BUSY", "Listener active"));
        }
        if name.len() > 24
            || !valid_term(name.as_bytes())
            || !valid_term(field.as_bytes())
            || field.len() > 66
        {
            return Err(INVALID_PARAMS);
        }
        let (id, _, _) = sample(name, field)?;
        let target = Target {
            name: String::from(name),
            field: String::from(field),
            id,
            version: 0,
        };
        let handle = slot.as_ref().map_or(1, |p| p.handle + 1);
        let deadline = get_time() + TTL;
        let mut pipe = [0; 2];
        checked(pipe_with_nonblocking_ends(&mut pipe, true, true))?;
        let pid = fork();
        if pid == 0 {
            close(pipe[0]);
            for fd in 0..3 {
                close(fd);
            }
            let ok = listen(&target, pipe[1], deadline).is_ok();
            close(pipe[1]);
            exit(if ok { 0 } else { 1 });
        }
        close(pipe[1]);
        if pid < 0 {
            close(pipe[0]);
            return Err(Error::kernel(pid));
        }
        *slot = Some(Self {
            handle,
            pid: pid as usize,
            pipe: Some(pipe[0]),
            target,
            deadline,
            flag: b'?',
            armed: false,
            pending: false,
            claimed: 0,
            cancelled: false,
            exited: false,
        });
        Ok(())
    }
    pub fn observe_exit(&mut self, pid: usize) {
        if pid == self.pid && !self.exited {
            self.exited = true;
            if let Some(fd) = self.pipe.take() {
                close(fd);
            }
        }
    }
    #[inline(never)]
    fn collect(&mut self) -> Result<(), Error> {
        let Some(fd) = self.pipe else { return Ok(()) };
        let mut packet = [0; 9];
        loop {
            match read(fd, &mut packet) {
                0 => return Ok(()),
                9 => (),
                _ => return Err(Error::kernel(-5)),
            }
            self.target.version = number(&packet, 0)?;
            self.flag = packet[8];
            match self.flag {
                b'+' => {
                    self.armed = true;
                    self.pending = false;
                }
                b'!' => {
                    self.pending |= self.armed;
                    self.armed = false;
                }
                _ => self.pending = false,
            }
        }
    }
    // File writes and team replies also pass through the RPC loop. Drain
    // between frames, including while the host is awaiting model responses.
    pub fn tick(&mut self) {
        if self.active() && self.collect().is_err() {
            self.pending = false;
            self.armed = false;
            kill(self.pid, SignalFlags::SIGINT.bits());
        }
    }
    fn active(&self) -> bool {
        !self.cancelled && !self.exited && get_time() < self.deadline
    }
    pub fn claim(slot: &mut Option<Self>, handle: u64, version: u64) -> Result<Target, Error> {
        let p = slot
            .as_mut()
            .filter(|p| p.handle == handle && p.active())
            .ok_or(STALE)?;
        p.collect()?;
        let t = &p.target;
        if !p.pending
            || p.claimed >= 2
            || t.version != version
            || sample(&t.name, &t.field)? != (t.id, version, b'!')
        {
            return Err(STALE);
        }
        p.pending = false;
        p.claimed += 1;
        Ok(t.clone())
    }
    pub fn invoke(
        slot: &mut Option<Self>,
        args: Args<'_>,
        op: &str,
        boot: &str,
        body: &mut Body,
    ) -> Result<(), Error> {
        let text = |key| {
            args.json
                .text::<80>(args.field(key)?, 72)
                .ok_or(INVALID_PARAMS)
        };
        if text("boot_id")?.as_str() != boot {
            return Err(STALE);
        }
        if op == "patrol.start" {
            args.only(&["boot_id", "name", "field"])?;
            Self::start(slot, text("name")?.as_str(), text("field")?.as_str())?;
        } else {
            args.only(&["boot_id", "patrol"])?;
            if args.positive("patrol")? != slot.as_ref().ok_or(STALE)?.handle {
                return Err(STALE);
            }
        }
        let p = slot.as_mut().ok_or(STALE)?;
        if op == "patrol.cancel" && !p.exited && !p.cancelled {
            checked(kill(p.pid, SignalFlags::SIGINT.bits()))?;
            p.cancelled = true;
        }
        if p.active() {
            p.collect()?;
        }
        let state = if p.cancelled {
            "cancelled"
        } else if get_time() >= p.deadline {
            "expired"
        } else if p.exited {
            "failed"
        } else if p.target.version == 0 {
            "starting"
        } else if p.pending && p.claimed < 2 {
            "triggered"
        } else {
            "waiting"
        };
        let status = match p.flag {
            b'+' => "ready",
            b'!' => "alert",
            _ => "unknown",
        };
        write!(body,r#"{{"patrol":{},"pid":{},"file_id":{},"version":{},"state":"{state}","status":"{status}","claimed":{},"reaped":{}}}"#,p.handle,p.pid,p.target.id,p.target.version,p.claimed,p.exited).map_err(|_|BUSY)
    }
}
