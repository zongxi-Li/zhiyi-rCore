#![no_std]
#![no_main]

extern crate alloc;

use alloc::{vec, vec::Vec};
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType,
    agent_runtime_abi::*,
    context_query, get_time, println, sleep, sys_agent_create, sys_agent_domain_info,
    sys_agent_domain_info_by_id, sys_agent_domain_release, sys_agent_info,
    tool::{
        self,
        Argument::{Number, Text},
    },
    waitpid, working_context,
};

fn number(data: &[u8], offset: usize) -> u64 {
    le_u64(data, offset).expect("complete kernel record")
}

fn tool_history(output: &mut [u8]) {
    let mut working = WorkingContextInfo::default();
    assert_eq!(working_context(&mut working), 0);
    assert!(working.size >= 4096);
    // Writable policy data is separate from the kernel-owned, read-only path.
    unsafe {
        let first = working.base as *mut u8;
        let last = (working.base + working.size - 1) as *mut u8;
        first.write_volatile(0x5a);
        last.write_volatile(0xa5);
        assert_eq!((first.read_volatile(), last.read_volatile()), (0x5a, 0xa5));
    }
    let initial = *context_query(None).unwrap().info();
    let tools = [QUERY_AGENT, GET_SYSTEM_STATUS, GET_RESOURCE_USAGE];
    for _ in 0..2 {
        for id in tools {
            let args = if id == QUERY_AGENT {
                &[Number(0)][..]
            } else {
                &[]
            };
            let reply = tool::call(id, 0, args, output).unwrap();
            assert_eq!((reply.tool, reply.error), (id, 0));
            assert!(reply.context_sequence >= initial.next_sequence);
        }
    }
    let path = context_query(None).unwrap();
    assert_eq!(path.info().count, initial.count + 6);
    for index in 0..6 {
        let slot = (path.info().head + initial.count + index) % path.info().capacity;
        let address = path.info().base + u64::from(slot) * u64::from(path.info().node_size);
        let node = unsafe { (address as *const user_lib::ContextNode).read_volatile() };
        assert_eq!(node.sequence, initial.next_sequence + u64::from(index));
        assert_eq!(node.reserved, TOOL_CONTEXT_MARKER);
        assert_eq!(le_u32(&node.request, 8), Some(tools[index as usize % 3]));
        assert_eq!(le_u32(&node.result, 0), Some(0));
    }
    assert_eq!(
        tool::call_named("unknown_tool", 0, &[], output)
            .unwrap()
            .error,
        -2
    );
    assert_eq!(
        tool::call(QUERY_AGENT, 0, &[Text("invalid")], output)
            .unwrap()
            .error,
        -22
    );
    assert!(matches!(
        tool::call(GET_SYSTEM_STATUS, 0, &[], &mut [0; 39]),
        Err(-105)
    ));
    println!(
        "TOOL_CONTEXT calls=6 tools=3 unknown=-2 invalid_type=-22 short_output=-105 working_rw=PASS"
    );
}

fn query_trace(output: &mut [u8], domain: &AgentDomainInfo, event: u32) -> Vec<u8> {
    let deadline = get_time() + 5000;
    loop {
        let reply = tool::call(
            READ_MONITOR_TRACE_CONTEXT,
            0,
            &[
                Number(domain.domain_id),
                Number(domain.generation),
                Number(u64::from(event)),
            ],
            output,
        )
        .unwrap();
        assert_eq!(reply.error, 0);
        if !reply.data.is_empty() {
            assert_eq!(reply.data.len(), MONITOR_TRACE_CONTEXT_RECORD_SIZE);
            return reply.data.to_vec();
        }
        assert!(get_time() < deadline, "Monitor trace deadline");
        sleep(10);
    }
}

fn verify_legacy_trace(domain: &AgentDomainInfo, event: u32, extended: &[u8]) {
    assert_eq!(READ_MONITOR_TRACE, 8);
    assert_eq!(MONITOR_TRACE_RECORD_SIZE, 104);
    let mut output = [0; 144];
    let reply = tool::call(
        READ_MONITOR_TRACE,
        0,
        &[
            Number(domain.domain_id),
            Number(domain.generation),
            Number(u64::from(event)),
        ],
        &mut output,
    )
    .unwrap();
    assert_eq!(reply.error, 0);
    assert_eq!(reply.data, &extended[..104]);
}

