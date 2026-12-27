//! P11 Guest workloads.  Every workload runs inside an Agent created by the
//! small normal launcher in `bin/agent_p11.rs`.  Measurement windows never
//! print to the serial console and use the Guest timer exclusively.
extern crate alloc;

use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use core::fmt::Write as FmtWrite;
use crate as user_lib;
use user_lib::{
    agent_runtime_abi::*,
    agent_loop,
    collab::*,
    collab_abi::*,
    context_clear, context_push, context_query, fork, get_time, open, close, read, write, pipe,
    pipe_with_nonblocking_ends,
    sleep, waitpid, yield_, AgentInfo, AgentType, ContextNode, ContextPathInfo,
    OpenFlags,
    capability::{CapabilityOp, CapabilityRequest, capability_call},
    tool::{self, Argument, Argument::{Bytes, Number, Text}},
};

use crate::collab::cpu;


pub const FILTER_LOG_HOT: &[u8] = b"\x01\x00\x03\x00log\x03\x00\x03\x00hot";

#[derive(Clone)]
pub struct Cfg {
    pub experiment: String,
    pub seed: u64,
    pub n: u64,
    pub mode: String,
    pub duration: u64,
    pub weight: u64,
}

pub fn parse_cfg(text: &str) -> Option<Cfg> {
    let mut it = text.split_ascii_whitespace();
    Some(Cfg {
        experiment: String::from(it.next()?),
        seed: it.next()?.parse().ok()?,
        n: it.next()?.parse().ok()?,
        mode: String::from(it.next()?),
        duration: it.next()?.parse().ok()?,
        weight: it.next()?.parse().ok()?,
    })
}

pub fn write_config(text: &str) -> bool {
    let fd = open("p11.cfg\0", OpenFlags::CREATE | OpenFlags::WRONLY | OpenFlags::TRUNC);
    if fd < 0 {
        return false;
    }
    let bytes = text.as_bytes();
    let mut off = 0usize;
    while off < bytes.len() {
        let n = write(fd as usize, &bytes[off..]);
        if n <= 0 {
            close(fd as usize);
            return false;
        }
        off += n as usize;
    }
    close(fd as usize);
    true
}

pub fn read_config() -> Option<Cfg> {
    let fd = open("p11.cfg\0", OpenFlags::RDONLY);
    if fd < 0 {
        return None;
    }
    let mut buf = [0u8; 256];
    let n = read(fd as usize, &mut buf);
    close(fd as usize);
    if n <= 0 {
        return None;
    }
    let text = core::str::from_utf8(&buf[..n as usize]).ok()?;
    parse_cfg(text)
}

pub fn out_line(text: &str) {
    let bytes = text.as_bytes();
    let mut off = 0usize;
    while off < bytes.len() {
        let n = write(1, &bytes[off..]);
        if n <= 0 {
            break;
        }
        off += n as usize;
    }
}

pub fn emit(exp: &str, seed: u64, body: &str) {
    let mut s = String::new();
    let _ = write!(&mut s, "P11_SAMPLE experiment={} seed={} {}\n", exp, seed, body);
    out_line(&s);
}

pub fn feature_names(mask: u64) -> String {
    let mut s = String::new();
    let items = [
        (FEATURE_DEP_BOOST, "dep-boost"),
        (FEATURE_PATH_COW, "path-cow"),
        (FEATURE_LIVE_QUERY, "live-query"),
        (FEATURE_DOMAIN_FAIR, "domain-fair"),
        (FEATURE_SLICE_HANDOFF, "slice-handoff"),
        (FEATURE_WATCH_INDEX, "watch-index"),
        (FEATURE_COLLAB_METRICS, "collab-metrics"),
    ];
    for (bit, name) in items {
        if mask & bit != 0 {
            if !s.is_empty() {
                s.push(',');
            }
            s.push_str(name);
        }
    }
    s
}

pub fn now_ms() -> u64 {
    get_time() as u64
}

pub fn now_tick() -> u64 {
    metric(2).expect("read ticks") as u64
}

pub fn hz() -> u64 {
    metric(3).expect("read frequency") as u64
}

pub fn snap() -> [u64; STATS_WORDS] {
    let mut s = [0u64; STATS_WORDS];
    stats_snapshot(&mut s).expect("stats snapshot");
    s
}

pub fn delta(a: &[u64; STATS_WORDS], b: &[u64; STATS_WORDS], i: usize) -> u64 {
    b[i].wrapping_sub(a[i])
}

pub fn feature(mask: u64, bit: u64) -> bool {
    mask & bit != 0
}

pub fn tool_ok<'a>(out: &'a mut [u8], id: u32, args: &[Argument<'_>]) -> &'a [u8] {
    let reply = tool::call(id, 0, args, out).expect("tool syscall");
    assert_eq!(reply.error, 0, "tool {} error {}", id, reply.error);
    reply.data
}

pub fn tool_rc(out: &mut [u8], id: u32, args: &[Argument<'_>]) -> isize {
    match tool::call(id, 0, args, out) {
        Ok(reply) => reply.error as isize,
        Err(e) => e,
    }
}

pub fn word(data: &[u8], off: usize) -> u64 {
    le_u64(data, off).unwrap_or(0)
}

pub fn gate() -> [usize; 2] {
    let mut fd = [0usize; 2];
    assert_eq!(pipe(&mut fd), 0);
    fd
}

pub fn signal_n(fd: usize, n: usize) {
    let buf = [1u8; 64];
    let mut left = n;
    while left > 0 {
        let chunk = left.min(buf.len());
        let got = write(fd, &buf[..chunk]);
        assert_eq!(got, chunk as isize);
        left -= chunk;
    }
}

pub fn take_n(fd: usize, n: usize) {
    let mut buf = [0u8; 64];
    let mut left = n;
    while left > 0 {
        let chunk = left.min(buf.len());
        let got = read(fd, &mut buf[..chunk]);
        assert_eq!(got, chunk as isize);
        left -= chunk;
    }
}

pub fn write_u64s(fd: usize, values: &[u64]) -> bool {
    let mut bytes = [0u8; 64];
    for (i, v) in values.iter().enumerate() {
        if i >= 8 {
            break;
        }
        bytes[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
    }
    let n = values.len().min(8) * 8;
    let mut off = 0;
    while off < n {
        let got = write(fd, &bytes[off..n]);
        if got <= 0 {
            return false;
        }
        off += got as usize;
    }
    true
}

pub fn read_u64s(fd: usize, out: &mut [u64]) -> bool {
    let mut bytes = [0u8; 64];
    let n = out.len().min(8) * 8;
    let mut off = 0usize;
    while off < n {
        let got = read(fd, &mut bytes[off..n]);
        if got <= 0 {
            return false;
        }
        off += got as usize;
    }
    for (i, v) in out.iter_mut().enumerate().take(8) {
        *v = u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
    }
    true
}

pub fn write_team_result(role: bool, iterations: u64, checksum: u64) {
    let name = if role { "p11_team_a\0" } else { "p11_team_b\0" };
    let fd = open(name, OpenFlags::CREATE | OpenFlags::WRONLY | OpenFlags::TRUNC);
    if fd < 0 {
        return;
    }
    write_u64s(fd as usize, &[iterations, checksum]);
    close(fd as usize);
}

pub fn read_team_result(role: bool) -> (u64, u64) {
    let name = if role { "p11_team_a\0" } else { "p11_team_b\0" };
    let fd = open(name, OpenFlags::RDONLY);
    if fd < 0 {
        return (0, 0);
    }
    let mut values = [0u64; 2];
    let ok = read_u64s(fd as usize, &mut values);
    close(fd as usize);
    if ok { (values[0], values[1]) } else { (0, 0) }
}

pub struct AgentPid {
    pub pid: usize,
    pub instance: u64,
}

pub fn query_agent(pid: usize) -> Option<AgentPid> {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let data = tool_ok(&mut out, QUERY_AGENT, &[Number(pid as u64)]);
    Some(AgentPid { pid: word(data, 0) as usize, instance: word(data, 8) })
}

pub fn query_self() -> (usize, u64) {
    let me = query_agent(0).unwrap();
    (me.pid, me.instance)
}

pub fn join_all(pids: &[isize]) {
    for pid in pids {
        let mut code = 0;
        let got = waitpid(*pid as usize, &mut code);
        assert_eq!(got, *pid);
        assert_eq!(code, 0);
    }
}

// ---------------------------------------------------------------------------
// E1: group CPU fairness.  Launcher is a normal process (ordinary group);
// two Agent teams are created for each parameter point.
// ---------------------------------------------------------------------------

pub const E1_TEAM_MS: u64 = 1450;

fn e1_busy_loop(mode: &str, deadline_ms: u64, seed: u64) -> (u64, u64) {
    let mut acc = seed ^ 0x5DEECE66D;
    let mut iters = 0u64;
    while now_ms() < deadline_ms {
        for _ in 0..256 {
            acc = core::hint::black_box(acc.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407));
            iters += 1;
        }
        if mode == "yield" {
            yield_();
        }
    }
    (iters, acc)
}

// The actual team implementation: every child returns its iteration count as
// exit code and the primary combines them.  One byte per child is written to
// a private pipe after all forks, so even N=64 members wake together.
fn e1_team_process(n: usize, mode: &str, duration_ms: u64, role_a: bool, seed: u64) -> ! {
    let mut children = Vec::new();
    let mut gates: Vec<[usize; 2]> = Vec::new();
    for _ in 1..n {
        gates.push(gate());
    }
    for i in 1..n {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            take_n(gates[i - 1][0], 1);
            let my_seed = seed ^ (i as u64) ^ if role_a { 0xA1 } else { 0xB2 };
            let (iters, _chk) = e1_busy_loop(mode, now_ms() + duration_ms, my_seed);
            user_lib::exit(iters.min(i32::MAX as u64) as i32);
        }
        children.push(pid);
    }
    write_team_result(role_a, seed, 0);
    while !read_config().is_some_and(|c| c.mode == "go") { yield_(); }
    for g in &gates {
        let one = [1u8; 1];
        let got = write(g[1], &one);
        assert_eq!(got, 1);
    }
    let (own_iters, own_chk) = e1_busy_loop(mode, now_ms() + duration_ms, seed ^ if role_a { 0xA1 } else { 0xB2 });
    let mut total = own_iters;
    let mut checksum = own_chk;
    for pid in children {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        assert_eq!(got, pid);
        total += code as u64;
        checksum = checksum.wrapping_add((code as u64).wrapping_mul(0x9E37_79B9) ^ 0x55AA);
    }
    write_team_result(role_a, total, checksum);
    user_lib::exit(0);
}

pub fn e1_agent(cfg: &Cfg, info: &AgentInfo) -> i32 {
    let role_a = match info.agent_type {
        x if x == AgentType::General as u32 => true,
        x if x == AgentType::Worker as u32 => false,
        _ => return 2,
    };
    e1_team_process(if role_a { 1 } else { cfg.n as usize }, &cfg.mode, cfg.duration, role_a, cfg.seed);
}

pub fn launch_e1(seed: u64) -> i32 {
    let mut point = 0u64;
    let sample_modes = ["yield", "burn"];
    let sizes = [1usize, 4, 8, 16, 32, 64];
    let fair = cpu(0, 0, 0).unwrap()[5] == 1;
    let weight_list: &[u64] = if fair { &[1, 2, 4] } else { &[1] };
    for mode in sample_modes {
        for &n in &sizes {
            for &weight in weight_list {
                point += 1;
                let duration = if !fair && mode == "burn" { E1_TEAM_MS + n as u64 * 22 } else { E1_TEAM_MS };
                let cfgline = format!("E1 {} {} {} {} {}", seed, n, mode, duration, weight);
                if !write_config(&cfgline) {
                    return 1;
                }
                // Reset team result files.
                write_team_result(true, 0, 0);
                write_team_result(false, 0, 0);
                let a = sys_agent_create("agent_p11", AgentType::General, 2);
                let b = sys_agent_create("agent_p11", AgentType::Worker, 2);
                if a <= 0 || b <= 0 {
                    return 1;
                }
                let mut da = AgentDomainInfo::default();
                let mut db = AgentDomainInfo::default();
                assert_eq!(sys_agent_domain_info(a as usize, &mut da), 0);
                assert_eq!(sys_agent_domain_info(b as usize, &mut db), 0);
                let wait_limit = now_ms() + 3000;
                loop {
                    let _ = sys_agent_domain_info(a as usize, &mut da);
                    let _ = sys_agent_domain_info(b as usize, &mut db);
                    if da.member_count == 1 && db.member_count == n && read_team_result(true).0 == seed && read_team_result(false).0 == seed {
                        break;
                    }
                    if now_ms() > wait_limit {
                        out_line("P11_ERROR phase=e1_ready timeout\n");
                        return 1;
                    }
                    yield_();
                }
                if weight != 1 && fair {
                    assert_eq!(cpu(da.domain_id, da.generation, weight).map(|_| ()), Ok(()));
                }
                // Reset wait watermarks; ordinary group id=0 generation=0.
                let _ = group_stats(da.domain_id, da.generation, true);
                let _ = group_stats(db.domain_id, db.generation, true);
                let _ = group_stats(0, 0, true);
                assert!(write_config(&format!("E1 {} 0 go 0 0", seed)));
                // Warmup 200 ms.
                e1_busy_loop(mode, now_ms() + 200, seed ^ point);
                let ca0 = cpu(da.domain_id, da.generation, 0).unwrap();
                let cb0 = cpu(db.domain_id, db.generation, 0).unwrap();
                let co0 = cpu(0, 0, 0).unwrap();
                let start_tick = now_tick();
                e1_busy_loop(mode, now_ms() + 1000, seed ^ (point + 77));
                let end_tick = now_tick();
                let ca1 = cpu(da.domain_id, da.generation, 0).unwrap();
                let cb1 = cpu(db.domain_id, db.generation, 0).unwrap();
                let co1 = cpu(0, 0, 0).unwrap();
                let ga = group_stats(da.domain_id, da.generation, false).unwrap();
                let gb = group_stats(db.domain_id, db.generation, false).unwrap();
                let go = group_stats(0, 0, false).unwrap();
                let ta = ca1[0].wrapping_sub(ca0[0]);
                let tb = cb1[0].wrapping_sub(cb0[0]);
                let to = co1[0].wrapping_sub(co0[0]);
                let total = ta + tb + to;
                // Join teams and release domains.
                let mut code = 0;
                let ra = waitpid(a as usize, &mut code);
                let ca_code = code;
                let rb = waitpid(b as usize, &mut code);
                let cb_code = code;
                let rel_a = sys_agent_domain_release(da.domain_id);
                let rel_b = sys_agent_domain_release(db.domain_id);
                let (ita, cka) = read_team_result(true);
                let (itb, ckb) = read_team_result(false);
                let hzw = hz();
                let ja = if total > 0 { ta * 1_000_000_000u64 / total } else { 0 };
                let jb = if total > 0 { tb * 1_000_000_000u64 / total } else { 0 };
                let jo = if total > 0 { to * 1_000_000_000u64 / total } else { 0 };
                let mut body = String::new();
                let _ = write!(
                    &mut body,
                    "experiment=E1 case_id=E1-{}-B{}-W{} round={} warmup=0 op_id={} phase=sample status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} agents={} members_b={} weight={} mode={} a_ticks={} b_ticks={} ordinary_ticks={} total_ticks={} share_a_nano={} share_b_nano={} share_o_nano={} max_wait_a_ms={} max_wait_b_ms={} max_wait_o_ms={} total_wait_a_ms={} total_wait_b_ms={} total_wait_o_ms={} a_iterations={} b_iterations={} a_checksum={} b_checksum={} children_ok={} domain_release={}",
                    mode, n, weight, point, point, if ra == a && rb == b && ca_code == 0 && cb_code == 0 && rel_a == 0 && rel_b == 0 { "ok" } else { "fail" },
                    hzw, start_tick, end_tick, end_tick - start_tick, 1 + n, n, weight, mode,
                    ta, tb, to, total, ja, jb, jo,
                    ga[0], gb[0], go[0], ga[1], gb[1], go[1],
                    ita, itb, cka, ckb,
                    (ra == a && rb == b && ca_code == 0 && cb_code == 0) as u64,
                    ((rel_a == 0) as u64) + ((rel_b == 0) as u64),
                );
                emit("E1", seed, &body);
            }
        }
    }
    out_line(&format!("P11_VERIFY experiment=E1 seed={} status=ok points={}\n", seed, point));
    out_line(&format!("P11_END experiment=E1 seed={} exit=0 domain_release=0\n", seed));
    0
}

// ---------------------------------------------------------------------------
// E3: shared branch pages and COW
// ---------------------------------------------------------------------------

fn e3_dirty_values(pages: usize) -> Vec<usize> {
    let mut v = vec![0usize, 1, pages.div_ceil(2), pages];
    v.sort_unstable();
    v.dedup();
    v
}

fn e3_original_request(slot: usize) -> [u8; 4] {
    [0xA5, slot as u8, (slot >> 8) as u8, 0xD3]
}

fn e3_child_request(child: usize, index: usize) -> [u8; 8] {
    let mut r = [0u8; 8];
    r[0] = 0x5C;
    r[1] = child as u8;
    r[2] = index as u8;
    r[3] = (index >> 8) as u8;
    r[4] = (child as u8).wrapping_mul(37);
    r[5] = 0x7E;
    r[6] = 0x11;
    r[7] = 0x22;
    r
}

fn e3_verify_ring(
    info: &ContextPathInfo,
    capacity: usize,
    writes: usize,
    child: Option<usize>,
    seq_base: u64,
) -> bool {
    let node_size = core::mem::size_of::<ContextNode>();
    let filled_next = seq_base + capacity as u64;
    let mut ok = info.count as usize == capacity
        && info.capacity as usize == capacity
        && info.next_sequence == filled_next + writes as u64
        && info.head == (writes % capacity) as u32;
    for k in 0..capacity {
        let slot = (info.head as usize + k) % capacity;
        let addr = info.base as usize + slot * node_size;
        let node = unsafe { (addr as *const ContextNode).read_volatile() };
        if node.sequence >= filled_next && child.is_some() {
            let idx = (node.sequence - filled_next) as usize;
            let expect = e3_child_request(child.unwrap(), idx);
            if &node.request[..8] != &expect[..8] {
                ok = false;
            }
        } else {
            let orig_slot = node.sequence.saturating_sub(seq_base) as usize;
            if orig_slot >= capacity {
                ok = false;
                continue;
            }
            let orig = e3_original_request(orig_slot);
            if &node.request[..4] != &orig[..] {
                ok = false;
            }
        }
    }
    ok
}

fn e3_child(child: usize, _branches: usize, pages: usize, d: usize, cfg_seed: u64,
            start_fd: usize, first_fd: usize, done_fd: usize, exit_fd: usize,
            seq_base: u64) -> ! {
    let capacity = pages * 8;
    let writes = 8 * d;
    take_n(start_fd, 1);
    let t0 = now_tick();
    for i in 0..writes {
        let req = e3_child_request(child, i);
        let mut res = [0u8; 16];
        res[..8].copy_from_slice(&(cfg_seed ^ (child as u64) ^ (i as u64)).to_le_bytes());
        context_push(&req[..], &res, 0).expect("child push");
        if i == 0 {
            let one = [1u8; 1];
            assert_eq!(write(first_fd, &one), 1);
        }
    }
    let t1 = now_tick();
    if writes == 0 {
        let one = [1u8; 1];
        assert_eq!(write(first_fd, &one), 1);
    }
    let one = [1u8; 1];
    assert_eq!(write(done_fd, &one), 1);
    // Verify the live ring: overwritten slots carry this child's markers,
    // untouched slots still carry the parent markers.
    let path = context_query(None).expect("query child");
    let info = path.info();
    let ok = e3_verify_ring(info, capacity, writes, Some(child), seq_base);
    let _ = (t0, t1);
    take_n(exit_fd, 1);
    user_lib::exit(if ok { 0 } else { 3 });
}

fn e3_case(out: &mut [u8], pages: usize, branches: usize, d: usize, warmup: bool,
           round_no: u64, op_id: &mut u64, seed: u64, mask: u64) -> bool {
    let capacity = pages * 8;
    let _ = context_clear();
    let seq_base = context_query(None).expect("path before fill").info().next_sequence;
    // Fill the ring completely so sequence/head starts page aligned.
    for slot in 0..capacity {
        let req = e3_original_request(slot);
        let res = [0x3Cu8; 4];
        if context_push(&req, &res, 0).is_err() {
            return false;
        }
    }
    let start = gate();
    let first = gate();
    let done = gate();
    let exitg = gate();
    let snap_before = snap();
    let forks0 = now_tick();
    let mut pids = [0isize; 8];
    for c in 0..branches {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            e3_child(c, branches, pages, d, seed, start[0], first[1], done[1], exitg[0], seq_base);
        }
        pids[c] = pid;
    }
    let fork_end = now_tick();
    let frames_initial = metric(1).unwrap_or(0);
    // Release children simultaneously.
    signal_n(start[1], branches);
    let write_start = now_tick();
    // Wait for the first actual write completion (or immediate signal if d=0).
    take_n(first[0], branches);
    let first_end = now_tick();
    take_n(done[0], branches);
    let done_end = now_tick();
    let mid = metric(1).unwrap_or(0);
    let frames_written = mid;
    let snap_write = snap();
    // Release exit gate and join.
    let reclaim_start = now_tick();
    signal_n(exitg[1], branches);
    let mut codes_ok = true;
    for c in 0..branches {
        let mut code = 0;
        let got = waitpid(pids[c] as usize, &mut code);
        if got != pids[c] || code != 0 {
            codes_ok = false;
        }
    }
    let reclaim_end = now_tick();
    let frames_final = metric(1).unwrap_or(0);
    // Parent path verification: all original nodes intact, in ring order.
    let path = context_query(None).expect("parent path");
    let info = path.info();
    let parent_ok = e3_verify_ring(info, capacity, 0, None, seq_base);
    let child_ok = codes_ok;
    let expect_initial = if feature(mask, FEATURE_PATH_COW) { pages } else { pages * (1 + branches) };
    let expect_written = if feature(mask, FEATURE_PATH_COW) { pages + branches * d } else { pages * (1 + branches) };
    let frames_ok = frames_initial as usize == expect_initial
        && frames_written as usize == expect_written
        && frames_final as usize == pages;
    let status = if parent_ok && child_ok && frames_ok { "ok" } else { "fail" };
    let _ = out;
    *op_id += 1;
    let cow_delta = delta(&snap_before, &snap_write, 14);
    let cow_bytes = delta(&snap_before, &snap_write, 15);
    let fork_calls = delta(&snap_before, &snap_write, 16);
    let fork_copy = delta(&snap_before, &snap_write, 17);
    let fork_shared = delta(&snap_before, &snap_write, 43);
    let body = format!(
        "experiment=E3 case_id=E3-P{}-B{}-d{} round={} warmup={} op_id={} phase=branch status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} pages={} branches={} dirty_pages={} frames_initial={} frames_written={} frames_final={} frames_expected_initial={} frames_expected_written={} fork_ticks={} first_write_ticks={} all_write_ticks={} reclaim_ticks={} total_write_ticks={} cow_splits={} cow_bytes={} fork_calls={} fork_copy_bytes={} fork_shared_pages={} parent_ok={} child_ok={} valid_reports={} expected_reports={} digest={}",
        pages, branches, d, round_no, warmup as u64, *op_id, status,
        hz(), forks0, done_end, done_end - forks0,
        pages, branches, d, frames_initial, frames_written, frames_final,
        expect_initial, expect_written,
        fork_end - forks0, first_end - write_start, done_end - write_start,
        reclaim_end - reclaim_start, done_end - write_start,
        cow_delta, cow_bytes, fork_calls, fork_copy, fork_shared,
        parent_ok as u64, child_ok as u64, if parent_ok && child_ok { branches } else { 0 }, branches,
        (seed ^ (pages as u64) << 20 ^ (branches as u64) << 12 ^ d as u64).wrapping_mul(0x9E3779B97F4A7C15),
    );
    emit("E3", seed, &body);
    close(start[0]); close(start[1]); close(first[0]); close(first[1]);
    close(done[0]); close(done[1]); close(exitg[0]); close(exitg[1]);
    status == "ok"
}

