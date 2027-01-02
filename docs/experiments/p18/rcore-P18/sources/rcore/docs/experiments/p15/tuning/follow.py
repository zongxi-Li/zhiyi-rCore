import csv
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'acg'))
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
                assert mode in ('host','pack')
                done, staged = map(int, match.groups())
                seq = batches[case]
                assert (done | staged) == sum(seq[:exchanges])
                masks = seq if mode=='pack' else [seq[exchanges]]
                proc.stdin.write(bytes(65 + ((mask >> n) & 15) for mask in masks for n in (8,4,0)))
                proc.stdin.flush()
                exchanges += 1
                pending.clear()
        def flush(self):
            log.flush()
    return original(proc, Log(), seconds)

run.read_prompt = prompt
out = Path('/results')


import time
def commands(block):
    global case,mode,exchanges,start
    for offset in range(6):
        case = (list(batches)+['delay'])[(offset+block)%6]
        modes = ['b2','slow','hand'] if case=='delay' else ['host','inline']
        pos = block%len(modes)
        for mode in modes[pos:] + modes[:pos]:
            exchanges = 0
            code = mode
            if mode=='inline':
                code = 'in-'+''.join(chr(65+((mask>>n)&15)) for mask in batches[case] for n in (8,4,0))
            cmd = f'acg_bench {case} {code} 1'
            start = time.perf_counter()
            yield cmd

with (out/'follow.csv').open('w') as file:
    w = csv.writer(file)
    w.writerow('block case mode ms wall_ms delivery_us exchanges'.split())
    for b in range(int(sys.argv[1])):
        print('follow',b)
        for cmd,text in run.boot('/tmp/k.bin',Path('/tmp/k.img'),out/str(b),commands(b)):
            wall = 1000*(time.perf_counter()-start)
            assert 'exit=0 domain_release=0' in text and 'balanced=1 ok=1' in text, text[-1000:]
            line, = [s for s in text.splitlines() if s.startswith('ACG_SAMPLE ')]
            t = dict(f.split('=') for f in line.split()[1:])
            delay, = re.findall(r'E3_DELAY ticks=(\d+)',text)
            assert t['case']==case and t['mode']==cmd.split()[2] and t['spawned']==t['reaped']
            assert exchanges==(len(batches[case]) if mode=='host' else 0)
            w.writerow([b,case,mode,1000*int(t['ticks'])/int(t['hz']),wall,1e6*int(delay)/int(t['hz']),exchanges])
            file.flush()
mode='invalid'
for cmd,text in run.boot('/tmp/k.bin',Path('/tmp/k.img'),out/'invalid',
                          ['acg_bench diamond in-AAC 1','acg_bench diamond in-AAB 1','acg_bench diamond in-AABAAGAAIAAB 1']):
    assert 'spawned=0 reaped=0' in text and 'error=-22' in text and 'domain_release=0' in text,text

