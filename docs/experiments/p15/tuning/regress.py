"""Check the same images after all timed tests finish."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]/'acg'))
import run

checks = {
    'forktest_simple': 'exit code = 100',
    'forktest': 'forktest pass.',
    'context_smoke': '[context-smoke] PASS',
    'acg_bench strict b2 1': 'exit=0 domain_release=0',
    'acg_bench wide k 1': 'exit=0 domain_release=0',
}
for kernel in ['k','fast']:
    for cmd,text in run.boot('/tmp/'+kernel+'.bin',Path('/tmp/k.img'),Path('/results/check-'+kernel),checks):
        assert checks[cmd] in text, text[-1000:]
        if cmd.startswith('acg_bench'):
            assert 'balanced=1 ok=1' in text
        print(kernel,cmd,'PASS')