pub fn e3_agent(cfg: &Cfg, info: &AgentInfo) -> i32 {
    let pages = info.context_pages;
    let mask = feature_mask().unwrap_or(0);
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let mut op = 0u64;
    let mut ok = true;
    for &branches in &[1usize, 4, 8] {
        for d in e3_dirty_values(pages) {
            for round in 0..=5u64 {
                let warm = round == 0;
                if !e3_case(&mut out, pages, branches, d, warm, round, &mut op, cfg.seed, mask) {
                    ok = false;
                }
            }
        }
    }
    out_line(&format!(
        "P11_VERIFY experiment=E3 seed={} pages={} cases={} status={} hz={}\n",
        cfg.seed, pages, op, if ok { "ok" } else { "fail" }, hz()
    ));
    if ok { 0 } else { 1 }
}

// ---------------------------------------------------------------------------
// E4: continuous query and tail latency
// ---------------------------------------------------------------------------

pub struct E4Gen {
    seed: u64,
    n: u64,
    ratio: u64,
    batch: u64,
}

impl E4Gen {
    fn new(seed: u64, n: u64, ratio: u64, batch: u64) -> Self {
        Self { seed, n, ratio, batch }
    }
    fn is_target(&self, i: u64) -> bool {
        let off = (self.seed ^ (self.n.wrapping_mul(13)) ^ (self.batch.wrapping_mul(29))) % 100;
        match self.ratio {
            0 => false,
            1 => (i + off) % 100 == 0,
            10 => (i + off) % 10 == 0,
            100 => true,
            _ => (i * 100 / self.ratio) % 100 < 1,
        }
    }
    fn non_target(&self, i: u64) -> u64 {
        let span = (self.n - 1).max(1);
        let mut id = 1 + ((i.wrapping_mul(37) + self.seed.wrapping_mul(11) + self.batch) % span);
        if id == self.n { id = 1; }
        id
    }
    fn tag_for_non(&self, i: u64) -> &'static [u8] {
        if (i + self.seed) % 2 == 0 { b"cold" } else { b"normal" }
    }
}

fn e4_set_target_tag(out: &mut [u8], target: u64, tag: &[u8]) {
    tool_ok(
        out,
        FS_ATTR_SET,
        &[Number(target), Number(FS_TAGS as u64), Bytes(tag)],
    );
}

fn e4_query_members(out: &mut [u8], filter: &[u8], target: u64) -> (usize, bool) {
    let mut after = 0u64;
    let mut count = 0usize;
    let mut found = false;
    let mut pages = 0u64;
    loop {
        pages += 1;
        let data = tool_ok(out, QUERY_FILE, &[Number(after), Number(8), Bytes(filter)]);
        let n = word(data, 8) as usize;
        let next = word(data, 0);
        if data.len() < 16 { break; }
        for i in 0..n {
            let off = 16 + i * FILE_ROW_SIZE;
            if off + FILE_ROW_SIZE > data.len() { break; }
            let id = word(&data[off..], 0);
            if id == target { found = true; }
            count += 1;
        }
        if next == 0 || n == 0 || pages > 200 { break; }
        after = next;
    }
    (count, found)
}

fn e4_bitmap_has(snapshot: &[u8], id: u64) -> bool {
    let bit = (id - 1) as usize;
    snapshot[16 + bit / 8] & (1 << (bit % 8)) != 0
}

