import csv
from pathlib import Path
root=Path(__file__).resolve().parent/'results'
rows=list(csv.DictReader((root/'main/pairs.csv').open()))
rows=[r for r in rows if r['metric']=='total' and r['trial']=='pool']
assert len(rows)==5
names={'chain':('单链',8,1),'wide':('宽图',9,4),'patrol':('文件巡检',7,3),'strict':('严格汇合',5,2),'diamond':('菱形',4,2)}
svg=['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1060 625" width="1060" height="625"><rect width="1060" height="625" fill="white"/><g font-family="Microsoft YaHei,sans-serif" fill="#163454" font-size="17">']
def label(x,y,s,attr=''):
    svg.append(f'<text x="{x}" y="{y}" {attr}>{s}</text>')
label(36,46,'单图内复用 Worker 的收益','font-weight="bold" font-size="28"')
label(36,82,'30 个独立启动块  ·  每块每项 3 轮  ·  单 hart RV64 QEMU')
label(36,127,'图 / 进程数')
label(194,127,'每节点新建（ms）','fill="#526980"')
label(445,127,'图内复用（ms）','fill="#00786D"')
label(893,127,'配对降幅')
for i,r in enumerate(rows):
    y=160+85*i
    name,old,new=names[r['case']]
    label(36,y+15,name,'font-weight="bold"')
    label(36,y+44,f'{old} → {new}')
    for j,(key,color) in enumerate([('before','#526980'),('after','#00786D')]):
        value=float(r[key])
        svg.append(f'<rect x="194" y="{y+28*j}" rx="3" width="{value*8.3}" height="19" fill="{color}"/>')
        label(205+value*8.3,y+16+28*j,f'{value:.2f}')
    label(893,y+31,f"{float(r['reduction_pct']):.1f}%",'font-weight="bold" font-size="22"')
label(36,601,'柱长为 Guest 总耗时中位数。降幅先在同一启动块内计算，再取中位数。')
svg.append('</g></svg>')
(root/'workers.svg').write_text('\n'.join(svg))

