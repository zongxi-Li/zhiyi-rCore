#![no_std]
#![no_main]
extern crate alloc;

#[path = "../bridge/json.rs"]
mod json;
#[path = "../bridge/methods.rs"]
mod methods;

use core::{fmt::Write, str};
use json::{Document, Json, Kind, Text, quote};
use methods::{Body, Error, FileWatch, GuestTerminal, INVALID_PARAMS, Method};
use user_lib::{read, waitpid_nb, write};

const PREFIX: &str = "@@AOB/1 ";
const FRAME_MAX: usize = 4096;
const CACHE_SIZE: usize = 8;
const INVALID: Error = Error::new("INVALID_REQUEST", "Invalid JSON or request envelope");
const VERSION: Error = Error::new("PROTOCOL_VERSION_MISMATCH", "Expected AOB RPC version 1");
const TOO_LARGE: Error = Error::new("FRAME_TOO_LARGE", "Frame exceeds 4096 bytes");
const NO_SESSION: Error = Error::new(
    "INVALID_REQUEST",
    "Start or resume this session with system.hello",
);
const CONFLICT: Error = Error::new(
    "DUPLICATE_ID_CONFLICT",
    "ID or idempotency key has a different request",
);
const UNKNOWN: Error = Error::new(
    "OUTCOME_UNKNOWN",
    "Prior result unavailable; reconcile before retrying",
);

type Id = Text<384>;
type Session = Text<256>;

struct Framer {
    bytes: [u8; FRAME_MAX],
    len: usize,
    oversized: bool,
}

enum Frame<'a> {
    Line(&'a [u8]),
    Oversized,
}

impl Framer {
    const fn new() -> Self {
        Self {
            bytes: [0; FRAME_MAX],
            len: 0,
            oversized: false,
        }
    }

    fn push(&mut self, byte: u8) -> Option<Frame<'_>> {
        if byte != b'\n' {
            if self.len == FRAME_MAX {
                self.oversized = true;
            } else {
                self.bytes[self.len] = byte;
                self.len += 1;
            }
            return None;
        }
        let len = core::mem::take(&mut self.len);
        let oversized = core::mem::take(&mut self.oversized);
        let payload = self.bytes[..len].strip_prefix(PREFIX.as_bytes())?;
        if oversized {
            Some(Frame::Oversized)
        } else {
            Some(Frame::Line(payload))
        }
    }
}

struct Request<'a> {
    id: Id,
    session: Session,
    name: Id,
    key: Id,
    params: &'a str,
    method: Result<Method<'a>, Error>,
}

impl<'a> Request<'a> {
    #[inline(never)]
    fn parse(json: Json<'a>, id: Id) -> Result<Self, Error> {
        if !json.allows(
            0,
            &[
                "v",
                "kind",
                "id",
                "session_id",
                "method",
                "params",
                "idempotency_key",
            ],
        ) {
            return Err(INVALID);
        }
        let version = json
            .field(0, "v")
            .and_then(|node| json.uint(node))
            .ok_or(INVALID)?;
        if version != 1 {
            return Err(VERSION);
        }
        let kind: Text<28> = json
            .field(0, "kind")
            .and_then(|node| json.text(node, 7))
            .ok_or(INVALID)?;
        if kind.as_str() != "request" {
            return Err(INVALID);
        }
        let session = json
            .field(0, "session_id")
            .and_then(|node| json.text(node, 64))
            .ok_or(INVALID)?;
        let name: Id = json
            .field(0, "method")
            .and_then(|node| json.text(node, 96))
            .ok_or(INVALID)?;
        let params = json
            .field(0, "params")
            .filter(|&node| json.kind(node) == Kind::Object)
            .ok_or(INVALID)?;
        let key = match json.field(0, "idempotency_key") {
            Some(node) => json.text(node, 96).ok_or(INVALID)?,
            None => Id::new(),
        };
        let method = Method::parse(name.as_str(), json, params);
        Ok(Self {
            id,
            session,
            name,
            key,
            params: json.raw(params),
            method,
        })
    }

    fn hello(&self) -> bool {
        matches!(self.method, Ok(Method::Hello))
    }

    fn modifies(&self) -> bool {
        self.method.as_ref().is_ok_and(Method::modifies)
    }
}

struct Entry {
    id: Id,
    session: Session,
    name: Id,
    key: Id,
    params: Text<FRAME_MAX>,
    body: Body,
    outcome: Result<(), Error>,
    mutation: bool,
}

