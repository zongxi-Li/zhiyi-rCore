//! Guest-owned plan admission, typed inference routing and lifecycle.
use super::*;
use alloc::{string::String, vec::Vec};
use user_lib::{SignalFlags, kill, team_ipc::*};

#[path = "team_plan.rs"]
mod plan;

const STALE: Error = Error::new("TEAM_STALE", "Check boot, team, instance and step");
// The host supplies an output type or a set of capabilities. Resolve its prerequisites here,
// never accepting executable names, capability masks or PIDs from a model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Files,
    Alerts,
    Summary,
    Counter,
    Queue,
    Report,
}
#[derive(Clone, Copy)]
struct AgentSpec {
    program: &'static str,
    capability: &'static str,
    permission: &'static str,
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
    program: "team_search",
    capability: "find",
    permission: "index",
    kind: AgentType::Worker,
    action: "keyword",
};
const AUDIT: AgentSpec = AgentSpec {
    inputs: &[Output::Files],
    output: Output::Alerts,
    role: "audit",
    program: "team_audit",
    capability: "check",
    permission: "snapshot",
    kind: AgentType::Auditor,
    action: "field",
};

const SUMMARY: AgentSpec = AgentSpec {
    inputs: &[Output::Files, Output::Alerts],
    output: Output::Summary,
    role: "summary",
    program: "team_summary",
    capability: "count",
    permission: "none",
    kind: AgentType::Coordinator,
    action: "",
};
const WRITER: AgentSpec = AgentSpec {
    inputs: &[Output::Files, Output::Alerts, Output::Summary],
    output: Output::Report,
    role: "writer",
    program: "team_writer",
    capability: "save",
    permission: "new_report",
    kind: AgentType::General,
    action: "",
};
const COUNTER: AgentSpec = AgentSpec {
    inputs: &[Output::Alerts],
    output: Output::Counter,
    role: "counter",
    program: "team_counter",
    capability: "verify",
    permission: "none",
    kind: AgentType::Coordinator,
    action: "",
};
const TRIAGE: AgentSpec = AgentSpec {
    program: include!(concat!(env!("OUT_DIR"), "/triage_v1.rs")),
    output: Output::Queue,
    role: "triage",
    capability: "triage",
    ..COUNTER
};
const MAX_LAUNCHES: usize = 5;
const REGISTRY: &[AgentSpec] = &[
    SEARCH,
    AUDIT,
    SUMMARY,
    COUNTER,
    TRIAGE,
    #[cfg(not(feature = "team-readonly-test"))]
    WRITER,
];

// Only trusted, built-in names. Discovery never treats an arbitrary disk
// entry or a user-supplied string as an executable path.
const FLAGS_V1: &[&str] = include!(concat!(env!("OUT_DIR"), "/flags_v1.rs"));

fn flag_provider(program: &'static str) -> AgentSpec {
    AgentSpec {
        program,
        inputs: &[Output::Alerts],
        ..SUMMARY
    }
}

fn installed(spec: &AgentSpec) -> bool {
    !spec.program.is_empty() && installed_program(&alloc::format!("{}\0", spec.program))
}

