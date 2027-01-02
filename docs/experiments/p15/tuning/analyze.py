"""Validate raw serial records, then compare paired cold-boot blocks."""
from collections import defaultdict
import csv
import hashlib
from pathlib import Path
import random
import re
import sys
from statistics import median

path = Path(sys.argv[1])
count = int(sys.argv[2])
assert count >= 1 and __debug__
expected = dict(chain=(8,255,8), diamond=(4,15,3), strict=(5,31,4),
                wide=(9,511,5), patrol=(7,2,5), delay=(8,255,8))
with (path/'samples.csv').open() as f:
    data = list(csv.DictReader(f))
assert len(data) == count*45
index = {}
hashes = []
def check_file(file):
    hashes.append(hashlib.sha256(file.read_bytes()).hexdigest()+'  '+str(file.relative_to(path)))
for file in ['samples.csv','sources.sha256','images.sha256','version','head','image-id']:
    check_file(path/file)
for b in range(count):
    for kernel in ['k','fast']:
        log = path/f'{b}-{kernel}'/'serial.log'
        check_file(log)
        text = log.read_text(errors='replace').replace('\r','')
        lines = re.findall(r'^ACG_SAMPLE (.*)$', text, re.M)
        timers = re.findall(r'PREP (\d+)\nE3_DELAY ticks=(\d+) misses=(\d+) hz=(\d+)', text)
        ends = re.findall(r'ACG_END case=(\w+) mode=(\w+) exit=0 domain_release=0', text)
        block = [r for r in data if int(r['block'])==b and r['kernel']==kernel]
        assert len(lines)==len(timers)==len(ends)==len(block)==(28 if kernel=='k' else 17)
        assert text.count('NEXT ')==(30 if kernel=='k' else 0)
        for r,line,timer,end in zip(block,lines,timers,ends):
            c,a = r['case'],r['mode']
            key = (b,kernel,c,a)
            assert key not in index and (c,a)==end
            size,result,rounds = expected[c]
            t = dict(field.split('=') for field in line.split())
            assert all(r[k]==t[k] for k in ('case','mode','spawned','result','waits','joins'))
            assert int(t['spawned'])==int(t['reaped'])==size and int(t['result'])==result
            assert int(t['committed'])==(1<<size)-1
            assert t['error']=='0' and t['ok']==t['balanced']==t['metrics']=='1'
            assert int(r['exchanges'])==(rounds if a=='host' else int(a=='pack'))
            prep,delay,misses,hz = map(int,timer)
            assert hz==int(t['hz']) and 0<prep<int(t['ticks']) and misses==int(r['misses'])
            for field,v in [('ms',1000*int(t['ticks'])/hz),('prep_ms',1000*prep/hz),('delivery_us',1e6*delay/hz)]:
                assert abs(float(r[field])-v)<1e-6
            index[key]=r
(path/'evidence.sha256').write_text('\n'.join(hashes)+'\n')
rng = random.Random(3462027)
results = []
def compare(test,c,base,trial,metric):
    def values(arm):
        kernel,mode = arm.split('/')
        return [float(index[b,kernel,c,mode][metric]) for b in range(count)]
    x,y = values(base),values(trial)
    d = [j-i for i,j in zip(x,y)]
    boot = sorted(median(rng.choices(d,k=len(d))) for _ in range(10000))
    results.append([test,c,base,trial,metric,count,median(x),median(y),median(d),
                    boot[249],boot[9749],sum(i<0 for i in d)])
for a,z in [('k/poll','k/b2'),('k/b2','k/hand'),('fast/b2','fast/hand')]:
    for m in ['delivery_us','ms','misses']:
        compare('E3','delay',a,z,m)
for c in list(expected)[:-1]:
    for mode in ['serial','b2','k']:
        for m in ['prep_ms','ms']:
            compare('E4',c,'k/'+mode,'fast/'+mode,m)
    for k in ['k','fast']:
        compare('E4',c,k+'/serial',k+'/b2','ms')
        compare('E6',c,k+'/b2',k+'/k','ms')
    compare('E6',c,'k/host','k/pack','ms')
    compare('E6',c,'k/pack','k/b2','ms')
with (path/'pairs.csv').open('w') as f:
    w=csv.writer(f)
    w.writerow('group graph baseline experiment metric blocks before after paired_delta low high lower_count'.split())
    w.writerows(results)
lines=['# E3、E4、E6 专项配对结果','',f'{count} 个配对块。差值为实验减基线，按块重采样 10,000 次。末列为实验值更低的块数。','']
for g in ['E3','E4','E6']:
    lines += ['## '+g,'','|图|基线 → 实验|指标|基线中位数|实验中位数|配对差|95% 区间|更低|','|---|---|---|---:|---:|---:|---:|---:|']
    for group,c,a,z,m,n,x,y,d,l,h,w in results:
        if group==g:
            lines.append(f'|{c}|{a} → {z}|{m}|{x:.3f}|{y:.3f}|{d:+.3f}|[{l:+.3f}, {h:+.3f}]|{w}|')
    lines.append('')
(path/'pairs.md').write_text('\n'.join(lines))
print('checked',len(data),'runs;',len(results),'comparisons;',sum(int(r['spawned']) for r in data),'workers')