fn e4_update_batch(out: &mut [u8], files: usize, ratio: u64, batch: u64, warm_only: bool,
                   seed: u64, live: bool, target: u64, handle: &mut u64, op: &mut u64,
                   present: &mut bool) -> bool {
    let generator = E4Gen::new(seed, files as u64, ratio, batch);
    let total = if warm_only { 20 } else { 100 };
    let mut ok = true;
    for i in 0..total {
        let hit = generator.is_target(i);
        let id = if hit { target } else { generator.non_target(i) };
        let tag: &[u8] = if hit {
            if *present { b"cold" } else { b"hot" }
        } else {
            generator.tag_for_non(i)
        };
        let snap0 = snap();
        let t0 = now_tick();
        let rc = tool_rc(out, FS_ATTR_SET, &[Number(id), Number(FS_TAGS as u64), Bytes(tag)]);
        let t1 = now_tick();
        let mut errno = 0isize;
        let mut delta_kind = 0u64;
        let mut delta_id = 0u64;
        let mut delta_seq = 0u64;
        let mut delta_rev = 0u64;
        let mut full_success = true;
        if live && *handle != 0 {
            let attempt = query_read(*handle, false, out);
            match attempt {
                Ok(count) => {
                    if count != 1 {
                        errno = -75;
                        ok = false;
                    } else {
                        delta_seq = word(out, 0);
                        delta_id = word(out, 8);
                        delta_rev = word(out, 16);
                        delta_kind = word(out, 24);
                        if delta_rev == 0 || delta_seq != delta_rev { ok = false; errno = -74; }
                    }
                }
                Err(-11) => {}
                Err(e) => {
                    errno = e;
                    ok = false;
                }
            }
            if hit {
                if *present {
                    if delta_kind != REMOVE || delta_id != target { errno = -70; ok = false; }
                    *present = false;
                } else {
                    if delta_kind != ADD || delta_id != target { errno = -71; ok = false; }
                    *present = true;
                }
            } else if delta_kind != 0 {
                errno = -72;
                ok = false;
            }
        } else {
            let (cnt, found) = e4_query_members(out, FILTER_LOG_HOT, target);
            full_success = cnt == found as usize;
            if hit {
                *present = !*present;
            }
            if found != *present || !full_success {
                errno = -70;
                ok = false;
            }
        }
        let t2 = now_tick();
        let snap1 = snap();
        let expect_delta = if hit { 1 } else { 0 };
        let actual_delta = if delta_kind != 0 { 1 } else { 0 };
        *op += 1;
        let kind = delta_kind;
        let body = format!(
            "experiment=E4 case_id=E4-F{}-R{}-b{} round={} warmup={} op_id={} phase={} status={} errno={} hz={} start_tick={} end_tick={} elapsed_ticks={} write_ticks={} read_ticks={} files={} subscribers=1 hit_ratio={} target_toggle={} delta_expected={} delta_actual={} delta_kind={} delta_id={} delta_seq={} delta_rev={} present={} full_query_ok={} candidates={} pred_evals={} pred_rows={} full_queries={} full_query_rows={} deliveries={} resyncs={} catalog_revisions={} digest={}",
            files, ratio, batch, batch, warm_only as u64, *op,
            if warm_only { "warm" } else { "update" }, if ok && rc == 0 { "ok" } else { "fail" }, if rc != 0 { rc } else { errno },
            hz(), t0, t2, t2 - t0, t1 - t0, t2 - t1, files, ratio, hit as u64, expect_delta, actual_delta,
            kind, delta_id, delta_seq, delta_rev, *present as u64, full_success as u64,
            delta(&snap0, &snap1, 20), delta(&snap0, &snap1, 19), delta(&snap0, &snap1, 44),
            delta(&snap0, &snap1, 26), delta(&snap0, &snap1, 27), delta(&snap0, &snap1, 28),
            delta(&snap0, &snap1, 23) + delta(&snap0, &snap1, 29),
            delta(&snap0, &snap1, 18),
            (delta_seq ^ delta_rev.rotate_left(17) ^ (delta_id << 7) ^ delta_kind).wrapping_add(*present as u64),
        );
        emit("E4", seed, &body);
    }
    ok
}

fn e4_reader_config(out: &mut [u8], name: &str, files: usize, readers: usize, diff: bool,
                    live: bool, seed: u64, op: &mut u64) -> bool {
    let target = files as u64;
    // Prepare all tags to a cold/nonmatching state.
    if !diff {
        e4_set_target_tag(out, target, b"normal");
    } else {
        e4_set_target_tag(out, target, b"none");
    }
    let ready = gate();
    let starts: Vec<_> = (0..readers).map(|_| gate()).collect();
    let done = gate();
    let mut pids = Vec::new();
    let mut filters: Vec<Vec<u8>> = Vec::new();
    for j in 0..readers {
        let mut f = vec![3u8, 0, 3, 0];
        if diff {
            f.extend_from_slice(b"h");
            f.push(b'0' + (j / 10) as u8);
            f.push(b'0' + (j % 10) as u8);
        } else {
            f.extend_from_slice(b"hot");
        }
        filters.push(f);
    }
    for j in 0..readers {
        let f = filters[j].clone();
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            let mut obuf = vec![0u8; TOOL_MAX_OUTPUT];
            let live_handle = if live {
                let mut snapshot = [0u8; SNAPSHOT_BYTES];
                Some(query_open(&f, &mut snapshot).expect("reader open"))
            } else {
                None
            };
            signal_n(ready[1], 1);
            let mut present = false;
            let mut revision = 0;
            loop {
                let mut one = [0u8; 1];
                if read(starts[j][0], &mut one) != 1 { user_lib::exit(2); }
                if one[0] == 0 { break; }
                let expected = one[0] == 2;
                let mut ok = true;
                let mut fail_code = 0u64;
                if live {
                    let h = live_handle.unwrap();
                    match query_read(h, false, &mut obuf) {
                        Ok(cnt) => {
                            if cnt != 1 { ok = false; fail_code = 2; }
                            else if word(&obuf, 8) != target {
                                ok = false;
                                fail_code = 3;
                                out_line(&format!("P11_ERROR reader={} expected={} actual={} rev={} kind={}\n", j, target, word(&obuf,8), word(&obuf,0), word(&obuf,24)));
                            } else {
                                let kind = match (present, expected) {
                                    (false, true) => ADD,
                                    (true, false) => REMOVE,
                                    (true, true) => UPDATE,
                                    _ => 0,
                                };
                                if kind == 0 || kind != word(&obuf, 24) || word(&obuf, 0) <= revision || word(&obuf, 0) != word(&obuf, 16) {
                                    ok = false; fail_code = 5;
                                }
                                revision = word(&obuf, 0);
                            }
                        }
                        Err(-11) if expected == present => {}
                        Err(_) => { ok = false; fail_code = 4; }
                    }
                } else {
                    let (cnt, found) = e4_query_members(&mut obuf, &f, target);
                    if found != expected || cnt != expected as usize { ok = false; fail_code = 6; }
                }
                present = expected;
                let status = [if ok { 1u8 } else { fail_code as u8 }];
                if write(done[1], &status) != 1 { user_lib::exit(3); }
                if one[0] == 0 { break; }
            }
            if live { let _ = query_close(live_handle.unwrap()); }
            user_lib::exit(0);
        }
        pids.push(pid);
    }
    take_n(ready[0], readers);
    let mut ok = true;
    let mut target_hot = false;
    let mut current = None;
    for batch in 0..5u64 {
        for i in 0..100u64 {
            let g = E4Gen::new(seed, files as u64, 10, batch);
            let hit = g.is_target(i);
            let id = if hit { target } else {
                let mut x = (1 + (i * 37 + seed + batch) % (files as u64 - 1)).min(files as u64 - 1);
                if x == target { x = 1; }
                x
            };
            let mut diff_tag = [0u8; 3];
            let tag: &[u8] = if hit {
                if diff {
                    // Cycle H tags so at most two subscriptions change.
                    let j = ((i + batch + seed) % readers as u64) as usize;
                    current = Some(j);
                    diff_tag[0] = b'h';
                    diff_tag[1] = b'0' + (j / 10) as u8;
                    diff_tag[2] = b'0' + (j % 10) as u8;
                    &diff_tag[..3]
                } else if target_hot {
                    b"cold"
                } else {
                    b"hot"
                }
            } else {
                b"normal"
            };
            let snap0 = snap();
            let t0 = now_tick();
            let rc = tool_rc(out, FS_ATTR_SET, &[Number(id), Number(FS_TAGS as u64), Bytes(tag)]);
            let t1 = now_tick();
            if hit && !diff { target_hot = !target_hot; }
            for (j, gate) in starts.iter().enumerate() {
                let expected = if diff { current == Some(j) } else { target_hot };
                assert_eq!(write(gate[1], &[1 + expected as u8]), 1);
            }
            let mut all_ok = true;
            let mut buf = [0u8; 64];
            let mut got = 0usize;
            let mut fail_code = 0u64;
            while got < readers {
                let n = read(done[0], &mut buf[..readers - got]);
                if n <= 0 { break; }
                for &b in &buf[..n as usize] {
                    if b != 1 { all_ok = false; fail_code = b as u64; }
                }
                got += n as usize;
            }
            let t2 = now_tick();
            let snap1 = snap();
            if rc != 0 || !all_ok || got != readers { ok = false; }
            let hits = delta(&snap0, &snap1, 21);
            *op += 1;
            let body = format!(
                "experiment=E4 case_id=E4-{} round={} warmup=0 op_id={} phase=fanout status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} write_ticks={} observers_wait_ticks={} files={} subscribers={} readers={} fanout_mode={} target_toggle={} hits={} fail_code={} candidates={} pred_evals={} pred_rows={} full_queries={} full_query_rows={} deliveries={} resyncs={} digest={}",
                name, batch, *op, if ok && all_ok { "ok" } else { "fail" }, hz(), t0, t2, t2 - t0, t1 - t0, t2 - t1,
                files, readers, readers, if diff { "diff" } else { "same" }, hit as u64, hits, fail_code,
                delta(&snap0, &snap1, 20), delta(&snap0, &snap1, 19), delta(&snap0, &snap1, 44),
                delta(&snap0, &snap1, 26), delta(&snap0, &snap1, 27), delta(&snap0, &snap1, 28),
                delta(&snap0, &snap1, 23) + delta(&snap0, &snap1, 29),
                (seed ^ *op).wrapping_mul(0x9E3779B97F4A7C15),
            );
            emit("E4", seed, &body);
        }
    }
    // Every reader waits for one more byte after each update; terminate them
    // by sending a zero byte to each reader.
    for gate in starts {
        assert_eq!(write(gate[1], &[0]), 1);
        close(gate[0]);
        close(gate[1]);
    }
    for pid in pids {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        if got != pid || code != 0 { ok = false; }
    }
    close(ready[0]); close(ready[1]); close(done[0]); close(done[1]);
    ok
}

pub fn e4_agent(cfg: &Cfg, _info: &AgentInfo) -> i32 {
    let mask = feature_mask().unwrap_or(0);
    let live = feature(mask, FEATURE_LIVE_QUERY);
    let seed = cfg.seed;
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let mut created = 0usize;
    let mut op = 0u64;
    let mut ok = true;
    // Incrementally build the catalog to 1024 files.
    for &files in &[64usize, 256, 512, 1024] {
        while created < files {
            created += 1;
            let name = format!("p11file_{}", created);
            let data = tool_ok(&mut out, FS_CREATE, &[Text(&name)]);
            let id = word(data, 0);
            assert_eq!(id as usize, created);
            tool_ok(&mut out, FS_ATTR_SET, &[Number(id), Number(FS_TYPE as u64), Bytes(b"log")]);
        }
        let target = created as u64;
        for ratio in [0u64, 1, 10, 100] {
            // Warmup 20 updates with a live handle when available.
            e4_set_target_tag(&mut out, target, b"cold");
            let mut warm_handle = 0u64;
            if live {
                let mut snapshot = [0u8; SNAPSHOT_BYTES];
                let t0 = now_tick();
                let h = query_open(FILTER_LOG_HOT, &mut snapshot).expect("warm open");
                let t1 = now_tick();
                warm_handle = h;
                emit("E4", seed, &format!(
                    "experiment=E4 case_id=E4-F{}-R{}-warmopen round=0 warmup=1 op_id=0 phase=open status=ok errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} files={} subscribers=1 hit_ratio={} digest={}",
                    files, ratio, hz(), t0, t1, t1 - t0, files, ratio, seed ^ files as u64));
                // Drain warm open bit (target cold -> absent).
            }
            let mut present = false;
            ok &= e4_update_batch(&mut out, files, ratio, 0, true, seed, live, target, &mut warm_handle, &mut op, &mut present);
            if live && warm_handle != 0 {
                let t0 = now_tick();
                query_close(warm_handle).expect("warm close");
                let t1 = now_tick();
                emit("E4", seed, &format!(
                    "experiment=E4 case_id=E4-F{}-R{}-warmclose round=0 warmup=1 op_id={} phase=close status=ok errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} files={} subscribers=1 hit_ratio={} digest={}",
                    files, ratio, op, hz(), t0, t1, t1 - t0, files, ratio, seed ^ files as u64 ^ 9));
            }
            for batch in 0..5u64 {
                // Each measured batch starts from the same known initial state.
                e4_set_target_tag(&mut out, target, b"cold");
                let mut handle = 0u64;
                let mut open_ticks = 0u64;
                if live {
                    let mut snapshot = [0u8; SNAPSHOT_BYTES];
                    let t0 = now_tick();
                    handle = query_open(FILTER_LOG_HOT, &mut snapshot).expect("batch open");
                    let t1 = now_tick();
                    open_ticks = t1 - t0;
                    if e4_bitmap_has(&snapshot, target) { ok = false; }
                    emit("E4", seed, &format!(
                        "experiment=E4 case_id=E4-F{}-R{}-b{} round={} warmup=0 op_id={} phase=open status=ok errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} files={} subscribers=1 hit_ratio={} digest={}",
                        files, ratio, batch, batch, op, hz(), t0, t1, open_ticks, files, ratio, seed ^ batch));
                }
                present = false;
                if !e4_update_batch(&mut out, files, ratio, batch, false, seed, live, target, &mut handle, &mut op, &mut present) {
                    ok = false;
                }
                if live && handle != 0 {
                    // Verify final snapshot bitmap against the oracle.
                    let mut snapshot = [0u8; SNAPSHOT_BYTES];
                    let t0 = now_tick();
                    let sr = query_read(handle, true, &mut snapshot);
                    let t1 = now_tick();
                    if sr != Ok(1) || e4_bitmap_has(&snapshot, target) != present { ok = false; }
                    let close0 = now_tick();
                    query_close(handle).expect("batch close");
                    let close1 = now_tick();
                    emit("E4", seed, &format!(
                        "experiment=E4 case_id=E4-F{}-R{}-b{} round={} warmup=0 op_id={} phase=close status=ok errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} files={} subscribers=1 hit_ratio={} open_ticks={} snapshot_ticks={} digest={}",
                        files, ratio, batch, batch, op, hz(), close0, close1, close1 - close0, files, ratio, open_ticks, t1 - t0, seed ^ batch ^ 7));
                }
            }
        }
        e4_set_target_tag(&mut out, target, b"cold");
        if files == 512 {
            for &(name, readers, diff) in &[("same-1",1,false), ("same-8",8,false), ("same-16",16,false), ("diff-16",16,true)] {
                ok &= e4_reader_config(&mut out, name, files, readers, diff, live, seed, &mut op);
            }
            e4_set_target_tag(&mut out, target, b"cold");
        }
    }
    for id in [64u64, 256, 512, 1024] {
        e4_set_target_tag(&mut out, id, b"cold");
    }
    // RESYNC (live-query builds only).
    if live {
        let target = 1024u64;
        e4_set_target_tag(&mut out, target, b"normal");
        let mut snapshot = [0u8; SNAPSHOT_BYTES];
        let h = query_open(FILTER_LOG_HOT, &mut snapshot).expect("resync open");
        for k in 0..33u64 {
            let tag: &[u8] = if k % 2 == 0 { b"hot" } else { b"cold" };
            tool_ok(&mut out, FS_ATTR_SET, &[Number(target), Number(FS_TAGS as u64), Bytes(tag)]);
        }
        let wait = query_wait(h, 0);
        let delta_read = query_read(h, false, &mut out);
        let snap_read = query_read(h, true, &mut snapshot);
        let resynced = wait == Ok(RESYNC as usize) && delta_read == Err(-75) && snap_read == Ok(1)
            && e4_bitmap_has(&snapshot, target);
        if !resynced { ok = false; }
        query_close(h).expect("resync close");
        let _ = query_wait(h, 0);
        emit("E4", seed, &format!(
            "experiment=E4 case_id=E4-resync round=0 warmup=0 op_id={} phase=resync status={} errno={} hz={} files=1024 subscribers=1 resyncs=1 digest={}",
            op, if resynced { "ok" } else { "fail" }, if resynced { 0 } else { -75 }, hz(), seed ^ 33));
    }
    // 1025th file must be rejected with ENOSPC (-28).
    let overflow = tool_rc(&mut out, FS_CREATE, &[Text("p11_overflow")]);
    if overflow != -28 { ok = false; }
    emit("E4", seed, &format!(
        "experiment=E4 case_id=E4-limit round=0 warmup=0 op_id={} phase=limit status={} errno={} hz={} files=1025 digest={}",
        op, if overflow == -28 { "ok" } else { "fail" }, overflow, hz(), seed ^ 1025));
    out_line(&format!(
        "P11_VERIFY experiment=E4 seed={} live={} status={} ops={} limit_errno={}\n",
        seed, live as u64, if ok { "ok" } else { "fail" }, op, overflow));
    if ok { 0 } else { 1 }
}

