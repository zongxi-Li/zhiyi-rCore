import csv
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'acg'))
import run

# Fixed host schedule, derived independently from the five DAGs.
batches = dict(chain=[1 << i for i in range(8)], diamond=[1,6,8],
               strict=[1,6,8,16], wide=[1,102,24,128,256], patrol=[1,14,16,32,64])
original = run.read_prompt
def prompt(proc, log, seconds):
    pending = bytearray()
    class Log:
        def write(self, data):
            global exchanges
            log.write(data)
            pending.extend(data)
            match = re.search(rb'NEXT (\d+) (\d+)!', pending)
            if match:
                assert mode == 'host'
                done, staged = map(int, match.groups())
                seq = batches[case]
                assert (done | staged) == sum(seq[:exchanges])
                mask = seq[exchanges]
                proc.stdin.write(bytes(65 + ((mask >> n) & 15) for n in (8,4,0)))
                proc.stdin.flush()
                exchanges += 1
                pending.clear()
        def flush(self):
            log.flush()
    return original(proc, Log(), seconds)

run.read_prompt = prompt
out = Path('/results')
def commands(block):
    global mode, case, exchanges
    for offset in range(5):
        case = list(batches)[(offset+block)%5]
        modes = ['serial','b2','k','host']
        if case in ('strict','chain'):
            modes.append('poll')
        pos = block % len(modes)
        for mode in modes[pos:] + modes[:pos]:
            exchanges = 0
            yield f'acg_bench {case} {mode} 1'

with (out/'samples.csv').open('w') as file:
    writer = csv.writer(file)
    writer.writerow('block case mode ms exchanges waits joins spawned result'.split())
    for block in range(int(sys.argv[1])):
        print('boot',block)
        for command, text in run.boot('/tmp/k.bin',Path('/tmp/k.img'),out/str(block),commands(block)):
            lines = [l for l in text.splitlines() if l.startswith('ACG_SAMPLE ')]
            assert len(lines)==1 and 'exit=0 domain_release=0' in text, text[-1200:]
            row = dict(t.split('=') for t in lines[0].split()[1:])
            assert row['case']==case and row['mode']==mode and row['spawned']==row['reaped']
            assert all(row[k] in ('1','true') for k in ('ok','balanced')), row
            assert exchanges == (len(batches[case]) if mode=='host' else 0)
            writer.writerow([block,case,mode,1e3*int(row['ticks'])/int(row['hz']),exchanges,
                             row['waits'],row['joins'],row['spawned'],row['result']])
            file.flush()

