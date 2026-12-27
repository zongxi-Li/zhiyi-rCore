//! Guest-owned plan admission, typed inference routing and lifecycle.
use super::*;
use alloc::{string::String, vec::Vec};
use user_lib::{SignalFlags, kill, team_ipc::*};

#[path = "team_plan.rs"]
mod plan;

const STALE: Error = Error::new("TEAM_STALE", "Check boot, team, instance and step");
// The host supplies only an output type. Resolve its prerequisites here,
// never accepting executable names, capability masks or PIDs from a model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Files,
    Alerts,
    Summary,
    Report,
}
#[derive(Clone, Copy)]
struct AgentSpec {
    inputs: &'static [Output],
    output: Output,
    role: &'static str,
    kind: AgentType,
    action: &'static str,
}
const SEARCH: AgentSpec = AgentSpec {
    inputs: &[],
    output: Output::Files,
    role: "search",
    kind: AgentType::Worker,
    action: "keyword",
};
const AUDIT: AgentSpec = AgentSpec {
    inputs: &[Output::Files],
    output: Output::Alerts,
    role: "audit",
    kind: AgentType::Auditor,
    action: "field",
};

const SUMMARY: AgentSpec = AgentSpec {
    inputs: &[Output::Files, Output::Alerts],
    output: Output::Summary,
    role: "summary",
    kind: AgentType::Coordinator,
    action: "",
};
const WRITER: AgentSpec = AgentSpec {
    inputs: &[Output::Files, Output::Alerts, Output::Summary],
    output: Output::Report,
    role: "writer",
    kind: AgentType::General,
    action: "",
};
const REGISTRY: [AgentSpec; 4] = [SEARCH, AUDIT, SUMMARY, WRITER];

fn producer(output: Output) -> Option<AgentSpec> {
    REGISTRY.iter().copied().find(|spec| spec.output == output)
}