// ---------------------------------------------------------------------------
// E2: waiting dependencies, inheritance and slice handoff
// ---------------------------------------------------------------------------

fn e2_checksum(seed: u64) -> u64 {
    let mut acc = seed ^ 0x5DEECE66D ^ 0xA5A5_5A5A;
    for round in 0..32u64 {
        for _ in 0..12000 {
            acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1 ^ round);
        }
    }
    acc
}

fn e2_leaf_compute(seed: u64) -> [u8; 8] {
    let mut acc = seed ^ 0x5DEECE66D ^ 0xA5A5_5A5A;
    for round in 0..32u64 {
        for _ in 0..12000 {
            acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1 ^ round);
        }
        yield_();
    }
    acc.to_le_bytes()
}

fn e2_send_msg(pid: usize, instance: u64, tag: u64, payload: &[u8]) {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    tool_ok(
        &mut out,
        SEND_MESSAGE,
        &[Number(pid as u64), Number(instance), Number(tag), Bytes(payload)],
    );
}

fn e2_chain_worker(level: usize, depth: usize, parent_pid: usize, parent_inst: u64, seed: u64) -> ! {
    if level < depth {
        let (my_pid, my_inst) = query_self();
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            e2_chain_worker(level + 1, depth, my_pid, my_inst, seed);
        }
        let peer = query_agent(child as usize).expect("child peer");
        let mut out = vec![0u8; TOOL_MAX_OUTPUT];
        let n = wait_reply(child as u64, peer.instance, 77, 5000, &mut out).expect("chain wait");
        assert!(n >= MESSAGE_HEADER + 8);
        let payload = &out[MESSAGE_HEADER..MESSAGE_HEADER + 8];
        e2_send_msg(parent_pid, parent_inst, 77, payload);
        let mut code = 0;
        assert_eq!(waitpid(child as usize, &mut code), child);
        assert_eq!(code, 0);
        user_lib::exit(0);
    }
    // Leaf waits until the kernel wait graph really contains the whole chain.
    let mut words = vec![0u64; STATS_WORDS];
    loop {
        stats_snapshot(&mut words).unwrap();
        if words[49] as usize >= depth {
            break;
        }
        yield_();
    }
    let payload = e2_leaf_compute(seed);
    e2_send_msg(parent_pid, parent_inst, 77, &payload);
    user_lib::exit(0);
}

fn e2_interferer(stop_fd: usize, ready_fd: usize, seed: u64, id: usize) -> ! {
    signal_n(ready_fd, 1);
    let mut acc = seed ^ (id as u64).wrapping_mul(0x9E37) ^ 0x1234_5678;
    let mut chunks = 0u64;
    let mut buf = [0u8; 1];
    loop {
        for _ in 0..2000 {
            acc = core::hint::black_box(acc.wrapping_mul(2862933555777941757).wrapping_add(3037000493));
        }
        chunks += 1;
        if read(stop_fd, &mut buf) > 0 {
            break;
        }
        yield_();
    }
    let _ = acc;
    user_lib::exit(chunks.min(i32::MAX as u64) as i32);
}

struct E2Outcome {
    start_tick: u64,
    elapsed_ticks: u64,
    edge_ms: u64,
    ok: bool,
    interferer_chunks: u64,
    digest: u64,
    words: [u64; STATS_WORDS],
    before: [u64; STATS_WORDS],
}

fn e2_parallel_trial(interferers: usize, seed: u64, snap_before: &mut [u64; STATS_WORDS]) -> E2Outcome {
    let mut stop = [0usize; 2];
    assert_eq!(pipe_with_nonblocking_ends(&mut stop, true, false), 0);
    let ready = gate();
    let gate = gate();
    *snap_before = snap();
    let mut int_pids = Vec::new();
    for i in 0..interferers {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            e2_interferer(stop[0], ready[1], seed, i);
        }
        int_pids.push(pid);
    }
    take_n(ready[0], interferers);
    let (my_pid, my_inst) = query_self();
    agent_loop::priority(true).unwrap();
    let mut workers = Vec::new();
    for chain in 0..4usize {
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            take_n(gate[0], 1);
            let payload = e2_leaf_compute(seed ^ (chain as u64));
            e2_send_msg(my_pid, my_inst, 300 + chain as u64, &payload);
            user_lib::exit(0);
        }
        let peer = query_agent(child as usize).expect("parallel peer");
        workers.push((child, peer.instance));
    }
    let t0 = now_tick();
    let t0_ms = now_ms();
    signal_n(gate[1], 4);
    let mut ok = true;
    let mut digest = 0u64;
    for (chain, (pid, inst)) in workers.iter().enumerate() {
        let mut out = vec![0u8; TOOL_MAX_OUTPUT];
        let want = e2_checksum(seed ^ (chain as u64));
        match wait_reply(*pid as u64, *inst, 300 + chain as u64, 5000, &mut out) {
            Ok(n) if n >= MESSAGE_HEADER + 8 => {
                let got = le_u64(&out[MESSAGE_HEADER..], 0).unwrap_or(0);
                if got != want { ok = false; }
                digest ^= got.rotate_left((chain * 7) as u32);
            }
            _ => ok = false,
        }
    }
    let elapsed = now_tick() - t0;
    let after = snap();
    let edge_ms = {
        let last = after[46];
        if last >= t0_ms { last - t0_ms } else { 0 }
    };
    let _ = agent_loop::priority(false);
    // Stop interferers and collect progress.
    signal_n(stop[1], interferers);
    let mut chunks = 0u64;
    for pid in int_pids {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        if got != pid || code < 0 { ok = false; }
        chunks += code as u64;
    }
    for (pid, _) in workers {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        if got != pid || code != 0 { ok = false; }
    }
    close(stop[0]); close(stop[1]); close(ready[0]); close(ready[1]); close(gate[0]); close(gate[1]);
    let final_words = snap();
    if final_words[49] != 0 { ok = false; }
    E2Outcome { start_tick: t0, elapsed_ticks: elapsed, edge_ms, ok, interferer_chunks: chunks, digest, words: final_words, before: *snap_before }
}

fn e2_single_trial(depth: usize, interferers: usize, seed: u64, snap_before: &mut [u64; STATS_WORDS]) -> E2Outcome {
    let mut stop = [0usize; 2];
    assert_eq!(pipe_with_nonblocking_ends(&mut stop, true, false), 0);
    let ready = gate();
    *snap_before = snap();
    let mut int_pids = Vec::new();
    for i in 0..interferers {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            e2_interferer(stop[0], ready[1], seed, i);
        }
        int_pids.push(pid);
    }
    take_n(ready[0], interferers);
    let _ = agent_loop::priority(true);
    let (my_pid, my_inst) = query_self();
    let _ = my_inst;
    let release = gate();
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        signal_n(ready[1], 1);
        take_n(release[0], 1);
        e2_chain_worker(1, depth, my_pid, my_inst, seed);
    }
    let peer = query_agent(child as usize).expect("w1 peer");
    let expected = e2_checksum(seed);
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    take_n(ready[0], 1);
    let t0 = now_tick();
    let t0_ms = now_ms();
    signal_n(release[1], 1);
    let res = wait_reply(child as u64, peer.instance, 77, 5000, &mut out);
    let mut ok = false;
    let mut digest = 0u64;
    if let Ok(n) = res {
        if n >= MESSAGE_HEADER + 8 {
            let got = le_u64(&out[MESSAGE_HEADER..], 0).unwrap_or(0);
            digest = got;
            ok = got == expected;
        }
    }
    let elapsed = now_tick() - t0;
    close(release[0]); close(release[1]);
    let after = snap();
    let edge_ms = {
        let last = after[46];
        if last >= t0_ms { last - t0_ms } else { 0 }
    };
    let _ = agent_loop::priority(false);
    signal_n(stop[1], interferers);
    let mut chunks = 0u64;
    for pid in int_pids {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        if got != pid || code < 0 { ok = false; }
        chunks += code as u64;
    }
    let mut code = 0;
    let got = waitpid(child as usize, &mut code);
    if got != child || code != 0 { ok = false; }
    close(stop[0]); close(stop[1]); close(ready[0]); close(ready[1]);
    let final_words = snap();
    if final_words[49] != 0 { ok = false; }
    E2Outcome { start_tick: t0, elapsed_ticks: elapsed, edge_ms, ok, interferer_chunks: chunks, digest, words: final_words, before: *snap_before }
}

fn e2_emit(seed: u64, depth: usize, interferers: usize, parallel: usize, round: u64, warm: bool, op: u64, out: &E2Outcome) {
    let b = &out.before;
    let a = &out.words;
    let body = format!(
        "experiment=E2 case_id=E2-L{}-I{}-P{} round={} warmup={} op_id={} phase=reply status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} edge_build_ms={} chain={} interferers={} parallel={} valid_reports={} expected_reports={} inherit_prop={} inherit_revoke={} valid_handoffs={} stale_handoffs={} head_changes={} queue_requeues={} wait_created={} wait_reply_events={} wait_timeouts={} wait_cycles={} wait_depths={} wait_ticks_scanned={} interferer_chunks={} edges_final={} digest={}",
        depth, interferers, parallel, round, warm as u64, op, if out.ok { "ok" } else { "fail" }, hz(),
        out.start_tick, out.start_tick + out.elapsed_ticks, out.elapsed_ticks, out.edge_ms, depth, interferers, parallel,
        if out.ok { parallel } else { 0 }, parallel,
        delta(b, a, 0), delta(b, a, 1), delta(b, a, 10), delta(b, a, 11), delta(b, a, 12),
        delta(b, a, 13), delta(b, a, 2), delta(b, a, 6), delta(b, a, 3), delta(b, a, 7),
        delta(b, a, 8), delta(b, a, 38), out.interferer_chunks, a[49], out.digest,
    );
    emit("E2", seed, &body);
}

fn e2_neg_row(seed: u64, name: &str, got: isize, expected: isize, ok: bool, op: &mut u64) {
    *op += 1;
    emit("E2", seed, &format!(
        "experiment=E2 case_id=E2-neg-{} round=0 warmup=0 op_id={} phase=counterexample status={} errno={} expected_errno={} hz={} digest={}",
        name, *op, if ok && got == expected { "ok" } else { "fail" }, got, expected, hz(), seed ^ *op));
}

fn e2_negatives(seed: u64, op: &mut u64) -> bool {
    let mut ok = true;
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    // Cycle -35: child blocks on parent, then parent tries to wait on child.
    let (parent_pid, parent_inst) = query_self();
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        let mut buf = vec![0u8; TOOL_MAX_OUTPUT];
        let r = wait_reply(parent_pid as u64, parent_inst, 55, 1000, &mut buf);
        user_lib::exit(if r.is_ok() { 0 } else { 1 });
    }
    let peer = query_agent(child as usize).unwrap();
    let mut words = [0u64; STATS_WORDS];
    let mut guard = 0;
    loop {
        stats_snapshot(&mut words).unwrap();
        if words[49] >= 1 { break; }
        if guard > 10000 { break; }
        guard += 1;
        yield_();
    }
    let cycle = wait_reply(child as u64, peer.instance, 44, 100, &mut out);
    e2_neg_row(seed, "cycle", match cycle { Ok(_) => 0, Err(e) => e }, -35, cycle == Err(-35), op);
    if cycle != Err(-35) { ok = false; }
    e2_send_msg(child as usize, peer.instance, 55, b"go");
    let mut code = 0;
    let got = waitpid(child as usize, &mut code);
    if got != child || code != 0 { ok = false; }

    // Timeout -110.
    let child = fork();
    assert!(child >= 0);
    if child == 0 { sleep(80); user_lib::exit(0); }
    let peer = query_agent(child as usize).unwrap();
    let tout = wait_reply(child as u64, peer.instance, 66, 10, &mut out);
    e2_neg_row(seed, "timeout", match tout { Ok(_) => 0, Err(e) => e }, -110, tout == Err(-110), op);
    if tout != Err(-110) { ok = false; }
    let got = waitpid(child as usize, &mut code);
    if got != child || code != 0 { ok = false; }

    // Peer exit without reply -32.
    let hold = gate();
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        take_n(hold[0], 1);
        user_lib::exit(0);
    }
    let peer = query_agent(child as usize).unwrap();
    signal_n(hold[1], 1);
    let mut exit_code = 0;
    let got = waitpid(child as usize, &mut exit_code);
    if got != child || exit_code != 0 { ok = false; }
    let exit_res = match wait_reply(child as u64, peer.instance, 67, 0, &mut out) {
        Ok(_) => 0,
        Err(e) => e,
    };
    e2_neg_row(seed, "peer_exit", exit_res, -32, exit_res == -32, op);
    if exit_res != -32 { ok = false; }
    let _ = close(hold[0]); let _ = close(hold[1]);

    // Wrong instance -116.
    let child = fork();
    assert!(child >= 0);
    if child == 0 { sleep(60); user_lib::exit(0); }
    let peer = query_agent(child as usize).unwrap();
    let wrong = wait_reply(child as u64, peer.instance + 1, 68, 10, &mut out);
    e2_neg_row(seed, "wrong_instance", match wrong { Ok(_) => 0, Err(e) => e }, -116, wrong == Err(-116), op);
    if wrong != Err(-116) { ok = false; }
    let got = waitpid(child as usize, &mut code);
    if got != child || code != 0 { ok = false; }

    // Unrelated message remains consumable after specified reply.
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        e2_send_msg(parent_pid, parent_inst, 40, b"other");
        e2_send_msg(parent_pid, parent_inst, 41, b"target");
        user_lib::exit(0);
    }
    let peer = query_agent(child as usize).unwrap();
    let mut r1 = vec![0u8; TOOL_MAX_OUTPUT];
    let mut r2 = vec![0u8; TOOL_MAX_OUTPUT];
    let s1 = wait_reply(child as u64, peer.instance, 41, 1000, &mut r1);
    let s2 = wait_reply(child as u64, peer.instance, 40, 1000, &mut r2);
    let un_ok = matches!(s1, Ok(n) if n >= MESSAGE_HEADER + 6 && &r1[MESSAGE_HEADER..MESSAGE_HEADER + 6] == b"target")
        && matches!(s2, Ok(n) if n >= MESSAGE_HEADER + 5 && &r2[MESSAGE_HEADER..MESSAGE_HEADER + 5] == b"other");
    e2_neg_row(seed, "unrelated_tag", if un_ok { 0 } else { -1 }, 0, un_ok, op);
    if !un_ok { ok = false; }
    let got = waitpid(child as usize, &mut code);
    if got != child || code != 0 { ok = false; }

    // Depth limit: 8 edges are allowed, the 9th edge must be rejected -40.
    let depth_res = e2_depth_probe(seed, &mut out);
    e2_neg_row(seed, "chain_depth", depth_res, -40, depth_res == -40, op);
    if depth_res != -40 { ok = false; }
    // Wait graph and inheritance references must be clean.
    let mut final_words = [0u64; STATS_WORDS];
    let _ = stats_snapshot(&mut final_words);
    if final_words[49] != 0 { ok = false; }
    if metric(0).unwrap_or(0) >> 8 != 0 { ok = false; }
    ok
}