fn registry(body: &mut Body) -> Result<(), Error> {
    body.write_str(r#"{"version":2,"agents":["#)
        .map_err(|_| BUSY)?;
    for (i, spec) in REGISTRY
        .iter()
        .filter(|s| s.output != Output::Queue && installed(s))
        .enumerate()
    {
        write!(body, r#"{}{{"capability":"{}","program":"{}","role":"{}","permission":"{}","action":"{}","domains":1,"context_pages":{},"inputs":["#,
            if i == 0 { "" } else { "," }, spec.capability, spec.program, spec.role, spec.permission, spec.action, TEAM_PAGES).map_err(|_| BUSY)?;
        for (j, input) in spec.inputs.iter().enumerate() {
            let source = producer(*input).ok_or(INVALID_PARAMS)?;
            write!(
                body,
                r#"{}"{}""#,
                if j == 0 { "" } else { "," },
                source.capability
            )
            .map_err(|_| BUSY)?;
        }
        write!(body, r#"],"output":"{}"}}"#, spec.output.label()).map_err(|_| BUSY)?;
    }
    body.write_str(r#"],"extensions":{"flags_v1":["#)
        .map_err(|_| BUSY)?;
    for (i, &name) in FLAGS_V1
        .iter()
        .filter(|name| installed(&flag_provider(name)))
        .enumerate()
    {
        if i != 0 {
            body.write_char(',').map_err(|_| BUSY)?;
        }
        quote(name, body).map_err(|_| BUSY)?;
    }
    body.write_str("]}").map_err(|_| BUSY)?;
    if installed(&TRIAGE) && installed(&AUDIT) && installed(&SEARCH) {
        body.write_str(r#","triage_v1":"#).map_err(|_| BUSY)?;
        quote(TRIAGE.program, body).map_err(|_| BUSY)?;
        if installed(&SUMMARY) && installed(&COUNTER) && installed(&WRITER) {
            body.write_str(r#","mission_v1":true"#).map_err(|_| BUSY)?;
        }
    }
    body.write_char('}').map_err(|_| BUSY)
}

const TEAM_PAGES: usize = 4;
impl Output {
    fn label(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Alerts => "alerts",
            Self::Summary => "summary",
            Self::Counter => "counter",
            Self::Queue => "queue",
            Self::Report => "report",
        }
    }
}

fn assemble(needs: &str) -> Result<Vec<Output>, Error> {
    let mut outputs = Vec::new();
    for capability in plan::requirements(needs).map_err(|_| INVALID_PARAMS)? {
        let goal = REGISTRY
            .iter()
            .find(|spec| spec.capability == capability)
            .ok_or(Error::new("TEAM_UNAVAILABLE", "Capability not registered"))?
            .output;
        for output in plan::resolve(goal, REGISTRY.len(), |o| producer(o).map(|s| s.inputs))
            .map_err(|_| INVALID_PARAMS)?
        {
            if !outputs.contains(&output) {
                outputs.push(output);
            }
        }
    }
    for output in &outputs {
        if !installed(&producer(*output).ok_or(STALE)?) {
            return Err(Error::new(
                "TEAM_UNAVAILABLE",
                "Agent executable is not installed",
            ));
        }
    }
    Ok(outputs)
}

fn required_inputs(outputs: &[Output]) -> Result<Vec<usize>, Error> {
    let verify = outputs.contains(&Output::Counter);
    let mut required = Vec::new();
    for &out in outputs {
        let mut mask = 0;
        for input in producer(out).ok_or(STALE)?.inputs {
            mask |= 1 << outputs.iter().position(|x| x == input).ok_or(STALE)?;
        }
        if let Some(q) = outputs.iter().position(|x| *x == Output::Queue) {
            if out == Output::Summary {
                mask |= 1 << q;
            }
            if out == Output::Counter {
                mask |= 1
                    << outputs
                        .iter()
                        .position(|x| *x == Output::Summary)
                        .ok_or(STALE)?;
            }
        }
        // Never permit a write before both branches of an approved join.
        if out == Output::Report && verify {
            mask |= 1
                << outputs
                    .iter()
                    .position(|x| *x == Output::Counter)
                    .ok_or(STALE)?;
        }
        required.push(mask);
    }

    Ok(required)
}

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
    counts: Option<[u8; 3]>,
}
impl Member {
    fn handshake(&mut self) -> Result<(), Error> {
        if self.peer.send_cap == 0 {
            if let Some(msg) = self.peer.take(REQUEST).map_err(Error::kernel)? {
                if msg.get(9..) != Some(self.spec.program.as_bytes())
                    || msg[8] != self.spec.kind as u8
                {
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
            for tag in [
                REQUEST, SELECT, LINK, FINDINGS, SENT, TOTALS, WRITTEN, PRIORITIES, ASSIST,
            ] {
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
/// Opt-in checkpoint between the release of the producers and reduction.
/// The host can acknowledge this checkpoint but cannot supply its results.
struct Revision {
    serial_edge: bool,
    min_alerts: usize,
    alerts: usize,
    phase: &'static str,
    free: usize,
    waited: bool,
    replan: Option<Replan>,
}

/// The checkpoint offer is frozen before the model runs. The live slot
/// count is sampled again after the choice, never treated as a reservation.
struct Replan {
    round: u8, // 0 keeps the original single-decision wire format
    free: usize,
    can_verify: bool,
    choice: &'static str,
}

impl Revision {
    fn skip_writer(&self) -> bool {
        self.alerts < self.min_alerts
    }
}

fn domain_slots() -> Result<(u64, u64), Error> {
    let [_, domain, generation] = identity()?;
    let [capacity, occupied] =
        user_lib::collab::domain_slots(domain, generation).map_err(Error::kernel)?;
    Ok((capacity, capacity.checked_sub(occupied).ok_or(STALE)?))
}

#[derive(Default)]
pub struct Team {
    mission: bool,
    delegation: Option<(u64, &'static str)>,
    summary_provider: Option<AgentSpec>,
    checklist: bool,
    revision: Option<Revision>,
    members: Vec<Member>,
    dag: Option<plan::Dag<Output>>,
    cross_check: bool,
    substitute: bool,
    launch_limit: usize,
    retry_allowed: bool,
    checkpoint: Option<Vec<u8>>,
    queue: Option<Vec<u8>>,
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
        if self.members.len() >= self.launch_limit {
            return Err(Error::new("TEAM_BUDGET", "Launch budget exhausted"));
        }
        if !installed(&spec) {
            return Err(Error::new("TEAM_UNAVAILABLE", "Missing team executable"));
        }
        let pid = checked(sys_agent_create(spec.program, spec.kind, TEAM_PAGES))?;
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
            counts: None,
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
                    && self.retry_allowed
                    && (!self.cross_check || self.mission)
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
    fn ready_outputs(&self, slots: usize) -> Result<Vec<Output>, Error> {
        let dag = self.dag.as_ref().ok_or(STALE)?;
        let mut active = Vec::new();
        let mut done = Vec::new();
        for m in &self.members {
            if m.peer.instance == self.retried {
                continue;
            }
            let mut output = m.spec.output;
            if output == Output::Counter && self.retried != 0 && !self.cross_check {
                output = Output::Summary;
            }
            // A completed reducer publishes only after its typed receipt was
            // correlated, its process exited, and its domain was reclaimed.
            if m.code == Some(0)
                && m.released
                && (!matches!(output, Output::Summary | Output::Counter) || m.counts.is_some())
            {
                done.push(output);
            } else {
                active.push(output);
            }
        }
        Ok(dag.ready(&active, &done, slots.saturating_sub(active.len())))
    }

    fn prioritize(&mut self) -> Result<(), Error> {
        for m in self.members.iter_mut().take(2) {
            if m.code != Some(0) {
                return Ok(());
            }
            m.release();
            if !m.released {
                return Ok(());
            }
        }
        if self.members.len() == 2 {
            if self.ready_outputs(1)?.as_slice() != [Output::Queue] {
                return Err(STALE);
            }
            self.spawn(TRIAGE)?;
        }
        let m = self.members.get_mut(2).ok_or(STALE)?;
        m.handshake()?;
        if m.peer.send_cap == 0 {
            return Ok(());
        }
        let checkpoint = self.checkpoint.as_deref().ok_or(STALE)?;
        let flags: Vec<_> = checkpoint[8..]
            .chunks_exact(17)
            .map(|row| row[16])
            .collect();
        if !m.replied {
            let mut packet = vec![if !self.mission {
                3
            } else if self.cross_check {
                5
            } else {
                4
            }];
            packet.extend_from_slice(&checkpoint[..8]);
            packet.extend_from_slice(&flags);
            m.peer.send(DECISION, &packet).map_err(Error::kernel)?;
            m.replied = true;
        }
        if self.mission && self.delegation.is_none() {
            let Some((request, proposal)) = m.peer.receive(ASSIST).map_err(Error::kernel)? else {
                return if m.code.is_some() { Err(STALE) } else { Ok(()) };
            };
            if proposal.len() != 9 || proposal[..8] != checkpoint[..8] || request == 0 {
                return Err(STALE);
            }
            let needed = self.cross_check || flags.iter().any(|&flag| flag != b'+');
            let resolution = match plan::delegate(proposal[8], needed, self.launch_limit) {
                Ok(true) => {
                    if !self.cross_check {
                        self.dag
                            .as_mut()
                            .ok_or(STALE)?
                            .extend_checked(Output::Counter, required_inputs)?;
                        self.cross_check = true;
                    }
                    (1, "accepted")
                }
                Ok(false) => (0, "skipped"),
                Err(plan::PlanError::Budget) => (2, "denied"),
                _ => return Err(STALE),
            };
            let mut response = request.to_le_bytes().to_vec();
            response.push(resolution.0);
            m.peer.send(RESOLUTION, &response).map_err(Error::kernel)?;
            self.delegation = Some((request, resolution.1));
        }
        if m.code == Some(0) {
            let receipt = m
                .peer
                .take(PRIORITIES)
                .map_err(Error::kernel)?
                .ok_or(STALE)?;
            if Some(number(&receipt, 0)?) != self.message_id
                || !plan::valid_queue(&flags, &receipt[8..])
            {
                return Err(STALE);
            }
            self.queue = Some(receipt[8..].to_vec());
            self.finished = !self.mission;
        }
        Ok(())
    }

    fn reduce(&mut self) -> Result<(), Error> {
        // Start the join only after both producers exited successfully. The
        // checkpoint outlives their grants and contains no raw file contents.
        for m in &mut self.members {
            if !matches!(m.spec.output, Output::Summary | Output::Counter)
                || m.peer.instance == self.retried
            {
                if m.code.is_none() {
                    return Ok(());
                }
                m.release();
                if !m.released {
                    return Ok(());
                }
            }
        }
        if let Some(r) = &mut self.revision {
            if r.phase == "audit" {
                r.alerts = self
                    .hits
                    .iter()
                    .filter(|h| matches!(h.verdict, "alert" | "pending"))
                    .count();
                if r.skip_writer() {
                    self.writer = None;
                    // One unused launch can pay for recovery of a pure reducer.
                    if !self.cross_check && self.launch_limit >= 4 {
                        self.substitute = true;
                        self.retry_allowed = true;
                    }
                }
                if let Some(offer) = &mut r.replan {
                    offer.free = domain_slots()?.1 as usize;
                    // Two producers have exited. Reserve summary and any mandatory writer.
                    offer.can_verify = self.members.len() + 2 + usize::from(self.writer.is_some())
                        <= self.launch_limit;
                }
                r.phase = "checkpoint";
            }
            if r.phase == "checkpoint" {
                return Ok(());
            }
            if r.phase == "waiting" {
                let (_, free) = domain_slots()?;
                r.free = free as usize;
                if free == 0 {
                    r.waited = true;
                    return Ok(());
                }
                r.phase = if !self.cross_check {
                    "single"
                } else if free == 1 || r.serial_edge {
                    "serial"
                } else {
                    "parallel"
                };
            }
        }
        let serial = self.revision.as_ref().is_some_and(|r| r.phase == "serial");
        let ready = self.ready_outputs(if serial { 1 } else { 2 })?;
        for output in ready {
            // Writes additionally require the validated join below.
            if output == Output::Report {
                continue;
            }
            let spec = if self.mission && self.retried != 0 && output == Output::Summary {
                flag_provider("ext_tally")
            } else if self.retried != 0 && self.substitute {
                COUNTER
            } else {
                match output {
                    Output::Summary => self.summary_provider.unwrap_or(SUMMARY),
                    _ => producer(output).ok_or(STALE)?,
                }
            };
            self.spawn(spec)?;
        }
        let checkpoint = self.checkpoint.as_deref().ok_or(INVALID_PARAMS)?;
        let mut agreed = None;
        let mut received = 0;
        for m in &mut self.members {
            if !matches!(m.spec.output, Output::Summary | Output::Counter)
                || m.peer.instance == self.retried
            {
                continue;
            }
            m.handshake()?;
            if m.peer.send_cap == 0 {
                continue;
            }
            if !m.replied {
                let packet = if m.spec.inputs == [Output::Alerts] {
                    let mut packet = vec![2];
                    packet.extend_from_slice(&checkpoint[..8]);
                    packet.extend(checkpoint[8..].chunks_exact(17).map(|row| row[16]));
                    packet
                } else {
                    let mut packet = vec![u8::from(self.retried != 0)];
                    packet.extend_from_slice(checkpoint);
                    packet
                };
                m.peer.send(DECISION, &packet).map_err(Error::kernel)?;
                m.replied = true;
            }
            if m.code != Some(0) {
                continue;
            }
            if m.counts.is_none() {
                let receipt = m.peer.take(TOTALS).map_err(Error::kernel)?.ok_or(STALE)?;
                if receipt.len() != 11
                    || Some(number(&receipt, 0)?) != self.message_id
                    || receipt[8..].iter().map(|&n| n as usize).sum::<usize>() != self.hits.len()
                {
                    return Err(STALE);
                }
                m.counts = Some([receipt[8], receipt[9], receipt[10]]);
            }
            if agreed.is_some() && agreed != m.counts {
                return Err(Error::kernel(-74));
            }
            agreed = m.counts;
            m.release();
            if m.released {
                received += 1;
            }
        }
        if received != 1 + usize::from(self.cross_check) {
            return Ok(());
        }
        if let Some(r) = &self.revision {
            if agreed.ok_or(STALE)?[0] as usize != r.alerts {
                return Err(Error::kernel(-74));
            }
        }
        // A late join reuses the correlated summary. No report grant exists yet.
        if let Some(r) = &mut self.revision {
            if let Some(offer) = &mut r.replan {
                if offer.round == 1
                    && offer.choice == "count"
                    && offer.can_verify
                    && self.retried == 0
                    && !self.cross_check
                {
                    offer.free = domain_slots()?.1 as usize;
                    offer.round = 2;
                    offer.choice = "pending";
                    r.phase = "checkpoint";
                    r.serial_edge = true;
                    r.free = 0;
                    return Ok(());
                }
            }
        }
        if self.mission {
            let mut expected = [0u8; 3];
            for hit in &self.hits {
                expected[match hit.verdict {
                    "alert" => 0,
                    "ready" => 1,
                    _ => 2,
                }] += 1;
            }
            if agreed != Some(expected) {
                return Err(Error::kernel(-74));
            }
        }
        self.totals = agreed;
        self.finished = self.writer.is_none();
        Ok(())
    }
    fn report_name(&self) -> String {
        alloc::format!("run-{:x}.txt", self.members[0].peer.instance)
    }

    fn report_text(&self) -> Result<String, Error> {
        let [alert, ready, unknown] = self.totals.ok_or(INVALID_PARAMS)?;
        let mut text = if self.checklist {
            alloc::format!(
                "rCore checklist\npending={alert} done={ready} unknown={unknown} partial={}\nproject={}\n",
                self.partial,
                self.field
            )
        } else {
            alloc::format!(
                "rCore AgentFS audit\nalert={alert} ready={ready} unknown={unknown} partial={}\nfield={}\n",
                self.partial,
                self.field
            )
        };
        for h in &self.hits {
            writeln!(text, "{} id={} v{} {}", h.name, h.id, h.version, h.verdict)
                .map_err(|_| BUSY)?;
        }
        if self.mission {
            for &idx in self.queue.as_ref().ok_or(STALE)? {
                let hit = self.hits.get(idx as usize).ok_or(STALE)?;
                let action = if hit.verdict == "alert" {
                    "investigate"
                } else {
                    "check-source"
                };
                writeln!(text, "{} {}", hit.id, action).map_err(|_| BUSY)?;
            }
        }
        Ok(text)
    }

    fn save(&mut self) -> Result<(), Error> {
        // Only after the reducer was reaped. Never replay a write on failure.
        if self.members.last().ok_or(INVALID_PARAMS)?.spec.output != Output::Report {
            for member in &mut self.members {
                member.release();
                if !member.released {
                    return Ok(());
                }
            }
            if self.ready_outputs(1)?.as_slice() != [Output::Report] {
                return Err(STALE);
            }
            self.spawn(self.writer.ok_or(INVALID_PARAMS)?)?;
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
            if self.queue.is_none()
                && self
                    .dag
                    .as_ref()
                    .is_some_and(|d| d.nodes.contains(&Output::Queue))
            {
                return self.prioritize();
            }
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
                        b'!' if self.checklist => "pending",
                        b'+' if self.checklist => "done",
                        b'!' => "alert",
                        b'+' => "ready",
                        b'?' => "unknown",
                        _ => return Err(INVALID_PARAMS),
                    };
                }
                if self.dag.as_ref().is_some_and(|d| {
                    d.nodes.contains(&Output::Summary) || d.nodes.contains(&Output::Queue)
                }) {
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
        let checklist = op == "team.checklist";
        let op = if checklist { "team.start" } else { op };
        if op == "team.registry" {
            args.only(&["boot_id"])?;
            return registry(body);
        }
        if matches!(op, "team.start" | "team.plan" | "team.admit" | "team.graph") {
            let graph = op == "team.graph" || args.field("graph").is_ok();
            let constrained = matches!(op, "team.admit" | "team.graph")
                || (op == "team.start" && args.field("budget").is_ok());
            let bound = args.field("patrol").is_ok();
            let dynamic = args.field("needs").is_ok();
            if constrained && !dynamic {
                return Err(INVALID_PARAMS);
            }
            let mut outputs = if dynamic {
                if op == "team.graph" {
                    args.only(&["boot_id", "needs", "budget", "prefer", "graph", "provider"])?;
                } else if op == "team.admit" {
                    args.only(&["boot_id", "needs", "budget", "prefer", "provider"])?;
                } else if constrained {
                    args.only(&[
                        "boot_id",
                        "needs",
                        "budget",
                        "prefer",
                        "expected",
                        "min_alerts",
                        "adaptive",
                        "graph",
                        "provider",
                    ])?;
                } else {
                    args.only(&["boot_id", "needs"])?;
                }
                assemble(text("needs")?.as_str())?
            } else {
                if op == "team.plan" {
                    return Err(INVALID_PARAMS);
                }
                if bound {
                    args.only(&["boot_id", "result", "patrol", "version"])?;
                } else {
                    args.only(&["boot_id", "result"])?;
                }
                assemble(match text("result")?.as_str() {
                    "files" => "find",
                    "alerts" => "check",
                    "summary" => "count",
                    "report" => "save",
                    _ => return Err(INVALID_PARAMS),
                })?
            };
            if outputs.contains(&Output::Queue)
                && (!constrained
                    || graph
                    || checklist
                    || args.field("min_alerts").is_ok()
                    || args.field("adaptive").is_ok())
            {
                return Err(INVALID_PARAMS);
            }
            let mission = outputs.contains(&Output::Queue) && outputs.contains(&Output::Report);
            if mission && (!installed(&COUNTER) || args.field("provider").is_ok()) {
                return Err(INVALID_PARAMS);
            }
            let budget = if constrained {
                args.positive("budget")? as usize
            } else {
                MAX_LAUNCHES
            };
            let prefer = if constrained {
                args.number("prefer")?
            } else {
                0
            };
            if checklist
                && (!constrained
                    || !outputs.contains(&Output::Summary)
                    || args.number("min_alerts")? != 0
                    || args.field("adaptive").is_ok())
            {
                return Err(INVALID_PARAMS);
            }
            let summary_provider = if args.field("provider").is_ok() {
                if !constrained || !outputs.contains(&Output::Summary) {
                    return Err(INVALID_PARAMS);
                }
                let id = text("provider")?;
                let spec = FLAGS_V1
                    .iter()
                    .copied()
                    .find(|name| name.strip_prefix("ext_") == Some(id.as_str()))
                    .map(flag_provider)
                    .filter(installed)
                    .ok_or(Error::new(
                        "TEAM_UNAVAILABLE",
                        "Unknown or unavailable provider",
                    ))?;
                Some(spec)
            } else {
                None
            };
            let verify = outputs.contains(&Output::Counter);
            if budget > (if mission { 7 } else { MAX_LAUNCHES })
                || (mission && prefer != 0)
                || prefer > 1
                || (prefer == 1 && !verify)
            {
                return Err(INVALID_PARAMS);
            }
            let mut serial_edge = false;
            let mut planned = None;
            if graph {
                if prefer != 0
                    || args.field("adaptive").is_ok()
                    || (op == "team.start"
                        && outputs.contains(&Output::Summary)
                        && args.field("min_alerts").is_err())
                {
                    return Err(INVALID_PARAMS);
                }
                let required = required_inputs(&outputs)?;
                let closure = plan::dependencies(text("graph")?.as_str(), &required)
                    .map_err(|_| Error::new("TEAM_GRAPH", "Invalid capability dependencies"))?;
                if let Some(i) = outputs.iter().position(|x| *x == Output::Counter) {
                    let j = outputs
                        .iter()
                        .position(|x| *x == Output::Summary)
                        .ok_or(STALE)?;
                    serial_edge = closure[i] & (1 << j) != 0 || closure[j] & (1 << i) != 0;
                }
                planned = Some(closure);
            }
            // Read again at launch. A preview never reserves resources.
            let (capacity, free) = domain_slots()?;
            let decision = plan::admit(outputs.len(), verify, prefer == 1, budget, free as usize);
            if op == "team.start" {
                if decision.launches == 0 {
                    return Err(Error::new(
                        "TEAM_CAPACITY",
                        "Insufficient domains or launch budget",
                    ));
                }
                if constrained && text("expected")?.as_str() != decision.mode {
                    return Err(STALE);
                }
            }
            if decision.mode == "reduced" {
                outputs.retain(|o| *o != Output::Counter);
            }
            if matches!(op, "team.admit" | "team.graph") && decision.launches == 0 {
                outputs.clear();
            }
            let cross_check = outputs.contains(&Output::Counter);
            let retry_allowed = if mission {
                budget == 7
                    && !outputs.is_empty()
                    && FLAGS_V1.contains(&"ext_tally")
                    && installed(&flag_provider("ext_tally"))
            } else {
                !cross_check && outputs.contains(&Output::Summary) && outputs.len() < budget
            };
            let substitute = !mission && dynamic && retry_allowed;
            if matches!(op, "team.plan" | "team.admit" | "team.graph") {
                body.write_char('{').map_err(|_| BUSY)?;
                if graph {
                    write!(
                        body,
                        r#""graph":"{}","serial_edge":{},"#,
                        text("graph")?.as_str(),
                        serial_edge
                    )
                    .map_err(|_| BUSY)?;
                }
                if matches!(op, "team.admit" | "team.graph") {
                    write!(body, r#""mode":"{}","capacity":{},"free":{},"peak":{},"budget":{},"planned":{},"#,
                        decision.mode, capacity, free, decision.peak, budget, decision.launches).map_err(|_|BUSY)?;
                }
                if let Some(spec) = summary_provider {
                    write!(body, r#""provider":"{}","#, spec.program).map_err(|_| BUSY)?;
                }
                body.write_str(r#""roles":["#).map_err(|_| BUSY)?;
                for (i, &output) in outputs.iter().enumerate() {
                    if i != 0 {
                        body.write_char(',').map_err(|_| BUSY)?;
                    }
                    quote(producer(output).ok_or(INVALID_PARAMS)?.role, body).map_err(|_| BUSY)?;
                }
                write!(
                    body,
                    r#"],"fallback":{}}}"#,
                    if mission && retry_allowed {
                        "\"ext_tally\""
                    } else if substitute {
                        "\"counter\""
                    } else {
                        "null"
                    }
                )
                .map_err(|_| BUSY)?;
                return Ok(());
            }
            if slot.as_ref().is_some_and(|t| !t.done()) {
                return Err(Error::new("TEAM_BUSY", "Team still active"));
            }
            let target = if bound {
                if !outputs.contains(&Output::Report) {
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
            let adaptive = args.field("adaptive").is_ok();
            if adaptive
                && (!matches!(args.number("adaptive")?, 1 | 2)
                    || verify
                    || args.field("min_alerts").is_err())
            {
                return Err(INVALID_PARAMS);
            }
            let revision = if args.field("min_alerts").is_ok() {
                let min_alerts = args.number("min_alerts")? as usize;
                if !constrained
                    || !outputs.contains(&Output::Summary)
                    || min_alerts > LIMIT
                    || (min_alerts > 0 && !outputs.contains(&Output::Report))
                {
                    return Err(INVALID_PARAMS);
                }
                Some(Revision {
                    serial_edge,
                    min_alerts,
                    alerts: 0,
                    phase: "audit",
                    free: 0,
                    waited: false,
                    replan: adaptive.then_some(Replan {
                        round: u8::from(adaptive && args.number("adaptive")? == 2),
                        free: 0,
                        can_verify: false,
                        choice: "pending",
                    }),
                })
            } else {
                None
            };
            let parents = match planned {
                Some(p) => p,
                None => required_inputs(&outputs)?,
            };
            let t = slot.insert(Self {
                mission,
                summary_provider,
                dag: Some(plan::Dag {
                    nodes: outputs.clone(),
                    parents,
                }),
                checklist,
                revision,
                target,
                cross_check,
                substitute,
                retry_allowed,
                launch_limit: budget,
                deadline: get_time() + DEADLINE,
                ..Default::default()
            });
            for output in outputs {
                let spec = producer(output).ok_or(INVALID_PARAMS)?;
                if spec.output == Output::Counter {
                    continue;
                }
                if spec.output == Output::Report {
                    t.writer = Some(spec);
                    continue;
                }
                if matches!(spec.output, Output::Summary | Output::Queue) {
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
            "team.resume" | "team.replan" => {
                let adaptive = op == "team.replan";
                if adaptive {
                    let round = t
                        .revision
                        .as_ref()
                        .and_then(|r| r.replan.as_ref())
                        .ok_or(STALE)?
                        .round;
                    if round == 0 {
                        args.only(&["boot_id", "team", "message_id", "choice"])?;
                    } else {
                        args.only(&["boot_id", "team", "message_id", "choice", "round"])?;
                        if args.positive("round")? != round as u64 {
                            return Err(STALE);
                        }
                    }
                } else {
                    args.only(&["boot_id", "team", "message_id"])?;
                }
                let r = t.revision.as_mut().ok_or(STALE)?;
                if adaptive != r.replan.is_some()
                    || r.phase != "checkpoint"
                    || t.cancelled
                    || t.failure.is_some()
                    || t.message_id != Some(args.positive("message_id")?)
                    || get_time() >= t.deadline
                {
                    return Err(STALE);
                }
                if let Some(offer) = &mut r.replan {
                    offer.choice = match text("choice")?.as_str() {
                        "count" => "count",
                        "verify" if offer.can_verify => {
                            let dag = t.dag.as_mut().ok_or(STALE)?;
                            let spec = producer(Output::Counter).filter(installed).ok_or(STALE)?;
                            dag.extend_checked(spec.output, required_inputs)?;
                            t.cross_check = true;
                            t.retry_allowed = false;
                            t.substitute = false;
                            "verify"
                        }
                        "verify" => {
                            return Err(Error::new(
                                "TEAM_BUDGET",
                                "No launch reserved for verification",
                            ));
                        }
                        _ => return Err(INVALID_PARAMS),
                    };
                }
                r.phase = "waiting";
            }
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
                    // NUL cannot occur in an approved term.
                    if t.checklist {
                        payload.push(0);
                    }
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
            // Keep the seven-member response within the original Body limit.
            if t.mission {
                write!(
                    body,
                    r#"{}["{}","{}",{},{},{},{},{},{pending},{},{}]"#,
                    if i == 0 { "" } else { "," },
                    m.spec.role,
                    m.spec.program,
                    m.peer.send_cap != 0,
                    m.peer.pid,
                    m.peer.instance,
                    m.domain,
                    m.generation,
                    m.released,
                    m.code
                        .map(|c| alloc::format!("{c}"))
                        .as_deref()
                        .unwrap_or("null")
                )
                .map_err(|_| BUSY)?;
                continue;
            }
            write!(body,r#"{}{{"role":"{}","program":"{}","registered":{},"pid":{},"instance":{},"domain_id":{},"generation":{},"requested":{pending},"released":{},"exit_code":{}}}"#,if i==0{""}else{","},m.spec.role,m.spec.program,m.peer.send_cap != 0,m.peer.pid,m.peer.instance,m.domain,m.generation,m.released,m.code.map(|c|alloc::format!("{c}")).as_deref().unwrap_or("null")).map_err(|_|BUSY)?;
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
        if let Some((request, decision)) = t.delegation {
            write!(
                body,
                r#","delegation":{{"request":{request},"sender":{},"decision":"{decision}"}}"#,
                t.members[2].peer.instance
            )
            .map_err(|_| BUSY)?;
        }
        if let Some(queue) = t.queue.as_ref().filter(|_| state == "completed") {
            write!(body, r#","queue":{:?}"#, queue).map_err(|_| BUSY)?;
        }
        if let Some(r) = t.revision.as_ref().filter(|r| r.phase != "audit") {
            write!(body,r#","revision":{{"phase":"{}","free":{},"waited":{},"alerts":{},"min_alerts":{},"skip_writer":{}}}"#,
                r.phase, r.free, r.waited, r.alerts, r.min_alerts, r.skip_writer()).map_err(|_|BUSY)?;
        }
        if let Some(offer) = t
            .revision
            .as_ref()
            .filter(|r| r.phase != "audit")
            .and_then(|r| r.replan.as_ref())
        {
            let unknown = t.hits.iter().filter(|h| h.verdict == "unknown").count();
            write!(
                body,
                r#","replan":{{"free":{},"can_verify":{},"choice":"{}","matches":{},"unknown":{}"#,
                offer.free,
                offer.can_verify,
                offer.choice,
                t.hits.len(),
                unknown
            )
            .map_err(|_| BUSY)?;
            if offer.round > 0 {
                write!(body, r#","round":{}"#, offer.round).map_err(|_| BUSY)?;
            }
            body.write_str("}").map_err(|_| BUSY)?;
        }
        if t.checklist {
            body.write_str(r#","profile":"checklist""#)
                .map_err(|_| BUSY)?;
        }
        if let Some([alert, ready, unknown]) = t.totals.filter(|_| state == "completed") {
            if t.checklist {
                write!(
                    body,
                    r#","summary":{{"pending":{alert},"done":{ready},"unknown":{unknown}}}"#
                )
                .map_err(|_| BUSY)?;
            } else {
                write!(
                    body,
                    r#","summary":{{"alert":{alert},"ready":{ready},"unknown":{unknown}}}"#
                )
                .map_err(|_| BUSY)?;
            }
        }
        if t.cross_check && state == "completed" {
            body.write_str(r#","verified":true"#).map_err(|_| BUSY)?;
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
