"""Paired bootstrap over independent boot blocks, not repeated invocations."""
from pathlib import Path
from statistics import median
import csv
import hashlib
import random
import re
import sys

base = Path(sys.argv[1])
n = int(sys.argv[2])
assert __debug__ and n>0
wake = (base/'wake.csv').is_file()
modes = ['b2','cache','pool','both']
cases = dict(chain=(8,1,255),diamond=(4,2,15),strict=(5,2,31),wide=(9,4,511),patrol=(7,3,2))
data = {}
csv_path = base/('wake.csv' if wake else 'samples.csv')
rows = list(csv.DictReader(csv_path.open()))
assert len(rows)==n*(12 if wake else 60)
for row in rows:
    key=(int(row['block']),row.get('kernel',''),row.get('case','chain'),row['mode'],int(row['run']))
    assert key not in data
    data[key]=row
workers = 0
for b in range(n):
    for k in (['k','y'] if wake else ['']):
        log=base/(f'{b}-{k}' if k else str(b))/'serial.log'
        text=log.read_text(errors='replace')
        lines=re.findall('^ACG_SAMPLE (.*)$',text,re.M)
        assert len(lines)==(6 if wake else 60)
        assert text.count('exit=0 domain_release=0')==len(lines)//3
        delays=re.findall(r'E3_DELAY ticks=(\d+) misses=0 hz=(\d+)',text)
        assert len(delays)==(len(lines) if wake else 0)
        seen=set()
        for i,line in enumerate(lines):
            t=dict(item.split('=') for item in line.split())
            c,a=t['case'],t['mode']
            key=(b,k,c,a,int(t['run']))
            assert key not in seen
            seen.add(key)
            r=data[key]
            size,width,result=cases[c]
            assert int(t['committed'])==(1<<size)-1 and int(t['result'])==result
            assert t['error']=='0' and t['balanced']==t['ok']==t['metrics']=='1'
            assert int(t['spawned'])==int(t['reaped'])==(width if a in ('both','pool') else size)
            workers+=int(t['spawned'])
            if wake:
                ticks,hz=map(int,delays[i])
                assert ticks>0 and abs(float(r['us'])-1e6*ticks/hz)<1e-6
                assert abs(float(r['ms'])-1e3*int(t['ticks'])/hz)<1e-6
            else:
                assert all(t[f]==r[f] for f in r if f!='block')
if not wake:
    text=(base/'checks/serial.log').read_text(errors='replace')
    assert text.count('exit=0 domain_release=0')==4
    assert 'error=-125' in text and 'committed=1 ' in text
rng=random.Random(20270102)
out=[]
def val(b,c,a,m):
    kernel,mode=a.split('/') if wake else ('',a)
    def one(i):
        r=data[b,kernel,c,mode,i]
        if wake: return float(r[m])
        field='ticks' if m=='graph' else 'total_ticks'
        return 1e3*int(r[field])/int(r['hz'])
    if m=='warm': return median([one(2),one(3)])
    if m=='cold': return one(1)
    return median([one(i) for i in range(1,4)])
def pair(c,a,z,m):
    x,y=[[val(b,c,v,m) for b in range(n)] for v in (a,z)]
    d=[j-i for i,j in zip(x,y)]
    pct=[100*(i-j)/i for i,j in zip(x,y)]
    boot=sorted(median(rng.choices(d,k=n)) for _ in range(10000))
    out.append([c,a,z,m,n,median(x),median(y),median(d),boot[249],boot[9749],median(pct),sum(t<0 for t in d)])
if wake:
    for a in ('b2','both'):
        for m in ('us','ms'):
            pair('chain','k/'+a,'y/'+a,m)
else:
    for c in cases:
        for a,z in [('b2','pool'),('b2','cache'),('pool','both'),('b2','both')]:
            for m in ('total','graph','cold','warm'):
                pair(c,a,z,m)
with (base/'pairs.csv').open('w') as f:
    w=csv.writer(f)
    w.writerow('case baseline trial metric n before after delta low high reduction_pct faster'.split())
    w.writerows(out)
lines=['# '+('内核回复后让出' if wake else '进程复用与计划缓存'),'',
       '每块内先取中位数，再计算配对差和相对降幅。差值为实验减基线。时间单位为 ms，us 行为微秒。','']
for metric in (['us','ms'] if wake else ['total','graph','cold','warm']):
    lines += ['## '+metric,'','|负载|策略|基线|实验|差值|95% 区间|降幅|更快块数|','|---|---|---:|---:|---:|---:|---:|---:|']
    for c,a,z,m,num,x,y,d,l,h,p,w in out:
        if m==metric:
            lines.append(f'|{c}|{a} → {z}|{x:.3f}|{y:.3f}|{d:+.3f}|[{l:+.3f}, {h:+.3f}]|{p:.1f}%|{w}/{num}|')
    lines.append('')
(base/'pairs.md').write_text('\n'.join(lines))
files=sorted(base.glob('*/serial.log'))+[csv_path]+[base/f for f in ('image-id','head','images.sha256','sources.sha256','version')]
(base/'evidence.sha256').write_text(''.join(hashlib.sha256(f.read_bytes()).hexdigest()+'  '+str(f.relative_to(base))+'\n' for f in files))
print(len(rows),'samples;',workers,'workers;',len(out),'contrasts')
