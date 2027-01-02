"""Paired cold boots. Repeat within a command only to test cache hits."""
import csv
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2]/'acg'))
import run

out = Path('/results')
cases = {'chain':(8,1,255),'diamond':(4,2,15),'wide':(9,4,511),'strict':(5,2,31),'patrol':(7,3,2)}
modes = ['b2','cache','pool','both']
def commands(b):
    for i in range(5):
        case = list(cases)[(i+b)%5]
        for j in range(4):
            yield f'acg_bench {case} {modes[(b+i+j)%4]} 3'

def boot(name,cmds):
    return run.boot('/tmp/k.bin',Path('/tmp/k.img'),out/name,cmds,timeout=15)

def parse(text,reps):
    rows = [r for r in run.parse(text) if r['event']=='ACG_SAMPLE']
    assert len(rows)==reps and 'exit=0 domain_release=0' in text, text[-1500:]
    for r in rows:
        assert r['metrics']==r['balanced']==r['ok']==1 and r['spawned']==r['reaped'],r
    return rows

for cmd,text in boot('checks',['acg_bench chain pool 1','acg_bench wide both 1','acg_bench failure both 1','acg_bench patrol both 2']):
    print(cmd)
    for row in parse(text,int(cmd.split()[-1])):
        if row['case']=='failure':
            assert row['error']==-125 and row['committed']==1 and row['reaped']==2
with (out/'samples.csv').open('w') as f:
    fields = 'case mode run ticks total_ticks hz spawned reaped result committed waits'.split()
    w = csv.writer(f)
    w.writerow(['block']+fields)
    for b in range(int(sys.argv[1])):
        print('boot',b)
        for cmd,text in boot(str(b),commands(b)):
            _,case,mode,_ = cmd.split()
            size,width,result = cases[case]
            for i,r in enumerate(parse(text,3),1):
                assert r['case']==case and r['mode']==mode and r['run']==i
                assert r['spawned']==(width if mode in ('pool','both') else size)
                assert r['error']==0 and r['result']==result and r['committed']==(1<<size)-1
                w.writerow([b]+[r[k] for k in fields])
                f.flush()