struct Member {
    spec: AgentSpec,
    peer: Peer,
    domain: u64,
    generation: u64,
    replied: bool,
    code: Option<i32>,
    released: bool,
}
impl Member {
    fn handshake(&mut self) -> Result<(), Error> {
        if self.peer.send_cap == 0 {
            if let Some(msg) = self.peer.take(REQUEST).map_err(Error::kernel)? {
                if msg.len() != 9 || msg[8] != self.spec.kind as u8 {
                    return Err(INVALID_PARAMS);
                }
                self.peer.send_cap = number(&msg, 0)?;
            }
        }
        Ok(())
    }
    fn stop(&self) {
        if self.code.is_none() {
            kill(self.peer.pid as usize, SignalFlags::SIGINT.bits());
        }
    }
    fn release(&mut self) {
        if self.code.is_some() && !self.released {
            // Exit invalidates grants but delivered messages can still be queued.
            for tag in [REQUEST, SELECT, LINK, FINDINGS, SENT, TOTALS, WRITTEN] {
                let _ = self.peer.take(tag);
            }
            self.released = sys_agent_domain_release(self.domain) == 0;
        }
    }
}
struct Hit {
    id: u64,
    version: u64,
    name: String,
    verdict: &'static str,
}
#[derive(Default)]
pub struct Team {
    members: Vec<Member>,
    deferred: Option<AgentSpec>,
    checkpoint: Option<Vec<u8>>,
    totals: Option<[u8; 3]>,
    retried: u64,
    writer: Option<AgentSpec>,
    report_id: Option<u64>,
    field: String,
    deadline: isize,
    hits: Vec<Hit>,
    target: Option<patrol::Target>,
    link: Option<u64>,
    message_id: Option<u64>,
    selected: bool,
    partial: bool,
    finished: bool,
    cancelled: bool,
    failure: Option<isize>,
}
impl Team {
    fn spawn(&mut self, spec: AgentSpec) -> Result<(), Error> {
        let pid = checked(sys_agent_create("team_agent", spec.kind, 4))?;
        let mut info = AgentDomainInfo::default();
        if let Err(err) = checked(sys_agent_domain_info(pid, &mut info)) {
            kill(pid, SignalFlags::SIGINT.bits());
            return Err(err);
        }
        self.members.push(Member {
            spec,
            peer: Peer {
                pid: pid as u64,
                instance: 0,
                send_cap: 0,
            },
            domain: info.domain_id,
            generation: info.generation,
            replied: false,
            code: None,
            released: false,
        });
        let member = self.members.last_mut().ok_or(INVALID_PARAMS)?;
        let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
        let r = runtime_reply(abi::QUERY_AGENT, &[Number(pid as u64)], &mut out)?;
        member.peer.instance = number(r.data, 8)?;
        member.peer.grant().map_err(Error::kernel)?;
        Ok(())
    }
    fn done(&self) -> bool {
        (self.finished || self.cancelled || self.failure.is_some())
            && self.members.iter().all(|m| m.released)
    }
    fn abort(&mut self) {
        for m in &self.members {
            m.stop()
        }
    }
    pub fn observe_exit(&mut self, pid: usize, code: i32) {
        if let Some(m) = self
            .members
            .iter_mut()
            .find(|m| m.peer.pid == pid as u64 && m.code.is_none())
        {
            m.code = Some(code);
            // Successful workers publish their last message before exiting.
            if code != 0 && !self.cancelled && self.failure.is_none() {
                if m.spec.output == Output::Summary
                    && self.retried == 0
                    && !self.finished
                    && matches!(code, -11 | -4 | -2)
                    && get_time() < self.deadline
                {
                    // Preserve the failed attempt for the trace. Recreate only
                    // the pure reducer, with a new endpoint and bounded retry.
                    self.retried = m.peer.instance;
                    m.release();
                    return;
                }
                self.failure = Some(code as isize);
                self.abort()
            }
            if self.cancelled || self.failure.is_some() || self.finished {
                for m in &mut self.members {
                    m.release()
                }
            }
        }
    }
    fn select(&mut self, term: &[u8]) -> Result<(), Error> {
        if !valid_term(term) {
            return Err(INVALID_PARAMS);
        }
        let mut filters = vec![abi::FS_KEYWORD, 0, term.len() as u8, 0];
        filters.extend_from_slice(term);
        if let Some(t) = &self.target {
            filters.extend_from_slice(&[abi::FS_NAME, 0, t.name.len() as u8, 0]);
            filters.extend_from_slice(t.name.as_bytes());
        }
        let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
        let page = runtime_reply(
            abi::QUERY_FILE,
            &[Number(0), Number(LIMIT as u64), Bytes(&filters)],
            &mut out,
        )?;
        self.partial = number(page.data, 0)? != 0;
        for row in page.data[16..].chunks_exact(abi::FILE_ROW_SIZE) {
            let name = row.get(72..72 + row[57] as usize).ok_or(INVALID_PARAMS)?;
            self.hits.push(Hit {
                id: number(row, 0)?,
                version: number(row, 24)?,
                name: String::from(core::str::from_utf8(name).map_err(|_| INVALID_PARAMS)?),
                verdict: "matched",
            });
        }
        if let Some(t) = &self.target {
            if self.hits.len() != 1 || self.hits[0].id != t.id || self.hits[0].version != t.version
            {
                return Err(Error::kernel(-116));
            }
        }
        if let Some(audit) = self.members.get(1) {
            let mut grants = Vec::new();
            let mut refs = Vec::new();
            for word in [
                audit.peer.pid,
                audit.peer.instance,
                self.link.ok_or(INVALID_PARAMS)?,
            ] {
                refs.extend_from_slice(&word.to_le_bytes());
            }
            for hit in &self.hits {
                let grant = runtime_reply(
                    abi::FS_GRANT,
                    &[
                        Number(hit.id),
                        Number(audit.peer.pid),
                        Number(audit.peer.instance),
                        Number(abi::FILE_READ),
                        Number(LEASE),
                    ],
                    &mut out,
                )?;
                grants.extend_from_slice(&number(grant.data, 0)?.to_le_bytes());
                for word in [hit.id, hit.version] {
                    refs.extend_from_slice(&word.to_le_bytes())
                }
            }
            audit.peer.send(GRANTS, &grants).map_err(Error::kernel)?;
            self.members[0]
                .peer
                .send(CANDIDATES, &refs)
                .map_err(Error::kernel)?;
        } else {
            self.members[0]
                .peer
                .send(CANDIDATES, &[0])
                .map_err(Error::kernel)?;
            self.finished = true
        }
        self.selected = true;
        Ok(())
    }
    fn reduce(&mut self) -> Result<(), Error> {
        // Start the join only after both producers exited successfully. The
        // checkpoint outlives their grants and contains no raw file contents.
        for m in &mut self.members {
            if m.spec.output != Output::Summary || m.peer.instance == self.retried {
                if m.code.is_none() {
                    return Ok(());
                }
                m.release();
                if !m.released {
                    return Ok(());
                }
            }
        }
        if !self
            .members
            .iter()
            .any(|m| m.spec.output == Output::Summary && m.peer.instance != self.retried)
        {
            self.spawn(self.deferred.ok_or(INVALID_PARAMS)?)?;
            return Ok(());
        }
        let m = self.members.last_mut().ok_or(INVALID_PARAMS)?;
        m.handshake()?;
        if m.peer.send_cap == 0 {
            return Ok(());
        }
        if !m.replied {
            let mut packet = vec![u8::from(self.retried != 0)];
            packet.extend_from_slice(self.checkpoint.as_deref().ok_or(INVALID_PARAMS)?);
            m.peer.send(DECISION, &packet).map_err(Error::kernel)?;
            m.replied = true;
        }
        if m.code != Some(0) {
            return Ok(());
        }
        let receipt = m.peer.take(TOTALS).map_err(Error::kernel)?.ok_or(STALE)?;
        if receipt.len() != 11
            || Some(number(&receipt, 0)?) != self.message_id
            || receipt[8..].iter().map(|&n| n as usize).sum::<usize>() != self.hits.len()
        {
            return Err(STALE);
        }
        self.totals = Some([receipt[8], receipt[9], receipt[10]]);
        self.finished = self.writer.is_none();
        Ok(())
    }
    fn report_name(&self) -> String {
        alloc::format!("run-{:x}.txt", self.members[0].peer.instance)
    }