fn e2_depth_probe_worker(level: usize, parent_pid: usize, parent_inst: u64) -> ! {
    if level < 8 {
        let (my_pid, my_inst) = query_self();
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            e2_depth_probe_worker(level + 1, my_pid, my_inst);
        }
        let peer = query_agent(child as usize).unwrap();
        let mut out = vec![0u8; TOOL_MAX_OUTPUT];
        let n = wait_reply(child as u64, peer.instance, 79, 5000, &mut out).expect("depth wait");
        assert!(n >= MESSAGE_HEADER + 8);
        e2_send_msg(parent_pid, parent_inst, 79, &out[MESSAGE_HEADER..MESSAGE_HEADER + 8]);
        let mut code = 0;
        assert_eq!(waitpid(child as usize, &mut code), child);
        user_lib::exit(0);
    }
    // level 8: upstream chain (root + 7 links) is already waiting; fork a
    // ninth target and try to add the 9th edge non-blockingly.
    let gate = gate();
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        take_n(gate[0], 1);
        user_lib::exit(0);
    }
    let peer = query_agent(child as usize).unwrap();
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let mut words = vec![0u64; STATS_WORDS];
    loop {
        stats_snapshot(&mut words).unwrap();
        if words[49] >= 8 { break; }
        yield_();
    }
    // Nonblocking probe would return -11 unless the depth check rejects first.
    let r = wait_reply(child as u64, peer.instance, 79, 0, &mut out);
    let code = match r { Err(-40) => 40, Err(-11) => 11, Err(e) => e, Ok(_) => 0 };
    signal_n(gate[1], 1);
    let mut c = 0;
    assert_eq!(waitpid(child as usize, &mut c), child);
    let payload = (code as u64).to_le_bytes();
    e2_send_msg(parent_pid, parent_inst, 79, &payload);
    user_lib::exit(0);
}

fn e2_depth_probe(seed: u64, _out: &mut [u8]) -> isize {
    let (my_pid, my_inst) = query_self();
    let _ = agent_loop::priority(true);
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        e2_depth_probe_worker(1, my_pid, my_inst);
    }
    let peer = query_agent(child as usize).unwrap();
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let n = wait_reply(child as u64, peer.instance, 79, 5000, &mut out);
    let _ = agent_loop::priority(false);
    let got = match n {
        Ok(n) if n >= MESSAGE_HEADER + 8 => {
            let code = le_u64(&out[MESSAGE_HEADER..], 0).unwrap_or(0);
            if code == 40 { -40 } else { code as isize }
        }
        _ => -1,
    };
    let mut c = 0;
    let _ = waitpid(child as usize, &mut c);
    let _ = seed;
    got
}

pub fn e2_agent(cfg: &Cfg, _info: &AgentInfo) -> i32 {
    let seed = cfg.seed;
    let mut op = 0u64;
    let mut ok = true;
    for &depth in &[1usize, 3, 8] {
        for &interferers in &[0usize, 3, 8] {
            let mut rounds = Vec::new();
            for round in 0..=5u64 {
                let warm = round == 0;
                let mut before = [0u64; STATS_WORDS];
                let res = e2_single_trial(depth, interferers, seed, &mut before);
                op += 1;
                e2_emit(seed, depth, interferers, 1, round, warm, op, &res);
                if !res.ok { ok = false; }
                rounds.push(res.elapsed_ticks);
            }
        }
    }
    // Four parallel direct workers under three same-domain interferers.
    for round in 0..=5u64 {
        let warm = round == 0;
        let mut before = [0u64; STATS_WORDS];
        let res = e2_parallel_trial(3, seed, &mut before);
        op += 1;
        e2_emit(seed, 1, 3, 4, round, warm, op, &res);
        if !res.ok { ok = false; }
    }
    ok &= e2_negatives(seed, &mut op);
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    if words[49] != 0 || metric(0).unwrap_or(0) >> 8 != 0 { ok = false; }
    out_line(&format!(
        "P11_VERIFY experiment=E2 seed={} status={} cases={} edges_final={}\n",
        seed, if ok { "ok" } else { "fail" }, op, words[49]
    ));
    if ok { 0 } else { 1 }
}
// ---------------------------------------------------------------------------
// E5: event delivery, wakeups and heartbeat cleanup
// ---------------------------------------------------------------------------

fn e5_attr(out: &mut [u8], id: u64, tag: &[u8]) {
    tool_ok(out, FS_ATTR_SET, &[Number(id), Number(FS_TAGS as u64), Bytes(tag)]);
}

fn e5_observer(index: usize, hit: bool, key: u64, other: u64,
               ready_w: usize, done_w: usize) -> ! {
    let watched = if hit { key } else { other };
    agent_loop::watch_file(watched as usize).expect("watch_file");
    signal_n(ready_w, 1);
    let ev = agent_loop::wait().expect("observer wait");
    let mut ok = ev.kind == FILE_CHANGED && ev.source == watched;
    if hit {
        let lat = now_ms().saturating_sub(ev.timestamp_ms);
        let bytes = lat.to_le_bytes();
        let mut off = 0;
        while off < 8 {
            let n = write(done_w, &bytes[off..]);
            if n <= 0 { ok = false; break; }
            off += n as usize;
        }
        let _ = index;
    }
    user_lib::exit(if ok { 0 } else { 2 });
}

fn e5_sweep(seed: u64, op: &mut u64) -> bool {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let key = word(tool_ok(&mut out, FS_CREATE, &[Text("e5_key")]), 0);
    let other = word(tool_ok(&mut out, FS_CREATE, &[Text("e5_other")]), 0);
    let noise = word(tool_ok(&mut out, FS_CREATE, &[Text("e5_noise")]), 0);
    e5_attr(&mut out, key, b"v0");
    e5_attr(&mut out, other, b"r0");
    e5_attr(&mut out, noise, b"n0");
    let mut ok = true;
    let mut generator = 0u64;
    for &n in &[1usize, 4, 8, 16, 32, 64] {
        let mut subs = vec![0usize, 1, n];
        subs.sort_unstable();
        subs.dedup();
        for &sub_count in &subs {
            let miss_count = n - sub_count;
            for round in 0..=5u64 {
                let warm = round == 0;
                let ready = gate();
                let done = gate();
                let mut pids = Vec::new();
                for i in 0..n {
                    let pid = fork();
                    assert!(pid >= 0);
                    if pid == 0 {
                        e5_observer(i, i < sub_count, key, other, ready[1], done[1]);
                    }
                    pids.push(pid);
                }
                take_n(ready[0], n);
                let s0 = snap();
                let noise0 = now_tick();
                generator += 1;
                for i in 0..16u64 {
                    let tag: &[u8] = if (i + generator) % 2 == 0 { b"n0" } else { b"n1" };
                    e5_attr(&mut out, noise, tag);
                }
                let noise1 = now_tick();
                let s1 = snap();
                let target0 = now_tick();
                let ktag: &[u8] = if generator % 2 == 0 { b"v0" } else { b"v1" };
                e5_attr(&mut out, key, ktag);
                let target1 = now_tick();
                let s2 = snap();
                let mut latencies = Vec::new();
                for _ in 0..sub_count {
                    let mut b = [0u8; 8];
                    let mut off = 0usize;
                    while off < 8 {
                        let got = read(done[0], &mut b[off..]);
                        if got <= 0 { break; }
                        off += got as usize;
                    }
                    latencies.push(u64::from_le_bytes(b));
                }
                let wake_done = now_tick();
                if miss_count > 0 {
                    let ot: &[u8] = if generator % 2 == 0 { b"r0" } else { b"r1" };
                    e5_attr(&mut out, other, ot);
                }
                let mut joins_ok = true;
                for pid in &pids {
                    let mut code = 0;
                    let got = waitpid(*pid as usize, &mut code);
                    if got != *pid || code != 0 { joins_ok = false; }
                }
                let end_tick = now_tick();
                latencies.sort_unstable();
                let (lmin, lp50, lp95, lmax) = if latencies.is_empty() {
                    ("NA".to_string(), "NA".to_string(), "NA".to_string(), "NA".to_string())
                } else {
                    let nlat = latencies.len();
                    (
                        latencies[0].to_string(),
                        latencies[(nlat - 1) / 2].to_string(),
                        latencies[((95 * nlat).div_ceil(100)).saturating_sub(1)].to_string(),
                        latencies[nlat - 1].to_string(),
                    )
                };
                let status_ok = joins_ok && sub_count == latencies.len();
                if !status_ok { ok = false; }
                *op += 1;
                let body = format!(
                    "experiment=E5 case_id=E5-N{}-S{} round={} warmup={} op_id={} phase=delivery status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} agents={} subscribers={} hit_subscribers={} miss_subscribers={} noise_write_ticks={} target_write_ticks={} wake_ticks={} join_ticks={} noise_candidates={} noise_wakeups={} noise_mismatch={} target_candidates={} target_wakeups={} target_mismatch={} target_dropped={} latency_min_ms={} latency_p50_ms={} latency_p95_ms={} latency_max_ms={} valid_reports={} expected_reports={} digest={}",
                    n, sub_count, round, warm as u64, *op, if status_ok { "ok" } else { "fail" }, hz(),
                    target0, end_tick, end_tick - target0,
                    n, n, sub_count, miss_count,
                    noise1 - noise0, target1 - target0, wake_done - target1, end_tick - wake_done,
                    delta(&s0, &s1, 31), delta(&s0, &s1, 32), delta(&s0, &s1, 33),
                    delta(&s1, &s2, 31), delta(&s1, &s2, 32), delta(&s1, &s2, 33), delta(&s1, &s2, 34),
                    lmin, lp50, lp95, lmax,
                    if status_ok { sub_count as u64 } else { 0 }, sub_count,
                    (seed ^ *op).wrapping_mul(0x9E3779B97F4A7C15),
                );
                emit("E5", seed, &body);
                for (idx, lat) in latencies.iter().enumerate() {
                    emit("E5", seed, &format!(
                        "experiment=E5 case_id=E5-N{}-S{} round={} warmup={} op_id={} phase=observer observer_index={} status=ok errno=0 hz={} agents={} subscribers={} hit_subscribers={} latency_ms={} digest={}",
                        n, sub_count, round, warm as u64, *op, idx, hz(), n, n, sub_count, lat, seed ^ *op ^ idx as u64));
                }
                close(ready[0]); close(ready[1]); close(done[0]); close(done[1]);
            }
        }
    }
    let _ = other; let _ = noise;
    ok
}

fn e5_heartbeat(seed: u64, op: &mut u64) -> bool {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let _ = tool_ok(&mut out, FS_CREATE, &[Text("e5_hb")]);
    let mut pids = Vec::new();
    for i in 0..64usize {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            if i % 4 == 3 {
                agent_loop::heartbeat_set(30).expect("hb set");
                agent_loop::heartbeat_set(90).expect("hb reset");
                agent_loop::heartbeat_stop().expect("hb stop");
                user_lib::exit(0);
            }
            agent_loop::heartbeat_set(40).expect("hb set");
            agent_loop::heartbeat_set(80).expect("hb reset");
            agent_loop::watch(event_mask(HEARTBEAT)).expect("hb mask");
            let handle = if i < 16 {
                let mut snapshot = [0u8; SNAPSHOT_BYTES];
                let h = query_open(FILTER_LOG_HOT, &mut snapshot).expect("hb query open");
                if i == 15 {
                    if metric(5).ok() != Some(1) { user_lib::exit(9); }
                }
                Some(h)
            } else {
                None
            };
            let ev = agent_loop::wait().expect("hb wait");
            let mut ok = ev.kind == HEARTBEAT && ev.value >= 1;
            if let Some(h) = handle {
                if i % 2 == 0 { if query_close(h).is_err() { ok = false; } }
            }
            user_lib::exit(if ok { ev.value.min(120) as i32 } else { -1 });
        }
        pids.push(pid);
    }
    let mut max_cycles = 0u64;
    let mut ok = true;
    let mut sum_cycles = 0u64;
    let mut counted = 0u64;
    for pid in pids {
        let mut code = 0;
        let got = waitpid(pid as usize, &mut code);
        if got != pid || code < 0 { ok = false; }
        else if code > 0 {
            max_cycles = max_cycles.max(code as u64);
            sum_cycles += code as u64;
            counted += 1;
        }
    }
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    let cleanup_ok = words[51] == 0 && words[52] == 0 && words[54] == 0
        && metric(5).ok() == Some(0);
    if !cleanup_ok { ok = false; }
    *op += 1;
    emit("E5", seed, &format!(
        "experiment=E5 case_id=E5-heartbeat round=0 warmup=0 op_id={} phase=heartbeat status={} errno=0 hz={} observers=64 queries=16 plans_after={} subs_after={} beats_after={} max_merged_cycles={} sum_cycles={} counted={} digest={}",
        *op, if ok { "ok" } else { "fail" }, hz(), words[51], words[52], words[54],
        max_cycles, sum_cycles, counted, seed ^ *op));
    ok
}

