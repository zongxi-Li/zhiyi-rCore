"""Generate a paired-effect figure without third-party packages."""
import csv
from pathlib import Path
import sys

p = Path(sys.argv[1])
def load(folder):
    with (p/folder/'pairs.csv').open() as f:
        return list(csv.DictReader(f))

main, follow = load('main'),load('follow')
def pick(rows,metric,a,b):
    return [r for r in rows if (r['metric'],r['baseline'],r['experiment'])==(metric,a,b)]

panels=[
    ('E3   单条消息送达时间 · μs',pick(follow,'delivery_us','b2','hand')+pick(follow,'delivery_us','b2','slow')),
    ('E4   工作进程准备时间 · ms',pick(main,'prep_ms','k/b2','fast/b2')),
    ('E4   整图耗时 · ms',pick(main,'ms','k/b2','fast/b2')),
    ('E6   计划随命令传入后的图内耗时 · ms',pick(follow,'ms','host','inline')),
    ('E6   含命令发送与返回的耗时 · ms',pick(follow,'wall_ms','host','inline'))]
labels={'chain':'单链','wide':'宽图','diamond':'菱形','strict':'严格汇合','patrol':'巡检','hand':'每次让出','slow':'选择性让出'}
h=130+sum(65+39*len(r) for _,r in panels)
svg=[f'<svg xmlns="http://www.w3.org/2000/svg" width="1020" height="{h}" viewBox="0 0 1020 {h}">',
     '<rect width="100%" height="100%" fill="white"/><g font-family="Microsoft YaHei, sans-serif" font-size="17" fill="#163454">']
def text(x,y,value,extra=''):
    svg.append(f'<text x="{x}" y="{y}" {extra}>{value}</text>')
def line(x,y,end,v,c,w):
    svg.append(f'<path d="M{x} {y} L{end} {v}" stroke="{c}" stroke-width="{w}"/>')
text(35,40,'rCore 协作性能  /  配对中位差与 95% 区间','font-size="25" font-weight="bold"')
text(35,76,'每组 30 对。左侧更快，右侧更慢。各分图独立缩放，灰色表示区间包含零。')
y=93
for name,rows in panels:
    assert rows
    scale=272/max(abs(float(r[k])) for r in rows for k in ['low','high'])
    text(35,y+32,name,'font-weight="bold" font-size="19"')
    text(730,y+32,'差值  [95% 区间]')
    y+=65
    for r in rows:
        l,d,u=[float(r[k]) for k in ['low','paired_delta','high']]
        c='#007568' if u<0 else '#b2481c' if l>0 else '#718096'
        text(37,y+5,labels[r['experiment'] if r['graph']=='delay' else r['graph']])
        line(430,y-18,430,y+20,'#8a9bb0',1)
        line(430+l*scale,y,430+u*scale,y,c,4)
        svg.append(f'<circle cx="{430+d*scale}" cy="{y}" r="6" fill="{c}"/>')
        text(730,y+5,f'{d:+.2f}  [{l:+.2f}, {u:+.2f}]')
        y+=39
svg.append('</g></svg>')
(p/'effects.svg').write_text('\n'.join(svg))