    fn report_text(&self) -> Result<String, Error> {
        let [alert, ready, unknown] = self.totals.ok_or(INVALID_PARAMS)?;
        let mut text = alloc::format!(
            "rCore AgentFS audit\nalert={alert} ready={ready} unknown={unknown} partial={}\nfield={}\n",
            self.partial,
            self.field
        );
        for h in &self.hits {
            writeln!(text, "{} id={} v{} {}", h.name, h.id, h.version, h.verdict)
                .map_err(|_| BUSY)?;
        }
        Ok(text)
    }

    fn save(&mut self) -> Result<(), Error> {
        // Only after the reducer was reaped. Never replay a write on failure.
        if self.members.last().ok_or(INVALID_PARAMS)?.spec.output != Output::Report {
            let reducer = self.members.last_mut().ok_or(INVALID_PARAMS)?;
            reducer.release();
            if reducer.released {
                self.spawn(self.writer.ok_or(INVALID_PARAMS)?)?
            }
            return Ok(());
        }
        let name = self.report_name();
        let text = self.report_text()?;
        if text.len() + 16 > abi::MESSAGE_PAYLOAD_MAX {
            return Err(BUSY);
        }
        let m = self.members.last_mut().ok_or(INVALID_PARAMS)?;
        m.handshake()?;
        if m.peer.send_cap == 0 {
            return Ok(());
        }
        let mut out = vec![0; abi::TOOL_MAX_OUTPUT];
        if !m.replied {
            // FS_CREATE rejects collisions. No open-by-name or overwrite fallback.
            let created = runtime_reply(abi::FS_CREATE, &[ToolText(&name)], &mut out)?;
            let id = number(created.data, 0)?;
            self.report_id = Some(id);
            let grant = runtime_reply(
                abi::FS_GRANT,
                &[
                    Number(id),
                    Number(m.peer.pid),
                    Number(m.peer.instance),
                    Number(abi::FILE_WRITE),
                    Number(LEASE),
                ],
                &mut out,
            )?;
            let mut packet = id.to_le_bytes().to_vec();
            packet.extend_from_slice(&number(grant.data, 0)?.to_le_bytes());
            packet.extend_from_slice(text.as_bytes());
            m.peer.send(DECISION, &packet).map_err(Error::kernel)?;
            m.replied = true;
        }
        if m.code != Some(0) {
            return Ok(());
        }
        let receipt = m.peer.take(WRITTEN).map_err(Error::kernel)?.ok_or(STALE)?;
        if number(&receipt, 0)? != text.len() as u64 || number(&receipt, 8)? != 2 {
            return Err(STALE);
        }
        let read = runtime_reply(
            abi::FS_READ,
            &[
                Number(self.report_id.ok_or(STALE)?),
                Number(0),
                Number(text.len() as u64 + 1),
            ],
            &mut out,
        )?;
        if read.data != text.as_bytes() {
            return Err(STALE);
        }
        self.finished = true;
        Ok(())
    }

