"""Supplementary E3 measurement. Use a separate image to isolate instrumentation."""
from instrument import edit

edit('workload','if matches!(self.name, "strict" | "sleepy") && id == 2 {',
     'if self.name == "chain" && id == 2 {')
edit('worker','parent.send(self.tag, &out)?;', '''
        let mut wire = [0u8;32];
        wire[..24].copy_from_slice(&out);
        wire[24..].copy_from_slice(&(collab::metric(2)? as u64).to_le_bytes());
        parent.send(self.tag, &wire)?;''')
edit('worker','MESSAGE_HEADER + 24','MESSAGE_HEADER + 32')
edit('worker','pub message: u64,','pub message: u64, pub latency: u64,')
edit('worker','Ok(Answer {','''Ok(Answer {
        latency: (collab::metric(2)? as u64).checked_sub(le_u64(data,24).ok_or(-5isize)?).ok_or(-5isize)?,''')
edit('worker','pub killed: usize,','pub killed: usize, pub misses: usize, pub latency: u64,')
edit('worker','Err(-11) if get_time() < end => yield_(),',
     'Err(-11) if get_time() < end => { counts.misses+=1; yield_(); },')
edit('worker','if join && let Some(phase) = &counts.phase {',
     '''for answer in &answers {
            if answer.job.id == 2 { counts.latency = answer.latency; }
        }
        if join && let Some(phase) = &counts.phase {''')
edit('executor','let c = &run.counts;', '''let c = &run.counts;
    println!("E3_DELAY ticks={} misses={} hz={}", c.latency, c.misses, hz);''')

edit('worker/pool','self.pending.clear();','''for answer in &answers {
            if answer.job.id == 2 { counts.latency = answer.latency; }
        }
        self.pending.clear();''')