impl Entry {
    const EMPTY: Self = Self {
        id: Id::new(),
        session: Session::new(),
        name: Id::new(),
        key: Id::new(),
        params: Text::new(),
        body: Text::new(),
        outcome: Ok(()),
        mutation: false,
    };

    fn same_body(&self, request: &Request<'_>) -> bool {
        self.name.as_str() == request.name.as_str() && self.params.as_str() == request.params
    }
}

/// Evicted outcomes are recognized for the lifetime of this boot. A collision
/// can only decline a request, never cause a mutation to be executed again.
struct History([u64; 512]);

impl History {
    const fn new() -> Self {
        Self([0; 512])
    }

    fn bits(scope: &str, value: &str) -> [usize; 3] {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in scope.bytes().chain([0xff]).chain(value.bytes()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        core::array::from_fn(|index| ((hash.rotate_right(index as u32 * 19)) as usize) & 32767)
    }

    fn insert(&mut self, scope: &str, value: &str) {
        for bit in Self::bits(scope, value) {
            self.0[bit / 64] |= 1 << (bit % 64);
        }
    }

    fn contains(&self, scope: &str, value: &str) -> bool {
        Self::bits(scope, value)
            .iter()
            .all(|&bit| self.0[bit / 64] & (1 << (bit % 64)) != 0)
    }
}

struct Cache {
    entries: [Entry; CACHE_SIZE],
    next: usize,
    ids: History,
    keys: History,
}

impl Cache {
    const fn new() -> Self {
        Self {
            entries: [const { Entry::EMPTY }; CACHE_SIZE],
            next: 0,
            ids: History::new(),
            keys: History::new(),
        }
    }

    fn lookup(&self, req: &Request<'_>) -> Result<Hit, Error> {
        let id = req.id.as_str();
        let session = req.session.as_str();
        if let Some(index) = self
            .entries
            .iter()
            .position(|e| e.id.as_str() == id && e.session.as_str() == session)
        {
            let entry = &self.entries[index];
            return if entry.same_body(req) && entry.key.as_str() == req.key.as_str() {
                Ok(Hit::Id(index))
            } else {
                Err(CONFLICT)
            };
        }
        if self.ids.contains(session, id) {
            return Err(UNKNOWN);
        }
        if req.modifies() {
            let key = req.key.as_str();
            if let Some(index) = self
                .entries
                .iter()
                .position(|e| e.mutation && e.key.as_str() == key)
            {
                let entry = &self.entries[index];
                if entry.session.as_str() != session {
                    return Err(UNKNOWN);
                }
                if !entry.same_body(req) {
                    return Err(CONFLICT);
                }
                return Ok(Hit::Key(index));
            }
            if self.keys.contains("", key) {
                return Err(UNKNOWN);
            }
        }
        Ok(Hit::Miss)
    }

    #[inline(never)]
    fn reserve(&mut self, req: &Request<'_>) -> usize {
        let entry = &mut self.entries[self.next];
        if !entry.id.as_str().is_empty() {
            self.ids.insert(entry.session.as_str(), entry.id.as_str());
            if entry.mutation {
                self.keys.insert("", entry.key.as_str());
            }
        }
        entry.id = req.id;
        entry.session = req.session;
        entry.name = req.name;
        entry.key = req.key;
        entry.mutation = req.modifies();
        entry.params.clear();
        // The parameters are a slice of the validated frame and fit by construction.
        let _ = entry.params.write_str(req.params);
        let slot = self.next;
        self.next = (slot + 1) % CACHE_SIZE;
        slot
    }
}

enum Hit {
    Id(usize),
    Key(usize),
    Miss,
}

struct Bridge {
    session: Session,
    binding: Session,
    seq: u64,
    cache: Cache,
    terminal: Option<GuestTerminal>,
    shell: Option<GuestTerminal>,
    team: Option<methods::team::Team>,
    patrol: Option<methods::patrol::Patrol>,
    job: Option<methods::inference::Job>,
    watch: Option<FileWatch>,
    wire: Text<{ FRAME_MAX + 1 }>,
}

impl Bridge {
    const fn new() -> Self {
        Self {
            session: Session::new(),
            binding: Session::new(),
            seq: 0,
            cache: Cache::new(),
            terminal: None,
            shell: None,
            job: None,
            team: None,
            patrol: None,
            watch: None,
            wire: Text::new(),
        }
    }

