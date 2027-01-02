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

def commands(block, kernel):
    global mode, case, exchanges
    for offset in range(6):
        case = (list(batches)+['delay'])[(offset+block)%6]
        modes = ['serial','b2','k']
        if kernel=='k':
            modes += ['host','pack']
        if case=='delay':
            modes = ['poll','b2','hand'] if kernel=='k' else ['b2','hand']
        pos = block % len(modes)
        for mode in modes[pos:] + modes[:pos]:
            exchanges = 0
            yield f'acg_bench {case} {mode} 1'

with (out/'samples.csv').open('w') as file:
    writer = csv.writer(file)
    writer.writerow('block kernel case mode ms prep_ms exchanges waits joins spawned result delivery_us misses'.split())
    for block in range(int(sys.argv[1])):
        for kernel in (['k','fast'] if block%2==0 else ['fast','k']):
            print('boot',block,kernel)
            for command,text in run.boot('/tmp/'+kernel+'.bin',Path('/tmp/k.img'),out/f'{block}-{kernel}',commands(block,kernel)):
                samples = [l for l in text.splitlines() if l.startswith('ACG_SAMPLE ')]
                assert len(samples)==1 and 'exit=0 domain_release=0' in text, text[-1200:]
                r = dict(t.split('=') for t in samples[0].split()[1:])
                assert r['case']==case and r['mode']==mode and r['spawned']==r['reaped']
                assert r['ok']==r['balanced']==r['metrics']=='1' and r['error']=='0',r
                assert exchanges == (len(batches[case]) if mode=='host' else int(mode=='pack'))
                prep, = re.findall(r'PREP (\d+)',text)
                (delay,misses,hz), = re.findall(r'E3_DELAY ticks=(\d+) misses=(\d+) hz=(\d+)',text)
                assert int(hz)==int(r['hz'])>0
                writer.writerow([block,kernel,case,mode,1000*int(r['ticks'])/int(hz),1000*int(prep)/int(hz),
                                 exchanges,r['waits'],r['joins'],r['spawned'],r['result'],1e6*int(delay)/int(hz),misses])
                file.flush()

