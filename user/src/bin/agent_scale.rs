#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec;
use user_lib::{
    agent_loop as events,
    agent_runtime_abi::*,
    close,
    collab::*,
    collab_abi::*,
    fork, get_time, pipe, println, read,
    tool::{
        self, Argument,
        Argument::{Bytes, Number, Text},
    },
    waitpid, write,
};
const FILTER: &[u8] = b"\x03\x00\x05\x00error";
fn call<'a>(out: &'a mut [u8], id: u32, args: &[Argument<'_>]) -> &'a [u8] {
    let reply = tool::call(id, 0, args, out).unwrap();
    assert_eq!(reply.error, 0);
    reply.data
}
fn tag(out: &mut [u8], id: u64, v: &[u8]) {
    call(
        out,
        FS_ATTR_SET,
        &[Number(id), Number(FS_TAGS as u64), Bytes(v)],
    );
}
fn gate() -> [usize; 2] {
    let mut fd = [0; 2];
    assert_eq!(pipe(&mut fd), 0);
    fd
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut out = vec![0; TOOL_MAX_OUTPUT];
    let key = le_u64(call(&mut out, FS_CREATE, &[Text("signal")]), 0).unwrap();
    let noise = le_u64(call(&mut out, FS_CREATE, &[Text("noise")]), 0).unwrap();
    for n in [1usize, 4, 8, 16, 32, 64] {
        tag(&mut out, key, b"normal");
        let ready = gate();
        let done = gate();
        let mut children = vec![0isize; n];
        for (i, pid) in children.iter_mut().enumerate() {
            *pid = fork();
            assert!(*pid >= 0);
            if *pid != 0 {
                continue;
            }
            close(ready[0]);
            close(done[0]);
            events::watch_file(key as usize).unwrap();
            events::heartbeat_set(30000).unwrap();
            events::heartbeat_set(60000).unwrap();
            let query = if i < 16 {
                Some(query_open(FILTER, &mut out).unwrap())
            } else {
                None
            };
            assert_eq!(write(ready[1], &[1]), 1);
            let ev = events::wait().unwrap();
            let latency = (get_time() as u64).saturating_sub(ev.timestamp_ms);
            assert_eq!((ev.kind, ev.source), (FILE_CHANGED, key));
            if let Some(h) = query {
                assert_eq!(query_read(h, false, &mut out).unwrap(), 1);
                assert_eq!(le_u64(&out, 8), Some(key));
                assert_eq!(le_u64(&out, 24), Some(ADD));
                if let Ok(count) = metric(6) {
                    assert_eq!(count, 1);
                }
                // Half the readers deliberately leave cleanup to exit.
                if i % 2 == 0 {
                    query_close(h).unwrap();
                }
            }
            if i % 2 == 1 {
                events::heartbeat_stop().unwrap();
            }
            assert_eq!(write(done[1], &[latency.min(255) as u8]), 1);
            return 0;
        }
        close(ready[1]);
        close(done[1]);
        let mut samples = vec![0; n];
        assert_eq!(read(ready[0], &mut samples), n as isize);
        if let Ok(plans) = metric(5) {
            assert_eq!(plans, 1);
        }
        let start = get_time();
        for i in 0..16 {
            tag(&mut out, noise, if i % 2 == 0 { b"info" } else { b"other" });
        }
        let noise_ms = get_time() - start;
        if let Ok(count) = metric(6) {
            assert_eq!(count, 0);
        }
        tag(&mut out, key, b"error");
        assert_eq!(read(done[0], &mut samples), n as isize);
        close(ready[0]);
        close(done[0]);
        for pid in children {
            let mut code = 0;
            assert_eq!(waitpid(pid as usize, &mut code), pid);
            assert_eq!(code, 0);
        }
        if let Ok(plans) = metric(5) {
            assert_eq!(plans, 0);
            assert_eq!(metric(1), Ok(8));
        }
        samples.sort_unstable();
        println!(
            "SCALE_SAMPLE agents={} queries={} noise_ms={} p95_ms={} max_ms={}",
            n,
            n.min(16),
            noise_ms,
            samples[(95 * n).div_ceil(100) - 1],
            samples[n - 1]
        );
    }
    println!("SCALE_VERIFY stages=6 peak=64");
    0
}
