"""Instrument only the lab copy. Reuse P15's tag, reply and clock checks."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from micro import edit

edit('workload', '"chain" => Graph::new', '"chain" | "delay" => Graph::new')
edit('workload', 'if self.name == "chain" && id == 2 {',
     'if matches!(self.name, "delay" | "strict" | "sleepy") && id == 2 {')
edit('mod', 'Original, Serial, Host, Poll,', 'Original, Serial, Host, Poll, Hand, Pack,')
edit('mod', '"host" => Self::Host,', '"host" => Self::Host, "pack" => Self::Pack, "hand" => Self::Hand,')
edit('worker', 'job.run(work, parent).is_ok()', '''{
                    let ok = job.run(work, parent).is_ok();
                    if ok && policy == Policy::Hand { yield_(); }
                    ok
                }''')
edit('executor','if policy == Policy::Host {','''if matches!(policy, Policy::Host | Policy::Pack) {
                    if policy == Policy::Host || (state.committed == 0 && state.staged == 0) {''')
edit('executor','let mut mask = 0usize;', '''}
                    let mut mask = 0usize;''')
edit('worker','pub misses: usize,','pub setup_ticks: u64, pub misses: usize,')
edit('worker','let mut gate = [0; 2];','''let setup_start = collab::metric(2)?;
    let mut gate = [0; 2];''')
edit('worker','let signal = [1u8;', '''counts.setup_ticks += (collab::metric(2)? - setup_start) as u64;
        let signal = [1u8;''')
edit('executor','println!("E3_DELAY','''println!("PREP {}", c.setup_ticks);
    println!("E3_DELAY''')

