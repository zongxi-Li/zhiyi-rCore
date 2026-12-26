#![no_std]
#![no_main]

extern crate alloc;
use alloc::vec;
use user_lib::{
    agent_loop,
    agent_runtime_abi::*,
    collab::*,
    collab_abi::*,
    context_clear, context_push, context_query, context_rollback, fork, println, sleep,
    tool::{
        self, Argument,
        Argument::{Bytes, Number, Text},
    },
    waitpid,
};
type Result<T> = core::result::Result<T, isize>;
const FILTER: &[u8] = b"\x01\x00\x03\x00log\x03\x00\x05\x00error";

fn call<'a>(out: &'a mut [u8], tool: u32, args: &[Argument<'_>]) -> Result<&'a [u8]> {
    let reply = tool::call(tool, 0, args, out)?;
    if reply.error != 0 {
        return Err(reply.error as isize);
    }
    assert_ne!(reply.context_sequence, 0);
    Ok(reply.data)
}
fn word(data: &[u8], offset: usize) -> u64 {
    le_u64(data, offset).unwrap()
}
fn tag(out: &mut [u8], id: u64, value: &[u8]) -> Result<()> {
    call(
        out,
        FS_ATTR_SET,
        &[Number(id), Number(FS_TAGS as u64), Bytes(value)],
    )?;
    Ok(())
}
fn expect_delta(handle: u64, id: u64, kind: u64) -> Result<u64> {
    let mut buf = [0; DELTA_BYTES];
    assert_eq!(query_wait(handle, 2000)?, READY as usize);
    assert_eq!(query_read(handle, false, &mut buf[..8]), Err(-105));
    assert_eq!(query_read(handle, false, &mut buf)?, 1);
    assert_eq!(word(&buf, 8), id);
    assert_eq!(word(&buf, 24), kind);
    Ok(word(&buf, 0))
}
fn reap(pid: isize) {
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
}
// Three blocked edges. The last worker probes back to the root without
// blocking, so the cycle test also forces the entire chain to exist at once.
#[inline(never)]
fn chain(out: &mut [u8], root: (u64, u64), depth: u64) -> Result<()> {
    let me = call(out, QUERY_AGENT, &[Number(0)])?;
    let (pid, instance) = (word(me, 0), word(me, 8));
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        if depth > 1 {
            chain(out, root, depth - 1)?;
        } else {
            let deadline = user_lib::get_time() + 1500;
            loop {
                match wait_reply(root.0, root.1, 99, 0, out) {
                    Err(-35) => break,
                    Err(-11) if user_lib::get_time() < deadline => {
                        user_lib::yield_();
                    }
                    v => panic!("chain probe {:?}", v),
                }
            }
        }
        if let Ok(mask) = metric(4) {
            assert_eq!(stats()? >> 8, mask & 1);
        }
        call(
            out,
            SEND_MESSAGE,
            &[
                Number(pid),
                Number(instance),
                Number(100 + depth),
                Bytes(b"done"),
            ],
        )?;
        if let Ok(m) = stats() {
            assert_eq!(m >> 8, 0);
        }
        user_lib::exit(0);
    }
    let peer = call(out, QUERY_AGENT, &[Number(child as u64)])?;
    let key = word(peer, 8);
    assert_eq!(
        wait_reply(child as u64, key, 100 + depth, 3000, out)?,
        MESSAGE_HEADER + 4
    );
    reap(child);
    Ok(())
}