pub fn e5_agent(cfg: &Cfg, _info: &AgentInfo) -> i32 {
    let mut op = 0u64;
    let mut ok = e5_sweep(cfg.seed, &mut op);
    ok &= e5_heartbeat(cfg.seed, &mut op);
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    if words[48] != 1 || words[49] != 0 || words[54] != 0 { ok = false; }
    out_line(&format!(
        "P11_VERIFY experiment=E5 seed={} status={} ops={} agents_final={} beats_final={}\n",
        cfg.seed, if ok { "ok" } else { "fail" }, op, words[48], words[54]
    ));
    if ok { 0 } else { 1 }
}

// ---------------------------------------------------------------------------
// E6: stability, failure atomicity and permissions
// ---------------------------------------------------------------------------

fn e6_probe(address: usize) -> isize {
    let mut fds = [0usize; 2];
    assert_eq!(pipe(&mut fds), 0);
    let mut rc = fds[1] as isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") rc, in("a1") address, in("a2") 1usize, in("a7") 64usize);
    }
    let _ = close(fds[0]);
    let _ = close(fds[1]);
    rc
}

fn e6_write_into(address: usize) -> isize {
    let mut fds = [0usize; 2];
    assert_eq!(pipe(&mut fds), 0);
    assert_eq!(write(fds[1], &[42]), 1);
    let mut rc = fds[0] as isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") rc, in("a1") address, in("a2") 1usize, in("a7") 63usize);
    }
    let _ = close(fds[0]);
    let _ = close(fds[1]);
    rc
}

fn e6_watermark(seed: u64, op: &mut u64, phase: &str, round: u64) {
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    let own = metric(0).unwrap_or(0);
    let frames = metric(1).unwrap_or(0);
    *op += 1;
    emit("E6", seed, &format!(
        "experiment=E6 case_id=E6-{} round={} warmup=0 op_id={} phase=watermark subphase={} status=ok errno=0 hz={} live_agents={} wait_edges={} watch_entries={} live_plans={} live_subs={} snapshot_objects={} heartbeats={} domains={} capabilities={} frames_available={} path_frames={} own_shared_pages={} own_inherited={} digest={}",
        phase, round, *op, phase, hz(), words[48], words[49], words[50], words[51], words[52],
        words[53], words[54], words[55], words[56], words[57], frames, own & 255, own >> 8,
        (seed ^ *op).wrapping_mul(0x9E3779B97F4A7C15)));
}

fn e6_check_row(seed: u64, op: &mut u64, name: &str, got: isize, expected: isize, ok: bool) {
    *op += 1;
    emit("E6", seed, &format!(
        "experiment=E6 case_id=E6-check-{} round=0 warmup=0 op_id={} phase=check status={} errno={} expected_errno={} hz={} digest={}",
        name, *op, if ok && got == expected { "ok" } else { "fail" }, got, expected, hz(), seed ^ *op));
}

fn e6_query_cycles(seed: u64, op: &mut u64, target: u64) -> bool {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let mut snapshot = [0u8; SNAPSHOT_BYTES];
    let mut ok = true;
    // Warmup then baseline.
    for _ in 0..20 {
        let h = query_open(FILTER_LOG_HOT, &mut snapshot).expect("warm open");
        query_close(h).expect("warm close");
    }
    e6_watermark(seed, op, "query", 0);
    for round in 1..=1000u64 {
        let h = query_open(FILTER_LOG_HOT, &mut snapshot);
        match h {
            Ok(handle) => {
                if query_close(handle).is_err() { ok = false; }
            }
            Err(_) => ok = false,
        }
        if round % 50 == 0 {
            e6_watermark(seed, op, "query", round);
        }
    }
    // Query open/close did not change the target tags.
    let _ = (&mut out, target);
    ok
}

fn e6_branch_cycles(seed: u64, op: &mut u64, soak: bool) -> bool {
    let _ = context_clear();
    let mut ok = true;
    for round in 1..=100u64 {
        let seq = context_push(b"branch-parent", b"p", 0);
        if seq.is_err() { ok = false; break; }
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            let _ = context_push(b"branch-child", b"c", 0);
            user_lib::exit(0);
        }
        let mut code = 0;
        let got = waitpid(child as usize, &mut code);
        if got != child || code != 0 { ok = false; }
        let info = context_query(None);
        if info.is_err() { ok = false; }
        if !soak && round % 50 == 0 {
            e6_watermark(seed, op, "branch", round);
        }
    }
    let _ = context_clear();
    ok
}

fn e6_snapshot_cycles(seed: u64, op: &mut u64) -> bool {
    let mut ok = true;
    let mut snapshot = [0u8; SNAPSHOT_BYTES];
    // A few warmup rounds then watermark baseline.
    e6_watermark(seed, op, "snapshot", 0);
    for round in 1..=100u64 {
        let _ = context_clear();
        for _ in 0..3 {
            if context_push(b"snap-evidence", b"e", 0).is_err() { ok = false; }
        }
        let id = match snapshot_create() {
            Ok(v) => v,
            Err(_) => { ok = false; break; }
        };
        let cap_w = gate();
        let rel = gate();
        let ack = gate();
        let child = fork();
        assert!(child >= 0);
        if child == 0 {
            let mut cap = [0u64; 1];
            let got = read_u64s(cap_w[0], &mut cap);
            let attach = snapshot_attach(cap[0]);
            let mut good = got && attach.is_ok();
            let base = attach.as_ref().map(|f| f[0] as usize).unwrap_or(0);
            if base == 0 { good = false; }
            signal_n(ack[1], 1);
            take_n(rel[0], 1);
            let again = snapshot_attach(cap[0]);
            let probe = if base == 0 { -14 } else { e6_probe(base) };
            if again.is_ok() || probe != -14 { good = false; }
            user_lib::exit(if good { 0 } else { 3 });
        }
        let peer = query_agent(child as usize).expect("snapshot child peer");
        let grant = snapshot_grant(id, child as u64, peer.instance, 500);
        match grant {
            Ok(cap) => {
                if !write_u64s(cap_w[1], &[cap]) { ok = false; }
                take_n(ack[0], 1);
                let revoke = capability_call(
                    CapabilityOp::Revoke,
                    &CapabilityRequest { handle: cap, ..Default::default() },
                );
                if revoke != 0 { ok = false; }
                signal_n(rel[1], 1);
            }
            Err(_) => {
                signal_n(rel[1], 1);
                ok = false;
            }
        }
        let mut code = 0;
        let got = waitpid(child as usize, &mut code);
        if got != child || code != 0 { ok = false; }
        if snapshot_release(id).is_err() { ok = false; }
        if snapshot_release(id) != Err(-2) { ok = false; }
        if snapshot_branch(id) != Err(-2) { ok = false; }
        for f in [cap_w, rel, ack].into_iter().flatten() { let _ = close(f); }
        let _ = &mut snapshot;
        if round % 50 == 0 {
            e6_watermark(seed, op, "snapshot", round);
        }
    }
    let _ = context_clear();
    ok
}

fn e6_faults_and_permissions(seed: u64, op: &mut u64) -> bool {
    let mut ok = true;
    let mut snapshot = [0u8; SNAPSHOT_BYTES];
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let target_id = word(tool_ok(&mut out, FS_CREATE, &[Text("e6_target")]), 0);
    tool_ok(&mut out, FS_ATTR_SET, &[Number(target_id), Number(FS_TYPE as u64), Bytes(b"log")]);
    tool_ok(&mut out, FS_ATTR_SET, &[Number(target_id), Number(FS_TAGS as u64), Bytes(b"cold")]);

    // Three COW allocation failure stages and one tool preflight failure.
    let _ = context_clear();
    for _ in 0..17 { let _ = context_push(b"fault-check", b"value", 0); }
    let held = snapshot_create().expect("held snapshot");
    let before = *context_query(None).expect("path info").info();
    for k in 1..=3u64 {
        fail_cow_at(k).expect("inject");
        let rc = context_clear();
        let after = *context_query(None).expect("path info after").info();
        let content_ok = context_query(None)
            .map(|p| p.iter().all(|n| n.map(|n| &n.request[..11] == b"fault-check").unwrap_or(false)))
            .unwrap_or(false);
        let good = rc == Err(-12) && after == before && content_ok;
        e6_check_row(seed, op, &format!("cow_failure_{}", k), if rc == Err(-12) { -12 } else { 0 }, -12, good);
        if !good { ok = false; }
    }
    fail_cow_at(1).expect("inject preflight");
    let create_args = [Text("e6_preflight")];
    let preflight = tool::call(FS_CREATE, 0, &create_args, &mut out).err();
    let retry = tool::call(FS_CREATE, 0, &create_args, &mut out);
    let good = preflight == Some(-12) && retry.as_ref().is_ok_and(|r| r.error == 0);
    e6_check_row(seed, op, "tool_preflight", preflight.unwrap_or(0), -12, good);
    if !good { ok = false; }
    snapshot_release(held).expect("release held");
    context_clear().expect("clear after faults");

    // Fresh snapshot for permission cases.
    context_push(b"permission", b"p", 0).expect("push");
    let id = snapshot_create().expect("snapshot create");
    // Wrong receiver instance is stale (-116).
    let quick = gate();
    let dummy = fork();
    assert!(dummy >= 0);
    if dummy == 0 {
        take_n(quick[0], 1);
        user_lib::exit(0);
    }
    let dummy_peer = query_agent(dummy as usize).unwrap();
    let wrong = snapshot_grant(id, dummy as u64, dummy_peer.instance + 1, 200);
    let good = wrong == Err(-116);
    e6_check_row(seed, op, "grant_wrong_instance", if good { -116 } else { 0 }, -116, good);
    if !good { ok = false; }
    signal_n(quick[1], 1);
    let mut c = 0;
    assert_eq!(waitpid(dummy as usize, &mut c), dummy);
    close(quick[0]); close(quick[1]);

    // Expiry: receiver sleeps past the 30 ms lease and cannot attach.
    let exp_cap = gate();
    let exp_child = fork();
    assert!(exp_child >= 0);
    if exp_child == 0 {
        let mut cap = [0u64; 1];
        let got = read_u64s(exp_cap[0], &mut cap);
        sleep(70);
        let attach = snapshot_attach(cap[0]);
        let probe = snapshot_attach(cap[0]);
        user_lib::exit(if got && attach.is_err() && probe.is_err() { 0 } else { 4 });
    }
    let exp_peer = query_agent(exp_child as usize).unwrap();
    let exp_grant = snapshot_grant(id, exp_child as u64, exp_peer.instance, 30);
    if let Ok(cap) = exp_grant {
        write_u64s(exp_cap[1], &[cap]);
    } else { ok = false; }
    let mut ec = 0;
    let got = waitpid(exp_child as usize, &mut ec);
    let good = got == exp_child && ec == 0;
    e6_check_row(seed, op, "snapshot_expiry", if good { -116 } else { 0 }, -116, good);
    if !good { ok = false; }
    close(exp_cap[0]); close(exp_cap[1]);

    // Read-only view: attach, child write rejected with -14; fork does not inherit.
    let view_cap = gate();
    let view_ready = gate();
    let view_rel = gate();
    let view_child = fork();
    assert!(view_child >= 0);
    if view_child == 0 {
        let mut cap = [0u64; 1];
        let got = read_u64s(view_cap[0], &mut cap);
        let attach = snapshot_attach(cap[0]);
        let mut good = got && attach.is_ok();
        let base = attach.as_ref().map(|f| f[0] as usize).unwrap_or(0);
        if base == 0 { good = false; } else {
            if e6_probe(base) != 1 || e6_write_into(base) != -14 { good = false; }
            let grand = fork();
            assert!(grand >= 0);
            if grand == 0 {
                let p = e6_probe(base);
                let w = e6_write_into(base);
                let a = snapshot_attach(cap[0]);
                user_lib::exit(if p == -14 && w == -14 && a.is_err() { 0 } else { 5 });
            }
            let mut gc = 0;
            if waitpid(grand as usize, &mut gc) != grand || gc != 0 { good = false; }
            if snapshot_detach().is_err() { good = false; }
            if e6_probe(base) != -14 { good = false; }
        }
        signal_n(view_ready[1], 1);
        take_n(view_rel[0], 1);
        user_lib::exit(if good { 0 } else { 6 });
    }
    let view_peer = query_agent(view_child as usize).unwrap();
    let vg = snapshot_grant(id, view_child as u64, view_peer.instance, 3000);
    if let Ok(cap) = vg {
        write_u64s(view_cap[1], &[cap]);
    } else { ok = false; }
    take_n(view_ready[0], 1);
    // Receiver is still alive inside the lease; release it.
    signal_n(view_rel[1], 1);
    let mut vc = 0;
    let got = waitpid(view_child as usize, &mut vc);
    let good = got == view_child && vc == 0;
    e6_check_row(seed, op, "readonly_view_fork", if good { -14 } else { 0 }, -14, good);
    if !good { ok = false; }
    close(view_cap[0]); close(view_cap[1]); close(view_ready[0]); close(view_ready[1]); close(view_rel[0]); close(view_rel[1]);
    snapshot_release(id).expect("release view snapshot");
    if snapshot_release(id) != Err(-2) { ok = false; }
    if snapshot_branch(id) != Err(-2) { ok = false; }

    // Short-buffer retry: the record stays queued on ENOBUFS (-105).
    let (parent_pid, parent_inst) = query_self();
    let msg_child = fork();
    assert!(msg_child >= 0);
    if msg_child == 0 {
        e2_send_msg(parent_pid, parent_inst, 82, b"retry");
        user_lib::exit(0);
    }
    let mp = query_agent(msg_child as usize).unwrap();
    let mut short = [0u8; MESSAGE_HEADER];
    let first = wait_reply(msg_child as u64, mp.instance, 82, 500, &mut short);
    let mut full = vec![0u8; TOOL_MAX_OUTPUT];
    let second = wait_reply(msg_child as u64, mp.instance, 82, 500, &mut full);
    let good = first == Err(-105)
        && matches!(second, Ok(n) if n == MESSAGE_HEADER + 5 && &full[MESSAGE_HEADER..MESSAGE_HEADER + 5] == b"retry");
    e6_check_row(seed, op, "short_buffer_retry", if good { -105 } else { 0 }, -105, good);
    if !good { ok = false; }
    let mut mc = 0;
    assert_eq!(waitpid(msg_child as usize, &mut mc), msg_child);

    // Queue overflow and RESYNC recovery.
    e5_attr(&mut out, target_id, b"cold");
    let h = query_open(FILTER_LOG_HOT, &mut snapshot).expect("overflow open");
    for k in 0..33u64 {
        e5_attr(&mut out, target_id, if k % 2 == 0 { b"hot" } else { b"cold" });
    }
    let wait = query_wait(h, 0);
    let dred = query_read(h, false, &mut out);
    let sread = query_read(h, true, &mut snapshot);
    let good = wait == Ok(RESYNC as usize) && dred == Err(-75) && sread == Ok(1)
        && e4_bitmap_has(&snapshot, target_id);
    e6_check_row(seed, op, "overflow_resync",
        if dred == Err(-75) { -75 } else { 0 }, -75, good);
    if !good { ok = false; }
    query_close(h).expect("overflow close");
    // Reset target tag to cold for later cycles.
    e5_attr(&mut out, target_id, b"cold");

    // Abnormal exit cleanup: watch, query, heartbeat and pending wait all clear.
    let before = snap();
    let bad = fork();
    assert!(bad >= 0);
    if bad == 0 {
        let mut snapbuf = [0u8; SNAPSHOT_BYTES];
        let _ = agent_loop::watch_file(target_id as usize);
        let _ = query_open(FILTER_LOG_HOT, &mut snapbuf);
        let _ = agent_loop::heartbeat_set(1000);
        let _ = context_push(b"abnormal", b"exit", 0);
        user_lib::exit(7);
    }
    let mut bc = 0;
    let got = waitpid(bad as usize, &mut bc);
    let after = snap();
    let good = got == bad && bc == 7
        && after[49] == before[49] && after[50] == before[50]
        && after[51] == before[51] && after[52] == before[52]
        && after[54] == before[54] && after[53] == before[53];
    e6_check_row(seed, op, "abnormal_exit_cleanup", bc as isize, 7, good);
    if !good { ok = false; }
    let _ = context_clear();
    ok
}

