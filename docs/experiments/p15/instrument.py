"""Only modify the throwaway build tree in lab.sh."""
from pathlib import Path
assert Path.cwd() == Path('/src') and Path('/.dockerenv').exists()
root = Path('user/src/acg')
def edit(file, old, new):
    path = root / (file + '.rs')
    text = path.read_text()
    assert text.count(old) == 1, old
    path.write_text(text.replace(old, new))

edit('mod', '    Original,', '    Original, Serial, Host, Poll,')
edit('mod', '"b1" => Self::Original,', '''"b1" => Self::Original,
            "serial" => Self::Serial, "host" => Self::Host, "poll" => Self::Poll,''')
edit('executor', 'state.batch(policy != Policy::Original)\n                };', '''
                state.batch(policy != Policy::Original)
                };
                if policy == Policy::Serial { ids.truncate(1); }
                if policy == Policy::Host {
                    println!("NEXT {} {}!", state.committed, state.staged);
                    let mut mask = 0usize;
                    for _ in 0..3 {
                        let digit = crate::console::getchar();
                        if !(65..81).contains(&digit) { return Err(-22); }
                        mask = mask * 16 + (digit - 65) as usize;
                    }
                    let expected = ids.iter().fold(0usize, |m, i| m | (1usize << *i));
                    if mask != expected { return Err(-22); }
                    ids.retain(|i| mask & (1 << *i) != 0);
                }''')
edit('worker', 'receive(job, child, remaining)', '''if policy == Policy::Poll {
                    loop {
                        match receive(job, child, 0) {
                            Err(-11) if get_time() < end => yield_(),
                            value => break value,
                        };
                    }
                } else { receive(job, child, remaining) }''')