    #[inline(never)]
    fn sample(&mut self, id: &str, boot_id: &str) {
        let mut body = Body::new();
        let result = methods::lab(boot_id, &mut body, 0, None);
        respond(&mut self.wire, id, result, body.as_str());
    }

    fn reject(&mut self, id: &str, error: Error) {
        respond(&mut self.wire, id, Err(error), "");
    }

    fn event(&mut self, event: &str, error: Option<Error>, recorded: Option<&str>) {
        if self.session.as_str().is_empty() {
            return;
        }
        let Some(seq) = self.seq.checked_add(1) else {
            return;
        };
        self.seq = seq;
        self.wire.clear();
        let formed = (|| {
            write!(self.wire, r#"{PREFIX}{{"v":1,"kind":"event","session_id":"#)?;
            quote(self.session.as_str(), &mut self.wire)?;
            write!(self.wire, r#","seq":{seq},"event":"#)?;
            quote(event, &mut self.wire)?;
            self.wire.write_str(r#","data":"#)?;
            match error {
                Some(error) => write_error(&mut self.wire, error)?,
                None => match recorded {
                    Some(id) => {
                        self.wire.write_str(r#"{"request_id":"#)?;
                        quote(id, &mut self.wire)?;
                        self.wire.write_char('}')?;
                    }
                    None => self.wire.write_str("{}")?,
                },
            }
            self.wire.write_str("}\n")
        })();
        if formed.is_ok() {
            send(&self.wire);
        }
    }

    #[inline(never)]
    fn receive(&mut self, json: Json<'_>, boot_id: &str) {
        let Some(id) = json
            .field(0, "id")
            .and_then(|node| json.text::<384>(node, 96))
        else {
            self.event("bridge.error", Some(INVALID), None);
            return;
        };
        // Borrow the parsed request in place. Moving it into a second local
        // keeps another full request on the 8 KiB stack during team dispatch.
        match &Request::parse(json, id) {
            Ok(request) => self.handle_request(request, boot_id),
            Err(error) => self.reject(id.as_str(), *error),
        }
    }

    // Keep the decoder and dispatcher temporaries in separate stack frames.
    #[inline(never)]
    fn handle_request(&mut self, request: &Request<'_>, boot_id: &str) {
        let id = request.id.as_str();
        if !request.hello() && self.session.as_str() != request.session.as_str() {
            self.reject(id, NO_SESSION);
            return;
        }
        let binding = matches!(request.method, Ok(Method::Bind));
        let needs_binding = request.method.as_ref().is_ok_and(|m| m.needs_binding());
        let public = matches!(
            request.method,
            Ok(Method::Hello | Method::Ping | Method::Capabilities | Method::ToolList(_))
        );
        if !public
            && !self.binding.as_str().is_empty()
            && self.binding.as_str() != request.session.as_str()
        {
            self.reject(
                id,
                Error::new("NOT_AUTHORIZED", "Session is not bound to the Agent"),
            );
            return;
        }
        if (needs_binding || binding && !self.binding.as_str().is_empty())
            && self.binding.as_str() != request.session.as_str()
        {
            self.reject(
                id,
                Error::new("NOT_AUTHORIZED", "Session is not bound to the Agent"),
            );
            return;
        }
        if request.modifies() && request.key.as_str().is_empty() {
            self.reject(id, INVALID_PARAMS);
            return;
        }
        // Volatile telemetry never evicts cached mutations or fills the boot history filter.
        if matches!(request.method, Ok(Method::LabSample)) {
            self.sample(id, boot_id);
            return;
        }
        let index = match self.cache.lookup(request) {
            Ok(Hit::Id(index)) => index,
            Ok(Hit::Key(source)) => {
                let index = self.cache.reserve(request);
                if index != source {
                    self.cache.entries[index].body = self.cache.entries[source].body;
                    self.cache.entries[index].outcome = self.cache.entries[source].outcome;
                }
                index
            }
            Ok(Hit::Miss) => {
                let index = self.cache.reserve(request);
                let entry = &mut self.cache.entries[index];
                entry.body.clear();
                entry.outcome = request
                    .method
                    .as_ref()
                    .map_err(|&error| error)
                    .and_then(|method| method.invoke(boot_id, &mut entry.body, &mut self.terminal, &mut self.shell, &mut self.watch, &mut self.job, &mut self.team, &mut self.patrol));
                index
            }
            Err(error) => {
                self.reject(id, error);
                return;
            }
        };
        if request.modifies() {
            // Receipt precedes the response and is sent only after the result is cached.
            self.event("request.recorded", None, Some(id));
        }
        let entry = &self.cache.entries[index];
        let ready = request.hello() && entry.outcome.is_ok();
        if binding && entry.outcome.is_ok() {
            self.binding = request.session;
        }
        if ready {
            self.session = request.session;
        }
        respond(&mut self.wire, id, entry.outcome, entry.body.as_str());
        if ready {
            self.event("bridge.ready", None, None);
        }
    }
}

fn respond(wire: &mut Text<{ FRAME_MAX + 1 }>, id: &str, outcome: Result<(), Error>, body: &str) {
    wire.clear();
    let formed = (|| {
        write!(wire, r#"{PREFIX}{{"v":1,"kind":"response","id":"#)?;
        quote(id, wire)?;
        match outcome {
            Ok(()) => write!(wire, r#","ok":true,"result":{body}"#)?,
            Err(error) => {
                wire.write_str(r#","ok":false,"error":"#)?;
                write_error(wire, error)?;
            }
        }
        wire.write_str("}\n")
    })();
    if formed.is_ok() {
        send(wire);
    }
}

fn send(wire: &Text<{ FRAME_MAX + 1 }>) {
    let mut remaining = wire.as_str().as_bytes();
    while !remaining.is_empty() {
        let sent = write(1, remaining);
        if sent <= 0 || sent as usize > remaining.len() {
            break;
        }
        remaining = &remaining[sent as usize..];
    }
}

fn write_error(output: &mut impl Write, error: Error) -> core::fmt::Result {
    output.write_str(r#"{"code":"#)?;
    quote(error.code, output)?;
    output.write_str(r#","message":"#)?;
    quote(error.message, output)?;
    write!(output, r#","retryable":{},"errno":"#, error.retryable)?;
    match error.errno {
        Some(errno) => write!(output, "{errno}")?,
        None => output.write_str("null")?,
    }
    output.write_char('}')
}

struct Runtime {
    framer: Framer,
    doc: Document,
    bridge: Bridge,
}

static mut RUNTIME: Runtime = Runtime {
    framer: Framer::new(),
    doc: Document::new(),
    bridge: Bridge::new(),
};

#[unsafe(no_mangle)]
fn main(_argc: usize, args: &[&str]) -> i32 {
    let Some(boot_id) = args
        .first()
        .filter(|id| id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()))
    else {
        return 2;
    };
    // The bridge has one thread and its program image is never shared with a child.
    let Runtime {
        framer,
        doc,
        bridge,
    } = unsafe { &mut *core::ptr::addr_of_mut!(RUNTIME) };
    let mut byte = [0];
    while read(0, &mut byte) == 1 {
        if let Some(frame) = framer.push(byte[0]) {
            // Parse nested JSON before building the larger request/dispatch stack frames.
            match frame {
                Frame::Line(bytes) => match str::from_utf8(bytes)
                    .map_err(|_| ())
                    .and_then(|line| doc.parse(line))
                {
                    Ok(json) => bridge.receive(json, boot_id),
                    Err(()) => bridge.event("bridge.error", Some(INVALID), None),
                },
                Frame::Oversized => bridge.event("bridge.error", Some(TOO_LARGE), None),
            }
            // Reap completed children without blocking the RPC loop.
            let mut code = 0;
            loop {
                let pid = waitpid_nb(usize::MAX, &mut code);
                if pid < 0 {
                    break;
                }
                if let Some(shell) = bridge.shell.as_mut() {
                    shell.observe_exit(pid as usize, code);
                }
                if let Some(patrol) = bridge.patrol.as_mut() { patrol.observe_exit(pid as usize); }
                if let Some(team) = bridge.team.as_mut() { team.observe_exit(pid as usize, code); }
                if let Some(job) = bridge.job.as_mut() {
                    job.observe_exit(pid as usize, code);
                }
                if let Some(watch) = bridge.watch.as_mut() {
                    watch.observe_exit(pid as usize, code);
                }
            }
            if let Some(patrol) = bridge.patrol.as_mut() { patrol.tick(); }
            if let Some(team) = bridge.team.as_mut() { team.tick(); }
        }
    }
    0
}