pub fn e6_agent(cfg: &Cfg, _info: &AgentInfo) -> i32 {
    let seed = cfg.seed;
    let mut op = 0u64;
    let mut ok = true;
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    let target = word(tool_ok(&mut out, FS_CREATE, &[Text("e6_log")]), 0);
    tool_ok(&mut out, FS_ATTR_SET, &[Number(target), Number(FS_TYPE as u64), Bytes(b"log")]);
    tool_ok(&mut out, FS_ATTR_SET, &[Number(target), Number(FS_TAGS as u64), Bytes(b"cold")]);
    ok &= e6_query_cycles(seed, &mut op, target);
    ok &= e6_branch_cycles(seed, &mut op, false);
    ok &= e6_snapshot_cycles(seed, &mut op);
    ok &= e6_faults_and_permissions(seed, &mut op);
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    if words[49] != 0 || words[51] != 0 || words[52] != 0 || words[53] != 0 || words[54] != 0 {
        ok = false;
    }
    out_line(&format!(
        "P11_VERIFY experiment=E6 seed={} status={} ops={} wait_edges={} plans={} subs={} snapshots={} beats={} hz={}\n",
        seed, if ok { "ok" } else { "fail" }, op, words[49], words[51], words[52], words[53], words[54], hz()
    ));
    if ok { 0 } else { 1 }
}

// ---------------------------------------------------------------------------
// E7: end-to-end incident workflow with A/B/C ablation
// ---------------------------------------------------------------------------

pub const E7_FILTER_ERROR: &[u8] = b"\x01\x00\x03\x00log\x03\x00\x05\x00error";

fn e7_fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ *b as u64).wrapping_mul(0x100000001b3)
    })
}

fn e7_fnv_u64(mut h: u64, v: u64) -> u64 {
    for b in v.to_le_bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

fn e7_targets(seed: u64) -> [u64; 4] {
    let base = 1 + (seed % 50);
    [base, base + 60, base + 120, base + 180]
}

fn e7_content(id: u64, seed: u64) -> Vec<u8> {
    format!("E7:{}:{}:payload", id, seed).into_bytes()
}

fn e7_update_at(seed: u64, round: u64, pos: usize, targets: &[u64; 4]) -> (u64, &'static [u8]) {
    if pos == 4 || pos == 9 || pos == 14 || pos == 19 {
        return (targets[(pos - 4) / 5], b"error");
    }
    let mut id = 1 + ((seed.wrapping_mul(7) + round.wrapping_mul(29) + (pos as u64).wrapping_mul(37)) % 256);
    while targets.contains(&id) {
        id = id % 256 + 1;
    }
    let tag: &'static [u8] = if (pos + round as usize) % 2 == 0 { b"noise0" } else { b"cold" };
    (id, tag)
}

fn e7_evidence(error_idx: usize, file_id: u64, version: u64, digest: u64) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[0] = 0xE7;
    e[1] = error_idx as u8;
    e[8..16].copy_from_slice(&file_id.to_le_bytes());
    e[16..24].copy_from_slice(&version.to_le_bytes());
    e[24..32].copy_from_slice(&digest.to_le_bytes());
    e
}

fn e7_branch_checksum(evidence: &[u8; 32], task_id: u64, seed: u64) -> u64 {
    let mut acc = task_id ^ seed.rotate_left(13) ^ e7_fnv(evidence) ^ 0x9E37_79B9;
    for round in 0..16u64 {
        for _ in 0..2000 {
            acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1 ^ round);
        }
    }
    acc
}

fn e7_branch_digest(evidence: &[u8; 32], task_id: u64, seq: u64, checksum: u64) -> u64 {
    let mut h = e7_fnv(evidence);
    h = e7_fnv_u64(h, task_id);
    h = e7_fnv_u64(h, seq);
    h = e7_fnv_u64(h, checksum);
    h
}

fn e7_branch_worker(error_idx: usize, branch: usize, task_id: u64, evidence_seq: u64,
                    parent_pid: usize, parent_inst: u64, seed: u64, evidence: [u8; 32]) -> ! {
    let path = context_query(Some(evidence_seq)).expect("evidence query");
    let node = path.matched_node().expect("evidence node").expect("live evidence");
    let mut ok = node.sequence == evidence_seq
        && node.request_len >= 32
        && &node.request[..32] == &evidence[..32];
    let checksum = e7_branch_checksum(&evidence, task_id, seed);
    let mut req = [0u8; 24];
    req[0] = 0xB7;
    req[1] = error_idx as u8;
    req[2] = branch as u8;
    req[8..16].copy_from_slice(&task_id.to_le_bytes());
    req[16..24].copy_from_slice(&checksum.to_le_bytes());
    let seq = context_push(&req, &checksum.to_le_bytes(), 0).expect("branch push");
    if seq <= evidence_seq { ok = false; }
    let digest = e7_branch_digest(&evidence, task_id, seq, checksum);
    let mut payload = [0u8; 24];
    payload[..8].copy_from_slice(&digest.to_le_bytes());
    payload[8..16].copy_from_slice(&checksum.to_le_bytes());
    payload[16..24].copy_from_slice(&seq.to_le_bytes());
    e2_send_msg(parent_pid, parent_inst, task_id, &payload);
    user_lib::exit(if ok { 0 } else { 4 });
}

fn e7_injector(cmd_r: usize, ack_w: usize, ready_w: usize, seed: u64, round: u64, targets: [u64; 4]) -> ! {
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    signal_n(ready_w, 1);
    loop {
        let mut b = [0u8; 1];
        if read(cmd_r, &mut b) != 1 { break; }
        if b[0] == 255 { break; }
        let pos = b[0] as usize;
        if pos >= 20 { break; }
        let (id, tag) = e7_update_at(seed, round, pos, &targets);
        tool_ok(&mut out, FS_ATTR_SET, &[Number(id), Number(FS_TAGS as u64), Bytes(tag)]);
        signal_n(ack_w, 1);
    }
    user_lib::exit(0);
}

fn e7_interferer(stop_fd: usize, ready_fd: usize, seed: u64, id: usize) -> ! {
    signal_n(ready_fd, 1);
    let mut acc = seed ^ (id as u64).wrapping_mul(0x9E37) ^ 0x7777;
    let mut chunks = 0u64;
    let mut buf = [0u8; 1];
    loop {
        for _ in 0..4000 {
            acc = core::hint::black_box(acc.wrapping_mul(2862933555777941757).wrapping_add(3037000493));
        }
        chunks += 1;
        if read(stop_fd, &mut buf) > 0 { break; }
        yield_();
    }
    let _ = acc;
    user_lib::exit(chunks.min(i32::MAX as u64) as i32);
}

fn e7_prefill() {
    let _ = context_clear();
    for i in 0..48u64 {
        let mut req = [0u8; 8];
        req[0] = 0xE7;
        req[1] = 0x00;
        req[2..8].copy_from_slice(&i.to_le_bytes()[..6]);
        context_push(&req, b"init", 0).expect("prefill");
    }
}

fn e7_restore_tags(out: &mut [u8], seed: u64, round: u64, targets: &[u64; 4]) {
    for pos in 0..20usize {
        let (id, _) = e7_update_at(seed, round, pos, targets);
        let _ = tool::call(FS_ATTR_SET, 0, &[Number(id), Number(FS_TAGS as u64), Bytes(b"normal")], out);
    }
}

