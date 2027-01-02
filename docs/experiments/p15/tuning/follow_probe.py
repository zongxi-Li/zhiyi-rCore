"""Reuse the exact baseline probe and add two experimental arms."""
from probe import edit

edit('mod','Hand, Pack,','Hand, Pack, Slow, Inline,')
edit('mod','"hand" => Self::Hand,','''"hand" => Self::Hand, "slow" => Self::Slow,
            text if text.starts_with("in-") => Self::Inline,''')
edit('worker','let ok = job.run(work, parent).is_ok();','''let selective = policy == Policy::Slow && jobs.len() == 1;
                    let start = if selective { get_time() } else { 0 };
                    let ok = job.run(work, parent).is_ok();''')
edit('worker','if ok && policy == Policy::Hand',
     'if ok && (policy == Policy::Hand || (selective && get_time() - start >= 10))')
edit('executor','fn execute(&mut self, work: &Workload<\'_>, policy: Policy)',
     "fn execute(&mut self, work: &Workload<'_>, policy: Policy, mode: &str)")
edit('executor','run.execute(&work, policy)', 'run.execute(&work, policy, mode)')
edit('executor','let mut state = work.graph.start();','''let mut state = work.graph.start();
        // Validate every batch before launching any worker. Never trust a
        // host-supplied dependency or allow the plan to skip a predecessor.
        if policy == Policy::Inline {
            let payload = mode.strip_prefix("in-").ok_or(-22isize)?;
            let mut check = work.graph.start();
            for group in payload.as_bytes().chunks(3) {
                if group.len() != 3 || check.round == 0 { return Err(-22); }
                let mut mask = 0u16;
                for &ch in group {
                    if !(65..81).contains(&ch) { return Err(-22); }
                    mask = mask * 16 + (ch - 65) as u16;
                }
                let expected = check.batch(true).iter().fold(0u16, |m,i| m | (1u16 << *i));
                if mask != expected { return Err(-22); }
                check.accept(mask).map_err(|_| -22isize)?;
            }
            if check.round != 0 { return Err(-22); }
        }''')

