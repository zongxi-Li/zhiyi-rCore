"""Recompute all comparisons from block records. Standard library only."""
import csv
import sys
import hashlib
import random
from pathlib import Path
from statistics import median
from collections import defaultdict

root = Path(__file__).resolve().parent
raw = Path(sys.argv[1])
n = int(sys.argv[2])
out = raw / 'analysis'
out.mkdir(exist_ok=True)
records = defaultdict(dict)
sources = []

def rows(path):
    sources.append(hashlib.sha256(path.read_bytes()).hexdigest()+'  '+path.name)
    with path.open(encoding='utf-8-sig') as f:
        return list(csv.DictReader(f))

def add(group, case, metric, block, arm, value):
    arms = records[group,case,metric,str(block)]
    assert arm not in arms
    arms[arm] = float(value)

p11 = root.parent/'p11/results/52841a889272/block_medians.csv'
for r in rows(p11):
    c, m = r['case_id'], r['metric']
    if c in ('E1-burn-B64-W1','E1-yield-B64-W1') and m in ('jain','b_pct'):
        add('E1', c[3:], m, r['block'], r['variant'], r['value'])
    if c in ['E3-P8-B4-d'+str(i) for i in [0,1,4,8]] and m in ('frames_written','elapsed_ms'):
        add('E2', c[3:], m, r['block'], r['variant'], r['value'])

boots = set()
hashes = defaultdict(set)
for r in rows(root/'p1417.csv'):
    case, arm, b = r['case'],r['policy'],r['block']
    assert r['boot'] not in boots and r['released']==r['launches']
    boots.add(r['boot'])
    extra = arm=='fixed' or case=='mixed'
    assert int(r['launches'])==5+int(extra)
    assert r['decision']==('accepted' if extra else 'skipped')
    hashes[b,case].add((r['report_sha256'],r['image']))
    for m in ['launches','elapsed_ms']:
        add('E5',case,m,b,arm,r[m])
assert len(boots)==24 and all(len(h)==1 for h in hashes.values())

checks = dict(chain=(8,255,8),strict=(5,31,4),wide=(9,511,5),diamond=(4,15,3),patrol=(7,2,5))
data = rows(raw/'samples.csv')
assert len(data)==22*n
for r in data:
    b,c,a = int(r['block']),r['case'],r['mode']
    size,res,batches = checks[c]
    assert 0<=b<n and int(r['spawned'])==size and int(r['result'])==res
    assert int(r['exchanges'])==(batches if a=='host' else 0)
    assert float(r['ms'])>0
    if a in ('poll','b2') and c in ('chain','strict'):
        for m in ['ms','waits']:
            add('E3',c,m,b,a,r[m])
    if a in ('serial','b2'):
        add('E4',c,'ms',b,a,r['ms'])
    if a in ('host','b2','k'):
        add('E6',c,'ms',b,a,r['ms'])

import re
for block in range(n):
    serial = raw/str(block)/'serial.log'
    text = serial.read_text(errors='replace').replace('\r','')
    lines = re.findall(r'^ACG_SAMPLE (.*)$',text,re.M)
    assert len(lines)==22 and text.count('exit=0 domain_release=0')==22
    for line,r in zip(lines,data[block*22:block*22+22]):
        t = dict(f.split('=') for f in line.split())
        assert all(t[k]==r[k] for k in ('case','mode','result','spawned','joins','waits'))
        assert int(r['block'])==block and t['spawned']==t['reaped']
        assert t['balanced']==t['ok']==t['metrics']=='1' and t['error']=='0'
        assert abs(float(r['ms'])-1000*int(t['ticks'])/int(t['hz']))<1e-8
if len(sys.argv)>3:
    delay = rows(Path(sys.argv[3])/'delay.csv')
    assert len(delay)==2*n
    for r in delay:
        assert 0<=int(r['block'])<n and float(r['delivery_us'])>0
        for m in ('delivery_us','misses'):
            add('E3','chain-delay',m,r['block'],r['mode'],r[m])

pairs = {'E1':[('flat','fair')], 'E2':[('copy','cow')], 'E3':[('poll','b2')],
         'E4':[('serial','b2')], 'E5':[('fixed','auto')], 'E6':[('host','b2'),('b2','k')]}
rng = random.Random(1417)
summary = []
for g,c,m in sorted({key[:3] for key in records}):
    blocks = [arms for key,arms in records.items() if key[:3]==(g,c,m)]
    assert len(blocks)==dict(E1=10,E2=10,E5=6).get(g,n)
    for a,z in pairs[g]:
        x,y = zip(*[(r[a],r[z]) for r in blocks])
        delta = [j-i for i,j in zip(x,y)]
        boot = sorted(median(rng.choices(delta,k=len(delta))) for _ in range(10000))
        summary.append([g,c,m,a,z,len(x),median(x),median(y),median(delta),boot[249],boot[9749]])
assert len(summary)==35+2*(len(sys.argv)>3), len(summary)
with (out/'summary.csv').open('w') as f:
    w = csv.writer(f)
    w.writerow('experiment case metric base trial blocks base_median trial_median paired_delta low high'.split())
    w.writerows(summary)
lines = ['# E1–E6 配对结果','', '差值为各块实验值减基线值后的中位数。区间按块重采样 10,000 次，种子 1417。耗时单位为 ms。','']
for g in pairs:
    lines += ['## '+g,'','|场景|指标|基线 → 实验|块数|基线|实验|差值|95% 区间|','|---|---|---|---:|---:|---:|---:|---:|']
    for e,c,m,a,z,k,x,y,d,l,h in summary:
        if g==e:
            lines.append(f'|{c}|{m}|{a} → {z}|{k}|{x:.4f}|{y:.4f}|{d:+.4f}|[{l:+.4f}, {h:+.4f}]|')
    lines.append('')
(out/'results.md').write_text('\n'.join(lines))
(out/'inputs.sha256').write_text('\n'.join(sources)+'\n')

chart = [t for t in summary if t[0] in ('E3','E4','E6') and t[2]=='ms']
height = 145 + 46*len(chart)
svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="1050" height="{height}" viewBox="0 0 1050 {height}">',
       '<rect width="100%" height="100%" fill="white"/><g font-family="sans-serif" fill="#163454">',
       '<text x="22" y="36" font-size="23" font-weight="bold">E3 · E4 · E6　配对耗时差与 95% 区间</text>',
       '<text x="22" y="70">实验组减基线组，单位 ms　｜　负值表示实验组更快　｜　每行独立启动块数 '+str(n)+'</text>']
scale = 305/max(max(abs(t[-2]),abs(t[-1])) for t in chart)
def line(x,y,u,v,color,width):
    svg.append(f'<path d="M{x} {y} L{u} {v}" stroke="{color}" stroke-width="{width}"/>')
for i,(e,c,m,a,z,k,x,y,d,l,h) in enumerate(chart):
    pos = 110 + 46*i
    color = '#006c62' if h < 0 else '#b74819' if l > 0 else '#67768c'
    line(22,pos+21,1030,pos+21,'#e6edf2',1)
    line(610,pos-23,610,pos+22,'#9aacbf',1)
    line(610+l*scale,pos,610+h*scale,pos,color,4)
    svg.append(f'<text x="22" y="{pos+5}">{e}　{c}　{a} → {z}</text><circle cx="{610+d*scale}" cy="{pos}" r="6" fill="{color}"/><text x="1020" y="{pos+5}" text-anchor="end">{d:+.2f}</text>')
svg.append(f'<text x="610" y="{height-12}" text-anchor="middle">0 ms</text></g></svg>')
(out/'paired.svg').write_text('\n'.join(svg))

