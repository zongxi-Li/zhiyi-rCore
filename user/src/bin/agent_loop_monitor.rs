#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use user_lib::{
    AgentInfo, agent_loop as events,
    agent_runtime_abi::*,
    context_query, fork, get_time, kill, println, sleep, sys_agent_info,
    tool::{
        self, Argument,
        Argument::{Bytes, Number, Text},
    },
    waitpid,
};

type Outcome<T> = Result<T, isize>;

const PATROL_FILTERS: &[u8] =
    b"\x01\x00\x06\x00report\x03\x00\x0a\x00inspection\x07\x00\x09\x00scheduler";

fn field(data: &[u8], offset: usize) -> Outcome<u64> {
    le_u64(data, offset).ok_or(-5)
}

fn call<'a>(out: &'a mut [u8], id: u32, args: &[Argument<'_>]) -> Outcome<tool::Reply<'a>> {
    let reply = tool::call(id, 0, args, out)?;
    if reply.error != 0 {
        return Err(reply.error as isize);
    }
    Ok(reply)
}

fn exercise_wake(output: &mut [u8], trigger: u32, file_id: u64) -> Outcome<()> {
    let before = call(output, GET_RESOURCE_USAGE, &[])?;
    let wakeups = field(before.data, 56)?;
    let wait_ms = field(before.data, 64)?;
    let event = events::wait()?;
    assert_eq!(event.kind, trigger);
    if trigger == FILE_CHANGED {
        assert_eq!(event.source, file_id);
    }
    let query = call(output, QUERY_FILE, &[Number(0), Number(2), Bytes(PATROL_FILTERS)])?;
    assert_eq!(field(query.data, 8)?, 1);
    assert_eq!(field(query.data, 16)?, file_id);
    let sequence = query.context_sequence;
    let node = context_query(Some(sequence))?
        .matched_node()?
        .ok_or(-2isize)?;
    assert_eq!(node.reserved, TOOL_CONTEXT_MARKER);
    assert_eq!(le_u32(&node.request, 8), Some(QUERY_FILE));
    let after = call(output, GET_RESOURCE_USAGE, &[])?;
    let elapsed = field(after.data, 64)?.saturating_sub(wait_ms);
    assert!(elapsed > 0);
    assert_eq!(field(after.data, 56)?, wakeups + 1);
    let reason = if trigger == FILE_CHANGED {
        "file_changed"
    } else {
        "heartbeat"
    };
    println!(
        "LOOP_TRACE {} file={} wait_ms={} dispatches={} wakeups={} context_sequence={}",
        reason,
        file_id,
        elapsed,
        field(after.data, 48)?,
        field(after.data, 56)?,
        sequence
    );
    Ok(())
}

fn monitor(output: &mut [u8], file_id: u64) -> Outcome<()> {
    events::watch_file(file_id as usize)?;
    exercise_wake(output, FILE_CHANGED, file_id)?;
    events::unwatch(event_mask(FILE_CHANGED))?;
    events::watch(event_mask(HEARTBEAT))?;
    events::heartbeat_set(100)?;
    exercise_wake(output, HEARTBEAT, file_id)?;
    events::heartbeat_stop()
}

fn trigger_file_write(
    output: &mut [u8],
    pid: usize,
    file_id: u64,
    other_file: u64,
) -> Outcome<()> {
    let deadline = get_time() + 2000;
    let mut info = AgentInfo::default();
    loop {
        let status = sys_agent_info(pid, &mut info);
        if status < 0 {
            return Err(status);
        }
        if info.loop_state == 3 {
            break;
        }
        if get_time() >= deadline {
            return Err(-110);
        }
        sleep(10);
    }
    // A write to a different file in the same domain must leave the watcher asleep.
    call(output, FS_WRITE, &[Number(other_file), Number(0), Bytes(b"unrelated change")])?;
    let before = field(call(output, GET_RESOURCE_USAGE, &[])?.data, 48)?;
    let started = get_time();
    // Compare the watch with a 10 ms polling loop over the same idle window.
    for _ in 0..3 {
        sleep(10);
        let query = call(output, QUERY_FILE, &[Number(0), Number(2), Bytes(PATROL_FILTERS)])?;
        assert_eq!(field(query.data, 8)?, 0);
        let status = sys_agent_info(pid, &mut info);
        if status < 0 {
            return Err(status);
        }
        if info.loop_state != 3 {
            return Err(-5);
        }
    }
    let after = field(call(output, GET_RESOURCE_USAGE, &[])?.data, 48)?;
    let dispatches = after.saturating_sub(before);
    assert!(dispatches >= 3);
    println!(
        "LOOP_IDLE_COMPARE window_ms={} polls=3 poll_dispatches={} unrelated_file_ignored=true",
        get_time().saturating_sub(started),
        dispatches
    );
    call(
        output,
        FS_WRITE,
        &[Number(file_id), Number(0), Bytes(b"scheduler ready")],
    )?;
    Ok(())
}

fn run() -> Outcome<()> {
    let mut output = vec![0; TOOL_MAX_OUTPUT];
    let file = call(&mut output, FS_CREATE, &[Text("loop_patrol")])?;
    let file_id = field(file.data, 0)?;
    for (key, value) in [(FS_TYPE, &b"report"[..]), (FS_TAGS, &b"inspection"[..])] {
        call(
            &mut output,
            FS_ATTR_SET,
            &[Number(file_id), Number(u64::from(key)), Bytes(value)],
        )?;
    }
    let other = call(&mut output, FS_CREATE, &[Text("loop_unrelated")])?;
    let other_file = field(other.data, 0)?;
    let pid = fork();
    if pid < 0 {
        return Err(pid);
    }
    if pid == 0 {
        return monitor(&mut output, file_id);
    }
    let result = trigger_file_write(&mut output, pid as usize, file_id, other_file);
    if result.is_err() {
        let _ = kill(pid as usize, 1 << 9);
    }
    let mut code = 0;
    let waited = waitpid(pid as usize, &mut code);
    result?;
    if waited != pid || code != 0 {
        return Err(-10);
    }
    Ok(())
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(errno) => {
            println!("Agent Loop monitor failed: {}", errno);
            1
        }
    }
}