    fn advance(&mut self) -> Result<(), Error> {
        if get_time() >= self.deadline {
            return Err(Error::kernel(-110));
        }
        if self.totals.is_some() {
            return self.save();
        }
        if self.checkpoint.is_some() {
            return self.reduce();
        }
        for m in &mut self.members {
            m.handshake()?;
        }
        if self.members.iter().any(|m| !m.replied) {
            return Ok(());
        }
        if self.members.len() == 2 && self.link.is_none() {
            let Some(bytes) = self.members[1].peer.take(LINK).map_err(Error::kernel)? else {
                return Ok(());
            };
            self.link = Some(number(&bytes, 0)?);
        }
        if !self.selected {
            if let Some(term) = self.members[0].peer.take(SELECT).map_err(Error::kernel)? {
                self.select(&term)?;
            }
        }
        if self.selected && !self.finished {
            if self.message_id.is_none() {
                let Some(sent) = self.members[0].peer.take(SENT).map_err(Error::kernel)? else {
                    return Ok(());
                };
                self.message_id = Some(number(&sent, 0)?);
            }
            if let Some(receipt) = self.members[1].peer.take(FINDINGS).map_err(Error::kernel)? {
                if Some(number(&receipt, 0)?) != self.message_id {
                    return Err(STALE);
                }
                let data = receipt[8..].to_vec();
                if data.len() != self.hits.len() || (self.target.is_some() && data != b"!") {
                    return Err(INVALID_PARAMS);
                }
                let mut checkpoint = receipt[..8].to_vec();
                for (hit, flag) in self.hits.iter_mut().zip(data) {
                    checkpoint.extend_from_slice(&hit.id.to_le_bytes());
                    checkpoint.extend_from_slice(&hit.version.to_le_bytes());
                    checkpoint.push(flag);
                    hit.verdict = match flag {
                        b'!' => "alert",
                        b'+' => "ready",
                        b'?' => "unknown",
                        _ => return Err(INVALID_PARAMS),
                    };
                }
                if self.deferred.is_some() {
                    self.checkpoint = Some(checkpoint);
                } else {
                    self.finished = true;
                }
            }
        }
        Ok(())
    }
    pub fn tick(&mut self) {
        if self.done() {
            return;
        }
        if !self.finished && !self.cancelled && self.failure.is_none() {
            if let Err(e) = self.advance() {
                self.failure = Some(e.errno.unwrap_or(-1) as isize);
                self.abort();
            }
        }
        if self.finished || self.cancelled || self.failure.is_some() {
            for m in &mut self.members {
                m.release()
            }
        }
    }
    pub fn invoke(
        slot: &mut Option<Self>,
        patrol: &mut Option<patrol::Patrol>,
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
        if op == "team.start" {
            let bound = args.field("patrol").is_ok();
            if bound {
                args.only(&["boot_id", "result", "patrol", "version"])?;
            } else {
                args.only(&["boot_id", "result"])?;
            }
            if slot.as_ref().is_some_and(|t| !t.done()) {
                return Err(Error::new("TEAM_BUSY", "Team still active"));
            }
            let goal = match text("result")?.as_str() {
                "files" => Output::Files,
                "alerts" => Output::Alerts,
                "summary" => Output::Summary,
                "report" => Output::Report,
                _ => return Err(INVALID_PARAMS),
            };
            let outputs = plan::resolve(goal, REGISTRY.len(), |o| {
                producer(o).map(|spec| spec.inputs)
            })
            .map_err(|_| INVALID_PARAMS)?;
            let target = if bound {
                if goal != Output::Report {
                    return Err(INVALID_PARAMS);
                }
                Some(patrol::Patrol::claim(
                    patrol,
                    args.positive("patrol")?,
                    args.positive("version")?,
                )?)
            } else {
                None
            };
            let t = slot.insert(Self {
                target,
                deadline: get_time() + DEADLINE,
                ..Default::default()
            });
            for output in outputs {
                let spec = producer(output).ok_or(INVALID_PARAMS)?;
                if spec.output == Output::Report {
                    t.writer = Some(spec);
                    continue;
                }
                if spec.output == Output::Summary {
                    t.deferred = Some(spec);
                    continue;
                }
                if let Err(e) = t.spawn(spec) {
                    t.failure = Some(-1);
                    t.abort();
                    return Err(e);
                }
            }
        }
        let t = slot
            .as_mut()
            .filter(|t| !t.members.is_empty())
            .ok_or(STALE)?;
        let id = t.members[0].peer.instance;
        if op != "team.start" && args.positive("team")? != id {
            return Err(STALE);
        }
        match op {
            "team.poll" => args.only(&["boot_id", "team"])?,
            "team.reply" => {
                args.only(&["boot_id", "team", "instance", "step", "action", "value"])?;
                let instance = args.positive("instance")?;
                let search = t.members[0].peer;
                let m = t
                    .members
                    .iter_mut()
                    .find(|m| m.peer.instance == instance)
                    .ok_or(STALE)?;
                if m.spec.action.is_empty()
                    || t.cancelled
                    || t.failure.is_some()
                    || m.code.is_some()
                    || m.replied
                    || m.peer.send_cap == 0
                    || args.positive("step")? != 1
                {
                    return Err(STALE);
                }
                let value = text("value")?;
                if t.target
                    .as_ref()
                    .is_some_and(|target| target.field != value.as_str())
                    || text("action")?.as_str() != m.spec.action
                    || !valid_term(value.as_str().as_bytes())
                {
                    return Err(INVALID_PARAMS);
                }
                let mut payload = Vec::new();
                if m.spec.kind == AgentType::Auditor {
                    t.field = String::from(value.as_str());
                    payload.extend_from_slice(&search.pid.to_le_bytes());
                    payload.extend_from_slice(&search.instance.to_le_bytes());
                }
                payload.extend_from_slice(value.as_str().as_bytes());
                m.peer.send(DECISION, &payload).map_err(Error::kernel)?;
                m.replied = true;
            }
            "team.cancel" => {
                args.only(&["boot_id", "team"])?;
                if !t.done() {
                    t.cancelled = true;
                    t.abort();
                }
            }
            "team.start" => (),
            _ => return Err(INVALID_PARAMS),
        }
        t.tick();
        let state = if !t.done() {
            "running"
        } else if t.cancelled {
            "cancelled"
        } else if t.failure.is_some() {
            "failed"
        } else {
            "completed"
        };
        write!(
            body,
            r#"{{"team":{id},"state":"{state}","errno":{},"members":["#,
            t.failure.unwrap_or(0)
        )
        .map_err(|_| BUSY)?;
        for (i, m) in t.members.iter().enumerate() {
            let pending = !m.spec.action.is_empty()
                && m.code.is_none()
                && m.peer.send_cap != 0
                && !m.replied
                && !t.cancelled
                && t.failure.is_none();
            write!(body,r#"{}{{"role":"{}","pid":{},"instance":{},"domain_id":{},"generation":{},"requested":{pending},"released":{},"exit_code":{}}}"#,if i==0{""}else{","},m.spec.role,m.peer.pid,m.peer.instance,m.domain,m.generation,m.released,m.code.map(|c|alloc::format!("{c}")).as_deref().unwrap_or("null")).map_err(|_|BUSY)?;
        }
        write!(
            body,
            r#"],"message_id":{},"partial":{},"files":["#,
            t.message_id.unwrap_or(0),
            t.partial
        )
        .map_err(|_| BUSY)?;
        if state == "completed" {
            for (i, h) in t.hits.iter().enumerate() {
                write!(
                    body,
                    r#"{}{{"file_id":{},"version":{},"status":"{}","name":"#,
                    if i == 0 { "" } else { "," },
                    h.id,
                    h.version,
                    h.verdict
                )
                .map_err(|_| BUSY)?;
                quote(&h.name, body).map_err(|_| BUSY)?;
                body.write_char('}').map_err(|_| BUSY)?;
            }
        }
        write!(body, r#"],"retried":{}"#, t.retried).map_err(|_| BUSY)?;
        if let Some([alert, ready, unknown]) = t.totals.filter(|_| state == "completed") {
            write!(
                body,
                r#","summary":{{"alert":{alert},"ready":{ready},"unknown":{unknown}}}"#
            )
            .map_err(|_| BUSY)?;
        }
        if let Some(file_id) = t.report_id {
            write!(
                body,
                r#","report":{{"file_id":{file_id},"name":"{}"}}"#,
                t.report_name()
            )
            .map_err(|_| BUSY)?;
        }
        body.write_char('}').map_err(|_| BUSY)
    }
}