fn parallel_monitors(output: &mut [u8]) {
    let mut domains = [AgentDomainInfo::default(); 2];
    let mut pids = [0isize; 2];
    for index in 0..2 {
        pids[index] = sys_agent_create("agent_loop_monitor", AgentType::Monitor, 2);
        assert!(pids[index] > 0);
        assert_eq!(
            sys_agent_domain_info(pids[index] as usize, &mut domains[index]),
            0
        );
    }
    // Both independent Agent domains must still have live primary processes.
    for pid in pids {
        let mut info = AgentInfo::default();
        assert_eq!(sys_agent_info(pid as usize, &mut info), 0);
        assert_eq!(info.agent_type, AgentType::Monitor as u32);
    }
    assert_ne!(domains[0].domain_id, domains[1].domain_id);
    let mut actors = [0; 2];
    let mut files = [0; 2];
    for index in 0..2 {
        let changed = query_trace(output, &domains[index], FILE_CHANGED);
        let heartbeat = query_trace(output, &domains[index], HEARTBEAT);
        verify_legacy_trace(&domains[index], FILE_CHANGED, &changed);
        verify_legacy_trace(&domains[index], HEARTBEAT, &heartbeat);
        for (trace, wakeups) in [(&changed, 1), (&heartbeat, 2)] {
            assert_ne!(number(trace, 0), pids[index] as u64);
            assert_eq!(number(trace, 104), pids[index] as u64);
            assert_eq!(number(trace, 112), 1); // forked Domain member
            assert_eq!(number(trace, 120), domains[index].domain_id);
            assert_eq!(number(trace, 128), domains[index].generation);
            assert!(number(trace, 40) > number(trace, 32));
            assert_eq!(number(trace, 48), number(trace, 56)); // no dispatch while blocked
            assert!(number(trace, 72) > number(trace, 56));
            assert_eq!(number(trace, 64), wakeups);
            assert_eq!(number(trace, 88), 1);
            assert!(number(trace, 96) > 0 && number(trace, 136) > 0);
            assert!(number(trace, 144) >= number(trace, 40));
            assert_eq!(
                (number(trace, 152), number(trace, 160)),
                (u64::from(QUERY_FILE), 0)
            );
        }
        assert_eq!(number(&changed, 8), number(&heartbeat, 8));
        assert_eq!(number(&changed, 24), number(&changed, 80));
        assert_eq!(number(&changed, 80), number(&heartbeat, 80));
        assert!(number(&changed, 96) < number(&heartbeat, 96));
        actors[index] = number(&changed, 8);
        files[index] = number(&changed, 80);
        let mut code = -99;
        assert_eq!(waitpid(pids[index] as usize, &mut code), pids[index]);
        assert_eq!(code, 0);
        let mut done = AgentDomainInfo::default();
        assert_eq!(
            sys_agent_domain_info_by_id(domains[index].domain_id, &mut done),
            0
        );
        assert_eq!(
            (
                done.state,
                done.member_count,
                done.has_exit_code,
                done.last_exit_code
            ),
            (4, 0, 1, 0)
        );
        assert_eq!(query_trace(output, &domains[index], HEARTBEAT), heartbeat);
        let stale = tool::call(
            READ_MONITOR_TRACE_CONTEXT,
            0,
            &[
                Number(done.domain_id),
                Number(done.generation + 1),
                Number(u64::from(HEARTBEAT)),
            ],
            output,
        )
        .unwrap();
        assert_eq!(stale.error, -116);
        assert_eq!(sys_agent_domain_release(done.domain_id), 0);
        assert_eq!(sys_agent_domain_info_by_id(done.domain_id, &mut done), -2);
    }
    assert_ne!(actors[0], actors[1]);
    assert_ne!(files[0], files[1]);
    println!(
        "LOOP_PARALLEL agents=2 independent_domains=PASS blocked_dispatch=PASS wakeups=1,2 context=PASS stale=-116 release=PASS legacy_trace=PASS"
    );
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) == -22 {
        let pid = sys_agent_create("agent_acceptance", AgentType::General, 2);
        assert!(pid > 0);
        let mut domain = AgentDomainInfo::default();
        assert_eq!(sys_agent_domain_info(pid as usize, &mut domain), 0);
        let mut code = -99;
        assert_eq!(waitpid(pid as usize, &mut code), pid);
        assert_eq!(code, 0);
        assert_eq!(sys_agent_domain_release(domain.domain_id), 0);
        println!("[agent-acceptance] PASS");
    } else {
        let mut output = vec![0; TOOL_MAX_OUTPUT];
        tool_history(&mut output);
        parallel_monitors(&mut output);
    }
    0
}