fn incident() -> Result<()> {
    let mut out = vec![0; TOOL_MAX_OUTPUT];
    let mut snapshot = [0; SNAPSHOT_BYTES];
    let me = call(&mut out, QUERY_AGENT, &[Number(0)])?;
    let (parent, instance) = (word(me, 0), word(me, 8));
    assert_eq!(wait_reply(parent, instance, 1, 1, &mut out), Err(-35));
    let id = word(call(&mut out, FS_CREATE, &[Text("incident")])?, 0);
    call(
        &mut out,
        FS_ATTR_SET,
        &[Number(id), Number(FS_TYPE as u64), Bytes(b"log")],
    )?;
    assert_eq!(query_open(&FILTER[..3], &mut snapshot), Err(-22));
    assert_eq!(query_open(FILTER, &mut snapshot[..8]), Err(-105));
    let h = query_open(FILTER, &mut snapshot)?;
    assert!(snapshot[16..].iter().all(|b| *b == 0));
    tag(&mut out, id, b"normal")?;
    assert_eq!(query_wait(h, 0), Err(-11));
    assert_eq!(query_wait(h, 10), Err(-110));
    let injector = fork();
    assert!(injector >= 0);
    if injector == 0 {
        assert_eq!(query_wait(h, 0), Err(-116));
        sleep(20);
        return tag(&mut out, id, b"error");
    }
    let add = expect_delta(h, id, ADD)?;
    reap(injector);
    call(
        &mut out,
        FS_WRITE,
        &[Number(id), Number(0), Bytes(b"timeout")],
    )?;
    let update = expect_delta(h, id, UPDATE)?;
    assert!(update > add);
    let query = call(&mut out, QUERY_FILE, &[Number(0), Number(8), Bytes(FILTER)])?;
    assert_eq!(word(query, 8), 1);
    assert_eq!(word(query, 16), id);
    println!("COLLAB_QUERY file={} add={} update={}", id, add, update);

    context_clear()?;
    for i in 0..48u8 {
        context_push(&[i], b"evidence", 0)?;
    }
    let before = context_query(None)?;
    let oldest = before.info().next_sequence - 48;
    agent_loop::priority(true)?;
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        // A zero-time probe cannot install a reverse dependency before the
        // parent has blocked. Wait for the actual edge, not an estimated delay.
        let deadline = user_lib::get_time() + 1500;
        loop {
            match wait_reply(parent, instance, 42, 0, &mut out) {
                Err(-35) => break,
                Err(-11) if user_lib::get_time() < deadline => {
                    user_lib::yield_();
                }
                other => panic!("unexpected reverse wait {:?}", other),
            }
        }
        let metrics = stats().ok();
        context_rollback(oldest + 2)?;
        assert_eq!(context_query(None)?.info().count, 3);
        for _ in 0..70 {
            context_push(b"private", b"branch", 0)?;
        }
        assert_eq!(context_query(None)?.info().count, 64);
        let data = call(&mut out, FS_READ, &[Number(id), Number(0), Number(32)])?;
        assert_eq!(data, b"timeout");
        if let Some(m) = metrics {
            println!("COLLAB_METRICS shared={} donations={}", m & 255, m >> 8);
        }
        for kind in [40, 41] {
            call(
                &mut out,
                SEND_MESSAGE,
                &[
                    Number(parent),
                    Number(instance),
                    Number(kind),
                    Bytes(b"timeout"),
                ],
            )?;
        }
        if let Ok(m) = stats() {
            assert_eq!(m >> 8, 0);
        }
        return Ok(());
    }
    let peer = call(&mut out, QUERY_AGENT, &[Number(child as u64)])?;
    let worker = word(peer, 8);
    assert_eq!(
        wait_reply(child as u64, worker + 1, 41, 0, &mut out),
        Err(-116)
    );
    let size = wait_reply(child as u64, worker, 41, 2000, &mut out)?;
    assert_eq!(&out[MESSAGE_HEADER..size], b"timeout");
    reap(child);
    // Unrelated reply survives precise consumption, even after the sender exits.
    assert_eq!(
        wait_reply(child as u64, worker, 40, 0, &mut out[..MESSAGE_HEADER]),
        Err(-105)
    );
    assert_eq!(
        wait_reply(child as u64, worker, 40, 0, &mut out)?,
        MESSAGE_HEADER + 7
    );
    assert_eq!(wait_reply(child as u64, worker, 40, 0, &mut out), Err(-32));
    assert_eq!(context_query(None)?.info().count, 49);
    for i in 0..48u64 {
        let info = context_query(Some(oldest + i))?;
        let node = info.matched_node()?.unwrap();
        assert_eq!(node.request[0], i as u8);
    }
    println!("COLLAB_BRANCH preserved=48 cycle=rejected reply=verified");
    tag(&mut out, id, b"normal")?;
    assert!(expect_delta(h, id, REMOVE)? > update);
    for i in 0..33 {
        tag(&mut out, id, if i % 2 == 0 { b"error" } else { b"normal" })?;
    }
    assert_eq!(query_wait(h, 0)?, RESYNC as usize);
    assert_eq!(query_read(h, false, &mut out), Err(-75));
    query_read(h, true, &mut snapshot)?;
    let bit = id as usize - 1;
    assert_ne!(snapshot[16 + bit / 8] & (1 << (bit % 8)), 0);
    assert_eq!(query_wait(h, 0), Err(-11));
    let mut extra = [0; 3];
    for item in &mut extra {
        *item = query_open(FILTER, &mut snapshot)?;
        assert_ne!(snapshot[16 + bit / 8] & (1 << (bit % 8)), 0);
    }
    assert_eq!(query_open(FILTER, &mut snapshot), Err(-28));
    call(&mut out, FS_REMOVE, &[Number(id)])?;
    expect_delta(h, id, REMOVE)?;
    for item in extra {
        expect_delta(item, id, REMOVE)?;
        query_close(item)?;
    }
    query_close(h)?;
    assert_eq!(query_close(h), Err(-116));
    for _ in 0..1000 {
        let handle = query_open(FILTER, &mut snapshot)?;
        assert!(snapshot[16..].iter().all(|b| *b == 0));
        query_close(handle)?;
    }
    chain(&mut out, (parent, instance), 3)?;
    println!("COLLAB_CPU handoffs={}", cpu(0, 0, 0)?[3]);
    println!("COLLAB_LIFECYCLE registrations=1000 chain=3");
    println!("COLLAB_VERIFY remove=ok resync=ok stale=ok");
    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    if let Err(e) = incident() {
        println!("COLLAB_ERROR {}", e);
        return 1;
    }
    0
}
