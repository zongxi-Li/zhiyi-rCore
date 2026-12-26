#![no_std]
#![no_main]
//! Destructive only to a fresh benchmark image: uses every AgentFS catalog slot.
extern crate alloc;
use alloc::{format, vec};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType,
    agent_runtime_abi::*,
    collab::*,
    collab_abi::*,
    println, sys_agent_create, sys_agent_domain_info, sys_agent_domain_release, sys_agent_info,
    tool::{
        self, Argument,
        Argument::{Bytes, Number, Text},
    },
    waitpid,
};

const FILTER: &[u8] = b"\x01\x00\x03\x00log\x03\x00\x03\x00hot";

fn call<'a>(out: &'a mut [u8], op: u32, args: &[Argument<'_>]) -> &'a [u8] {
    let r = tool::call(op, 0, args, out).unwrap();
    assert_eq!(r.error, 0);
    r.data
}
fn clock() -> usize {
    metric(2).unwrap()
}
fn attr(out: &mut [u8], id: u64, key: u8, val: &[u8]) {
    call(
        out,
        FS_ATTR_SET,
        &[Number(id), Number(key as u64), Bytes(val)],
    );
}
#[derive(Default)]
struct Timing {
    total: usize,
    write: usize,
    max_write: usize,
    read: usize,
    max_read: usize,
}
fn run(out: &mut [u8], n: usize, live: bool, time: &mut Timing) {
    let h = if live {
        query_open(FILTER, out).unwrap()
    } else {
        0
    };
    let start = clock();
    for i in 0..32 {
        let target = i % 4 == 0;
        let present = i % 8 < 4;
        let id = if target { n as u64 } else { i as u64 + 1 };
        let label: &[u8] = if target && present {
            b"hot"
        } else if i % 2 == 0 {
            b"cold"
        } else {
            b"normal"
        };
        let before = clock();
        attr(out, id, FS_TAGS, label);
        let after = clock();
        if live {
            let result = query_read(h, false, out);
            if target {
                assert_eq!(result, Ok(1));
                assert_eq!(le_u64(out, 8), Some(n as u64));
                assert_eq!(le_u64(out, 24), Some(if present { ADD } else { REMOVE }));
            } else {
                assert_eq!(result, Err(-11));
            }
        } else {
            let data = call(out, QUERY_FILE, &[Number(0), Number(8), Bytes(FILTER)]);
            assert_eq!(le_u64(data, 8), Some(present as u64));
            if present {
                assert_eq!(le_u64(data, 16), Some(n as u64));
            }
        }
        let end = clock();
        time.write += after - before;
        time.read += end - after;
        time.max_write = time.max_write.max(after - before);
        time.max_read = time.max_read.max(end - after);
    }
    time.total += clock() - start;
    if live {
        query_close(h).unwrap();
    }
}
fn bench() {
    let mut out = vec![0; TOOL_MAX_OUTPUT];
    let mut size = 0;
    for n in [64, 256, 512, 1024] {
        while size < n {
            size += 1;
            let name = format!("load_{}", size);
            let data = call(&mut out, FS_CREATE, &[Text(&name)]);
            assert_eq!(le_u64(data, 0), Some(size as u64));
            attr(&mut out, size as u64, FS_TYPE, b"log");
        }
        let mut sum = [Timing::default(), Timing::default()];
        for live in [false, true, true, false] {
            run(&mut out, n, live, &mut sum[live as usize]);
        }
        println!(
            "CATALOG_SAMPLE files={} hz={} updates=64 indexed_ticks={} live_ticks={} indexed_write={} indexed_read={} indexed_max_write={} indexed_max_read={} live_write={} live_read={} live_max_write={} live_max_read={}",
            n,
            metric(3).unwrap(),
            sum[0].total,
            sum[1].total,
            sum[0].write,
            sum[0].read,
            sum[0].max_write,
            sum[0].max_read,
            sum[1].write,
            sum[1].read,
            sum[1].max_write,
            sum[1].max_read
        );
    }
    let full = tool::call(FS_CREATE, 0, &[Text("overflow")], &mut out).unwrap();
    assert_eq!(full.error, -28);
    println!("CATALOG_VERIFY limit=1024 overflow=ok");
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut agent = AgentInfo::default();
    if sys_agent_info(0, &mut agent) == 0 {
        if stats().is_err() {
            println!("catalog requires collab-metrics");
            return 2;
        }
        bench();
        return 0;
    }
    let p = sys_agent_create("agent_catalog", AgentType::General, 1);
    assert!(p > 0);
    let mut d = AgentDomainInfo::default();
    assert_eq!(sys_agent_domain_info(p as usize, &mut d), 0);
    let mut code = 0;
    assert_eq!(waitpid(p as usize, &mut code), p);
    let release = sys_agent_domain_release(d.domain_id);
    println!("catalog exit={} domain_release={}", code, release);
    code
}
