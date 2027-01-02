import csv
import time
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'acg'))
import run

out=Path('/results')
with (out/'wake.csv').open('w') as f:
    w=csv.writer(f)
    w.writerow('block kernel mode run us ms waits'.split())
    for b in range(int(sys.argv[2]) if len(sys.argv)>2 else 0,int(sys.argv[1])):
        for kernel in (['k','y'] if b%2==0 else ['y','k']):
            print(b,kernel)
            modes=['b2','both'][::1 if b%4<2 else -1]
            cmds=['acg_bench chain '+mode+' 3' for mode in modes]
            def paced():
                for item in cmds:
                    time.sleep(0.08)
                    yield item
            for cmd,text in run.boot('/tmp/'+kernel+'.bin',Path('/tmp/k.img'),out/f'{b}-{kernel}',paced()):
                assert 'exit=0 domain_release=0' in text, text[-1200:]
                delays=[dict(v.split('=') for v in l.split()[1:]) for l in text.splitlines() if l.startswith('E3_DELAY ')]
                samples=[r for r in run.parse(text) if r['event']=='ACG_SAMPLE']
                assert len(samples)==len(delays)==3
                for d,r in zip(delays,samples):
                    assert r['result']==r['committed']==255 and r['ok']==r['balanced']==1 and r['error']==0
                    assert r['mode']==cmd.split()[2] and r['spawned']==r['reaped']==(8 if r['mode']=='b2' else 1)
                    assert d['misses']=='0' and int(d['ticks'])>0
                    w.writerow([b,kernel,r['mode'],r['run'],1e6*int(d['ticks'])/int(d['hz']),1000*r['ticks']/r['hz'],r['waits']])
                    f.flush()