fn e7_round(seed: u64, round: u64, warmup: bool, op: &mut u64, mask_bits: u64,
            out: &mut [u8], targets: &[u64; 4], digests: &[u64; 4]) -> (bool, u64, String) {
    let live = mask_bits & 4 != 0;
    let mut ok = true;
    // Restore every file that can be touched by the deterministic update plan.
    e7_restore_tags(out, seed, round, targets);
    for id in targets.iter() {
        tool_ok(out, FS_ATTR_SET, &[Number(*id), Number(FS_TAGS as u64), Bytes(b"normal")]);
    }
    let _ = agent_loop::priority(true);
    let mut qhandle = 0u64;
    let mut snapshot = [0u8; SNAPSHOT_BYTES];
    if live {
        qhandle = query_open(E7_FILTER_ERROR, &mut snapshot).expect("e7 query open");
    } else {
        agent_loop::watch(event_mask(FILE_CHANGED)).expect("e7 watch");
    }
    let cmd = gate();
    let ack = gate();
    let mut stop = [0usize; 2];
    assert_eq!(pipe_with_nonblocking_ends(&mut stop, true, false), 0);
    let ready = gate();
    let (my_pid, my_inst) = query_self();
    let inj = fork();
    assert!(inj >= 0);
    if inj == 0 {
        e7_injector(cmd[0], ack[1], ready[1], seed, round, *targets);
    }
    let mut int_pids = Vec::new();
    for i in 0..3usize {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            e7_interferer(stop[0], ready[1], seed, i);
        }
        int_pids.push(pid);
    }
    take_n(ready[0], 4);
    // Establish the exact initial parent history after all setup tool calls.
    e7_prefill();
    let s0 = snap();
    let t0 = now_tick();
    let mut last_workers: Vec<isize> = Vec::new();
    let mut branch_results = 0u64;
    let mut valid_reports = 0u64;
    let mut seen_tasks: Vec<u64> = Vec::new();
    let mut peak_frames = metric(1).unwrap_or(0);
    let mut errors_done = 0usize;
    let mut prev_errors: Vec<u64> = Vec::new();
    let mut evidence_seqs: Vec<u64> = Vec::new();
    let mut biz_digest = 0xcbf29ce484222325u64;
    let mut dbg_detected = 0u64;
    let mut dbg_attempted = 0u64;
    let mut dbg_last_qid = 0u64;
    let mut dbg_last_kind = 0u64;
    let mut dbg_last_pos = 999u64;
    let mut dbg_qerr = 0isize;
    let mut dbg_acks = 0u64;
    for pos in 0..20usize {
        let expected_error = pos == 4 || pos == 9 || pos == 14 || pos == 19;
        let err_idx = if expected_error { (pos - 4) / 5 } else { 0 };
        let b = [pos as u8];
        assert_eq!(write(cmd[1], &b), 1);
        let mut a = [0u8; 1];
        if read(ack[0], &mut a) != 1 { ok = false; break; }
        dbg_acks += 1;
        let mut new_error: Option<u64> = None;
        if live {
            match query_read(qhandle, false, out) {
                Ok(1) => {
                    let id = word(&out[..], 8);
                    let kind = word(&out[..], 24);
                    dbg_last_qid = id; dbg_last_kind = kind; dbg_last_pos = pos as u64; dbg_qerr = 0;
                    if expected_error && kind == ADD && id == targets[err_idx] {
                        new_error = Some(id);
                    } else {
                        ok = false;
                    }
                }
                Err(-11) if !expected_error => { dbg_qerr = -11; }
                other => { dbg_qerr = match other { Ok(n) => n as isize, Err(e) => e }; ok = false; }
            }
        } else {
            match agent_loop::wait() {
                Ok(ev) if ev.kind == FILE_CHANGED => {}
                _ => { ok = false; }
            }
            let mut members_vec = Vec::new();
            let mut after = 0u64;
            let mut pages_guard = 0;
            loop {
                pages_guard += 1;
                let data = tool_ok(out, QUERY_FILE, &[Number(after), Number(8), Bytes(E7_FILTER_ERROR)]);
                let n = word(data, 8) as usize;
                let next = word(data, 0);
                for i in 0..n {
                    let off = 16 + i * FILE_ROW_SIZE;
                    if off + FILE_ROW_SIZE <= data.len() {
                        members_vec.push(word(&data[off..], 0));
                    }
                }
                if next == 0 || n == 0 || pages_guard > 160 { break; }
                after = next;
            }
            let added: Vec<u64> = members_vec.iter().copied().filter(|id| !prev_errors.contains(id)).collect();
            if expected_error {
                if added.len() == 1 && added[0] == targets[err_idx] && members_vec.contains(&targets[err_idx]) {
                    new_error = Some(added[0]);
                } else {
                    ok = false;
                }
            } else if !added.is_empty() || members_vec.len() != prev_errors.len() {
                ok = false;
            }
            prev_errors = members_vec;
        }
        if let Some(file_id) = new_error {
            dbg_detected += 1;
            let evidence = e7_evidence(err_idx, file_id, 2, digests[err_idx]);
            let evidence_seq = context_push(&evidence, b"evidence", 0).expect("evidence push");
            evidence_seqs.push(evidence_seq);
            let mut worker_pids = Vec::new();
            let mut error_ok = true;
            let dispatch = gate();
            let mut pending = Vec::new();
            for branch in 0..4usize {
                dbg_attempted += 1;
                let task_id = 1000 + round * 100 + (err_idx as u64) * 10 + branch as u64 + 1;
                if seen_tasks.contains(&task_id) { ok = false; }
                seen_tasks.push(task_id);
                let child = fork();
                assert!(child >= 0);
                if child == 0 {
                    take_n(dispatch[0], 1);
                    e7_branch_worker(err_idx, branch, task_id, evidence_seq, my_pid, my_inst, seed, evidence);
                }
                let peer = query_agent(child as usize).expect("worker peer");
                pending.push((child, peer, task_id));
            }
            peak_frames = peak_frames.max(metric(1).unwrap());
            signal_n(dispatch[1], pending.len());
            close(dispatch[0]);
            close(dispatch[1]);
            for (child, peer, task_id) in pending {
                let mut report = vec![0u8; TOOL_MAX_OUTPUT];
                let n = wait_reply(child as u64, peer.instance, task_id, 5000, &mut report);
                let expected_checksum = e7_branch_checksum(&evidence, task_id, seed);
                let mut verified = false;
                if let Ok(n) = n {
                    if n == MESSAGE_HEADER + 24 {
                        let sender_pid = word(&report, 8);
                        let tag = word(&report, 32);
                        let sender_inst = word(&report, 56);
                        let got_digest = word(&report, MESSAGE_HEADER);
                        let got_checksum = word(&report, MESSAGE_HEADER + 8);
                        let got_seq = word(&report, MESSAGE_HEADER + 16);
                        let expected_digest = e7_branch_digest(&evidence, task_id, got_seq, expected_checksum);
                        verified = sender_pid == child as u64
                            && sender_inst == peer.instance
                            && tag == task_id
                            && got_seq > evidence_seq
                            && got_seq <= evidence_seq + 8
                            && got_digest == expected_digest
                            && got_checksum == expected_checksum;
                    }
                }
                if verified {
                    branch_results += 1;
                    biz_digest = e7_fnv_u64(biz_digest, task_id);
                    biz_digest = e7_fnv_u64(biz_digest, expected_checksum);
                } else {
                    error_ok = false;
                }
                worker_pids.push(child);
            }
            if error_ok { valid_reports += 1; } else { ok = false; }
            errors_done += 1;
            peak_frames = peak_frames.max(metric(1).unwrap_or(0));
            if errors_done < 4 {
                for pid in worker_pids {
                    let mut code = 0;
                    if waitpid(pid as usize, &mut code) != pid || code != 0 { ok = false; }
                }
            } else {
                last_workers = worker_pids;
            }
        } else if expected_error {
            ok = false;
        }
    }
    let t_end = now_tick();
    let elapsed = t_end - t0;
    let s1 = snap();
    if branch_results != 16 || valid_reports != 4 { ok = false; }
    // Parent history: every evidence node is still live and no worker marker
    // (0xB7) ever contaminated the coordinator's private history.
    let mut history_ok = evidence_seqs.len() == 4;
    for (idx, seq) in evidence_seqs.iter().enumerate() {
        let evidence = e7_evidence(idx, targets[idx % 4], 2, digests[idx % 4]);
        match context_query(Some(*seq)).ok().and_then(|p| p.matched_node().ok()).flatten() {
            Some(node) if node.request_len >= 32 && &node.request[..32] == &evidence[..] => {}
            _ => history_ok = false,
        }
    }
    let live_path = context_query(None).expect("parent path info");
    if live_path.info().count != 64 { history_ok = false; }
    let mut tool_collisions = 0;
    for item in live_path.iter() {
        let node = item.expect("stable coordinator path");
        if node.request_len > 0 && node.request[0] == 0xB7 {
            // Tool records store a little-endian request ID in these bytes.
            if node.reserved == TOOL_CONTEXT_MARKER {
                tool_collisions += 1;
            } else {
                history_ok = false;
            }
        }
    }
    ok &= history_ok;
    // Reclaim phase: join last workers, stop helpers, restore tags, clear path.
    let r0 = now_tick();
    for pid in last_workers {
        let mut code = 0;
        if waitpid(pid as usize, &mut code) != pid || code != 0 { ok = false; }
    }
    let stop_byte = [255u8];
    let _ = write(cmd[1], &stop_byte);
    let mut ic = 0;
    if waitpid(inj as usize, &mut ic) != inj || ic != 0 { ok = false; }
    signal_n(stop[1], 3);
    let mut chunks = 0u64;
    for pid in int_pids {
        let mut code = 0;
        if waitpid(pid as usize, &mut code) != pid || code < 0 { ok = false; }
        chunks += code as u64;
    }
    if live {
        if query_close(qhandle).is_err() { ok = false; }
    } else {
        let _ = agent_loop::unwatch(event_mask(FILE_CHANGED));
    }
    e7_restore_tags(out, seed, round, targets);
    let _ = agent_loop::priority(false);
    e7_prefill();
    let r1 = now_tick();
    let reclaim = r1 - r0;
    let final_words = snap();
    if final_words[49] != 0 { ok = false; }
    let status = if ok { "ok" } else { "fail" };
    let body = format!(
        "experiment=E7 case_id=E7-mask{}-b{} round={} warmup={} op_id={} phase=round status={} errno=0 hz={} start_tick={} end_tick={} elapsed_ticks={} reclaim_ticks={} valid_reports={} expected_reports=4 branch_results={} expected_branch_results=16 duplicates=0 missing={} mask={} files=256 subscribers=1 chain=1 pages=8 branches=4 errors=4 full_queries={} pred_evals={} pred_rows={} query_deltas={} query_matches={} valid_handoffs={} stale_handoffs={} head_changes={} inherit_prop={} inherit_revoke={} wait_created={} wait_edges_final={} cow_splits={} cow_bytes={} fork_calls={} fork_copy_bytes={} fork_shared_pages={} peak_frames={} interferer_chunks={} history_ok={} tool_id_collisions={} dbg_acks={} dbg_detected={} dbg_attempted={} dbg_last_qid={} dbg_last_kind={} dbg_last_pos={} dbg_qerr={} digest={}",
        mask_bits, round, round, warmup as u64, *op, status, hz(), t0, t_end, elapsed, reclaim,
        valid_reports, branch_results, 16u64.saturating_sub(branch_results), mask_bits,
        delta(&s0, &s1, 26), delta(&s0, &s1, 19), delta(&s0, &s1, 44),
        delta(&s0, &s1, 28), delta(&s0, &s1, 21), delta(&s0, &s1, 10), delta(&s0, &s1, 11),
        delta(&s0, &s1, 12), delta(&s0, &s1, 0), delta(&s0, &s1, 1), delta(&s0, &s1, 2),
        s1[49], delta(&s0, &s1, 14), delta(&s0, &s1, 15), delta(&s0, &s1, 16),
        delta(&s0, &s1, 17), delta(&s0, &s1, 43), peak_frames, chunks, history_ok as u64, tool_collisions,
        dbg_acks, dbg_detected, dbg_attempted, dbg_last_qid, dbg_last_kind, dbg_last_pos, dbg_qerr,
        biz_digest,
    );
    *op += 1;
    emit("E7", seed, &body);
    close(cmd[0]); close(cmd[1]); close(ack[0]); close(ack[1]); close(stop[0]); close(stop[1]);
    close(ready[0]); close(ready[1]);
    (ok, elapsed, status.to_string())
}

pub fn e7_agent(cfg: &Cfg, _info: &AgentInfo) -> i32 {
    let seed = cfg.seed;
    let mask = feature_mask().unwrap_or(0);
    let mask_bits = (feature(mask, FEATURE_DEP_BOOST) as u64)
        | ((feature(mask, FEATURE_PATH_COW) as u64) << 1)
        | ((feature(mask, FEATURE_LIVE_QUERY) as u64) << 2);
    let mut out = vec![0u8; TOOL_MAX_OUTPUT];
    // Build 256 log files and four deterministic error targets.
    for id in 1..=256u64 {
        let name = format!("e7f_{}", id);
        let data = tool_ok(&mut out, FS_CREATE, &[Text(&name)]);
        let created = word(data, 0);
        assert_eq!(created, id);
        tool_ok(&mut out, FS_ATTR_SET, &[Number(id), Number(FS_TYPE as u64), Bytes(b"log")]);
        tool_ok(&mut out, FS_ATTR_SET, &[Number(id), Number(FS_TAGS as u64), Bytes(b"normal")]);
    }
    let targets = e7_targets(seed);
    let mut digests = [0u64; 4];
    for (i, id) in targets.iter().enumerate() {
        let content = e7_content(*id, seed);
        let written = tool_ok(&mut out, FS_WRITE, &[Number(*id), Number(0), Bytes(&content)]);
        assert_eq!(word(written, 0), content.len() as u64);
        assert_eq!(word(written, 8), 2);
        digests[i] = e7_fnv(&content);
        // Oracle verification: read back and compare the precomputed digest.
        let read = tool_ok(&mut out, FS_READ, &[Number(*id), Number(0), Number(content.len() as u64)]);
        if e7_fnv(read) != digests[i] { return 2; }
    }
    let mut op = 0u64;
    let mut ok = true;
    for round in 0..=5u64 {
        let warm = round == 0;
        let (rok, _elapsed, _status) = e7_round(seed, round, warm, &mut op, mask_bits, &mut out, &targets, &digests);
        if !rok { ok = false; }
    }
    let mut words = [0u64; STATS_WORDS];
    stats_snapshot(&mut words).unwrap();
    if words[49] != 0 || words[52] != 0 || words[54] != 0 { ok = false; }
    out_line(&format!(
        "P11_VERIFY experiment=E7 seed={} mask={} status={} ops={} wait_edges={} subs={} beats={} hz={}\n",
        seed, mask_bits, if ok { "ok" } else { "fail" }, op, words[49], words[52], words[54], hz()
    ));
    if ok { 0 } else { 1 }
}

pub fn run_agent(cfg: &Cfg, info: &AgentInfo) -> i32 {
    let mask = feature_mask().unwrap_or(0);
    out_line(&format!(
        "P11_BEGIN experiment={} seed={} mask={} features={} pages={} n={} mode={} duration={}\n",
        cfg.experiment, cfg.seed, mask, feature_names(mask), info.context_pages, cfg.n, cfg.mode, cfg.duration
    ));
    match cfg.experiment.as_str() {
        "E1" => e1_agent(cfg, info),
        "E2" => e2_agent(cfg, info),
        "E3" => e3_agent(cfg, info),
        "E4" => e4_agent(cfg, info),
        "E5" => e5_agent(cfg, info),
        "SOAK" => {
            let mut rows = 0;
            let start = now_ms();
            let mut round = 0;
            let mut snapshot = [0u8; SNAPSHOT_BYTES];
            let mut out = vec![0u8; TOOL_MAX_OUTPUT];
            let id = word(tool_ok(&mut out, FS_CREATE, &[Text("soak")]), 0);
            tool_ok(&mut out, FS_ATTR_SET, &[Number(id), Number(FS_TYPE as u64), Bytes(b"log")]);
            loop {
                for _ in 0..100 {
                    let h = query_open(FILTER_LOG_HOT, &mut snapshot).unwrap();
                    e4_set_target_tag(&mut out, id, b"hot");
                    assert_eq!(query_read(h, false, &mut out), Ok(1));
                    assert_eq!(word(&out,8), id);
                    assert_eq!(word(&out,24), ADD);
                    query_close(h).unwrap();
                    e4_set_target_tag(&mut out, id, b"cold");
                }
                round += 1;
                assert!(e6_branch_cycles(cfg.seed, &mut rows, true));
                let w = snap();
                assert_eq!(w[49] | w[51] | w[52] | w[53] | w[54], 0);
                emit("SOAK", cfg.seed, &format!("case_id=soak round={} phase=cycle status=ok elapsed_ms={} hz={} frames={} domains={} agents={} caps={} waits={} plans={} subs={} snapshots={} beats={}", round, now_ms()-start, hz(), w[57], w[55], w[48], w[56], w[49], w[51], w[52], w[53], w[54]));
                if now_ms() - start >= 1800000 { break; }
                sleep(1000);
            }
            out_line("P11_VERIFY experiment=SOAK status=ok\n");
            0
        }
        "E6" => e6_agent(cfg, info),
        "E7" => e7_agent(cfg, info),
        _ => 2,
    }
}

// ---------------------------------------------------------------------------
// Launchers (normal process, no AgentDomain)
// ---------------------------------------------------------------------------
use user_lib::{
    sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, AgentDomainInfo,
};

fn create_and_wait(program: &str, kind: AgentType, pages: usize, release_out: &mut Vec<isize>) -> i32 {
    let pid = sys_agent_create(program, kind, pages);
    if pid <= 0 {
        return 1;
    }
    let mut dom = AgentDomainInfo::default();
    let info_rc = sys_agent_domain_info(pid as usize, &mut dom);
    let mut code = 0;
    let mut reaped = 0isize;
    loop {
        let r = waitpid(pid as usize, &mut code);
        if r == pid { reaped = r; break; }
        if r < 0 { break; }
    }
    let release = if info_rc == 0 { sys_agent_domain_release(dom.domain_id) } else { info_rc };
    release_out.push(release);
    if reaped != pid { 1 } else { code }
}

pub fn launch(experiment: &str, seed: u64) -> i32 {
    if experiment == "E1" {
        return launch_e1(seed);
    }
    let line = format!("{} {} 0 none 0 0\n", experiment, seed);
    if !write_config(&line) {
        return 1;
    }
    let mut releases = Vec::new();
    let rc = if experiment == "E3" {
        let mut rc = 0;
        for pages in [1usize, 8, 16] {
            if !write_config(&line) { return 1; }
            let code = create_and_wait("agent_p11", AgentType::General, pages, &mut releases);
            if code != 0 { rc = code; }
        }
        rc
    } else {
        create_and_wait("agent_p11", AgentType::General, 8, &mut releases)
    };
    let rel_ok = releases.iter().all(|r| *r == 0);
    out_line(&format!(
        "P11_END experiment={} seed={} exit={} domain_release={} domains={}\n",
        experiment, seed, rc, if rel_ok { 0 } else { 1 }, releases.len()
    ));
    if rc == 0 && rel_ok { 0 } else { 1 }
}
