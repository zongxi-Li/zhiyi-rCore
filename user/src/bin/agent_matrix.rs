#![no_std]
#![no_main]
//! Three orthogonal measurements, same Guest code in all eight builds.
extern crate alloc;
use alloc::vec;
use user_lib::{
    agent_loop,
    agent_runtime_abi::*,
    close,
    collab::*,
    collab_abi::*,
    context_clear, context_push, fork, pipe, println, read,
    tool::{
        self, Argument,
        Argument::{Bytes, Number, Text},
    },
    waitpid, write, yield_,
};
fn call<'a>(out: &'a mut [u8], tool: u32, args: &[Argument<'_>]) -> &'a [u8] {
    let reply = tool::call(tool, 0, args, out).unwrap();
    assert_eq!(reply.error, 0);
    assert_ne!(reply.context_sequence, 0);
    reply.data
}
fn word(data: &[u8], offset: usize) -> u64 {
    le_u64(data, offset).unwrap()
}
fn join(pid: isize) {
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
}
fn gate() -> [usize; 2] {
    let mut fd = [0; 2];
    assert_eq!(pipe(&mut fd), 0);
    fd
}
fn take(fd: [usize; 2], n: usize) {
    assert_eq!(read(fd[0], &mut [0; 4][..n]), n as isize);
}
fn signal(fd: [usize; 2], n: usize) {
    assert_eq!(write(fd[1], &[1; 4][..n]), n as isize);
}
fn ticks() -> usize {
    metric(2).unwrap()
}

fn branches(cow: bool) -> (usize, usize, usize) {
    context_clear().unwrap();
    for _ in 0..48 {
        context_push(b"log", b"evidence", 0).unwrap();
    }
    let start = gate();
    let done = gate();
    let end = gate();
    let mut pids = [0; 4];
    let begin = ticks();
    for pid in &mut pids {
        *pid = fork();
        assert!(*pid >= 0);
        if *pid == 0 {
            take(start, 1);
            context_push(b"child", b"private", 0).unwrap();
            signal(done, 1);
            take(end, 1);
            user_lib::exit(0);
        }
    }
    let elapsed = ticks() - begin;
    let initial = metric(1).unwrap();
    signal(start, 4);
    take(done, 4);
    let written = metric(1).unwrap();
    signal(end, 4);
    for pid in pids {
        join(pid);
    }
    for f in [start, done, end].into_iter().flatten() {
        close(f);
    }
    assert_eq!(metric(1), Ok(8));
    assert_eq!((initial, written), if cow { (8, 12) } else { (40, 40) });
    (initial, written, elapsed)
}

// Keep competing jobs runnable across the worker's voluntary yields.
fn schedule(out: &mut [u8], boost: bool) -> usize {
    let me = call(out, QUERY_AGENT, &[Number(0)]);
    let (parent, instance) = (word(me, 0), word(me, 8));
    agent_loop::priority(true).unwrap();
    let mut pids = [0; 4];
    let gate = gate();
    for (i, pid) in pids.iter_mut().enumerate() {
        *pid = fork();
        assert!(*pid >= 0);
        if *pid == 0 {
            take(gate, 1);
            for j in 0..32 {
                let mut acc = j as u64;
                for _ in 0..12000 {
                    acc = core::hint::black_box(acc.wrapping_mul(17).wrapping_add(1));
                }
                core::hint::black_box(acc);
                yield_();
            }
            if i == 3 {
                assert_eq!(stats().unwrap() >> 8, boost as usize);
                call(
                    out,
                    SEND_MESSAGE,
                    &[Number(parent), Number(instance), Number(7), Bytes(b"ok")],
                );
            }
            user_lib::exit(0);
        }
    }
    let peer = call(out, QUERY_AGENT, &[Number(pids[3] as u64)]);
    let worker = word(peer, 8);
    let begin = ticks();
    signal(gate, 4);
    let n = wait_reply(pids[3] as u64, worker, 7, 5000, out).unwrap();
    let elapsed = ticks() - begin;
    assert_eq!(&out[MESSAGE_HEADER..n], b"ok");
    for pid in pids {
        join(pid);
    }
    for fd in gate {
        close(fd);
    }
    agent_loop::priority(false).unwrap();
    elapsed
}

fn queries(out: &mut [u8], live: bool) -> (usize, usize) {
    let filters = b"\x03\x00\x05\x00error";
    let file = word(call(out, FS_CREATE, &[Text("source")]), 0);
    let noise = word(call(out, FS_CREATE, &[Text("noise")]), 0);
    let h = if live {
        query_open(filters, out).unwrap()
    } else {
        agent_loop::watch(event_mask(FILE_CHANGED)).unwrap();
        0
    };
    let mut full = 0;
    let mut present = false;
    let begin = ticks();
    for i in 1..=24 {
        let expected = (i / 6) % 2 == 1;
        let target = if i % 6 == 0 { file } else { noise };
        let tag: &[u8] = if target == file && expected {
            b"error"
        } else {
            b"normal"
        };
        call(
            out,
            FS_ATTR_SET,
            &[Number(target), Number(FS_TAGS as u64), Bytes(tag)],
        );
        if live {
            match query_read(h, false, out) {
                Ok(1) => {
                    assert_eq!(word(out, 8), file);
                    assert_eq!(word(out, 24), if expected { ADD } else { REMOVE });
                    present = word(out, 24) == ADD;
                }
                Err(-11) => {}
                _ => panic!("unexpected delta"),
            }
        } else {
            assert_eq!(agent_loop::wait().unwrap().source, target);
            let result = call(out, QUERY_FILE, &[Number(0), Number(8), Bytes(filters)]);
            full += 1;
            present = word(result, 8) == 1;
            if present {
                assert_eq!(word(result, 16), file);
            }
        }
        assert_eq!(present, expected);
    }
    let elapsed = ticks() - begin;
    if live {
        query_close(h).unwrap();
    } else {
        agent_loop::unwatch(event_mask(FILE_CHANGED)).unwrap();
    }
    (full, elapsed)
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    let Ok(mask) = metric(4) else {
        println!("matrix requires collab-metrics");
        return 2;
    };
    let mut out = vec![0; TOOL_MAX_OUTPUT];
    let (initial, written, fork_ticks) = branches(mask & 2 != 0);
    let reply_ticks = schedule(&mut out, mask & 1 != 0);
    let (full, query_ticks) = queries(&mut out, mask & 4 != 0);
    println!(
        "COLLAB_SAMPLE mask={} hz={} initial={} written={} full={} fork_ticks={} reply_ticks={} query_ticks={}",
        mask,
        metric(3).unwrap(),
        initial,
        written,
        full,
        fork_ticks,
        reply_ticks,
        query_ticks
    );
    0
}
