"""Separate exploratory replication. Wall time includes the paced serial command."""
import csv
import hashlib
from pathlib import Path
import random
import re
import sys
from statistics import median

root = Path(sys.argv[1])
count = int(sys.argv[2])
assert __debug__ and count>0
seq = dict(chain=(8,255,8), diamond=(4,15,3), strict=(5,31,4),
           wide=(9,511,5), patrol=(7,2,5), delay=(8,255,8))
rows = list(csv.DictReader((root/'follow.csv').open()))
assert len(rows)==13*count
observed = {}
for b in range(count):
    text = (root/str(b)/'serial.log').read_text(errors='replace')
    samples = re.findall(r'^ACG_SAMPLE (.*)$',text,re.M)
    delays = re.findall(r'E3_DELAY ticks=(\d+) misses=(\d+) hz=(\d+)',text)
    assert len(delays)==len(samples)==text.count('exit=0 domain_release=0')==13
    assert text.count('NEXT ')==25
    for r,line,(delay,miss,hz) in zip(rows[b*13:b*13+13],samples,delays):
        c,a = r['case'],r['mode']
        t = dict(v.split('=') for v in line.split())
        size,result,steps=seq[c]
        assert b==int(r['block']) and t['case']==c
        assert (t['mode'].startswith('in-') if a=='inline' else t['mode']==a)
        assert int(t['spawned'])==int(t['reaped'])==size and int(t['result'])==result
        assert t['ok']==t['balanced']=='1' and t['error']==miss=='0'
        assert int(r['exchanges'])==(steps if a=='host' else 0)
        assert abs(float(r['ms'])-1000*int(t['ticks'])/int(hz))<1e-6
        assert abs(float(r['delivery_us'])-1e6*int(delay)/int(hz))<1e-6
        assert (b,c,a) not in observed and float(r['wall_ms'])>0
        observed[b,c,a]=r
bad=(root/'invalid/serial.log').read_text(errors='replace')
for token in ['spawned=0 reaped=0','error=-22','domain_release=0']:
    assert bad.count(token)==3
rng=random.Random(3462028)
lines=['# E3 与 E6 补测','',f'每组 {count} 个块，差值为实验减基线，区间为按启动块重采样的 95% 区间。','',
       '|图|基线 → 实验|指标|基线|实验|配对差|95% 区间|更低|','|---|---|---|---:|---:|---:|---:|---:|']
with (root/'pairs.csv').open('w') as f:
    table=csv.writer(f)
    table.writerow('graph baseline experiment metric blocks before after paired_delta low high lower_count'.split())
    for c in seq:
        modes = [('b2','slow'),('b2','hand')] if c=='delay' else [('host','inline')]
        for a,z in modes:
            for metric in (['delivery_us','ms'] if c=='delay' else ['ms','wall_ms']):
                x,y = [[float(observed[b,c,k][metric]) for b in range(count)] for k in [a,z]]
                delta=[j-i for i,j in zip(x,y)]
                boot=sorted(median(rng.choices(delta,k=count)) for _ in range(10000))
                u,v,d,l,h,w=median(x),median(y),median(delta),boot[249],boot[9749],sum(i<0 for i in delta)
                table.writerow([c,a,z,metric,count,u,v,d,l,h,w])
                lines.append(f'|{c}|{a} → {z}|{metric}|{u:.3f}|{v:.3f}|{d:+.3f}|[{l:+.3f}, {h:+.3f}]|{w}|')
(root/'pairs.md').write_text('\n'.join(lines)+'\n')
files = sorted(root.glob('*/serial.log'))+[root/f for f in ['follow.csv','version','head','image-id','images.sha256','sources.sha256']]
(root/'evidence.sha256').write_text(''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+str(p.relative_to(root))+'\n' for p in files))
print('checked',len(rows),'measurements and 3 rejected plans')

