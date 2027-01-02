import csv
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'acg'))
import run

out = Path('/results')
with (out/'delay.csv').open('w') as file:
    writer = csv.writer(file)
    writer.writerow(['block','mode','delivery_us','misses'])
    for b in range(int(sys.argv[1])):
        print('E3',b)
        modes = ['poll','b2'][::(-1 if b%2 else 1)]
        commands = ['acg_bench chain '+a+' 1' for a in modes]
        for cmd,text in run.boot('/tmp/k.bin',Path('/tmp/k.img'),out/str(b),commands):
            mode = cmd.split()[2]
            assert 'exit=0 domain_release=0' in text and 'balanced=1 ok=1' in text, text[-1000:]
            assert 'spawned=8 reaped=8' in text and 'result=255 error=0' in text
            line, = [l for l in text.splitlines() if l.startswith('E3_DELAY ')]
            d = dict(t.split('=') for t in line.split()[1:])
            writer.writerow([b,mode,int(d['ticks'])*1e6/int(d['hz']),int(d['misses'])])
            file.flush()

