#!/usr/bin/env python3
"""P15. Validate raw Guest data, including actual recipients, before timing."""
import argparse
from collections import Counter
from contextlib import closing
import json
from pathlib import Path
from statistics import median

from p14 import COUNTERS, DRAWS, SEED, compare, save
from run import ROOT, boot, check_fields, digest, parse, require

CASES = ('shallow', 'deep', 'flat', 'sleepy')
MODES = ('ko', 'kh', 'kw', 'kt')
ROUNDS = (1, 30, 32, 64)
VALUES = (1, 3, 5, 9, 17, 57, 127)
METRICS = ('graph_ms', 'phase_ms', 'arrival_ms', 'gap_ms', 'resume_ms', 'commit_ms')


def schedule(count):
    for variant in ('default', 'p13', 'p14'):
        yield variant, variant, ['acg_demo probe kw']
    yield 'checks', 'k', ['acg_demo probe kw']
    for block in range(count):
        commands = []
        for j in range(4):
            i = (block + j) % 4
            for offset in (0, 1, 3, 2):
                mode = MODES[(block + i + offset) % 4]
                commands.append(f'acg_bench {CASES[i]} {mode} 1')
        # Separate, order-balanced comparison of the two non-lending APIs.
        for mode in (('kn', 'ko') if block % 2 == 0 else ('ko', 'kn')):
            commands.append(f'acg_bench flat {mode} 1')
        yield f'block-{block + 1:02d}', 'k', commands


def probe(rows, enabled):
    require(len(rows) == 2, 'invalid probe stream')
    check_fields(rows[1], event='ACG_END', case='probe', mode='kw',
                 exit=int(not enabled), domain_release=0)
    if not enabled:
        check_fields(rows[0], event='ACG_ERROR', code=-38)
    else:
        check_fields(rows[0], event='ACG_PROFILE_PROBE', auth=1, bounds=1, stale=1,
                     partial=1, duplicate=1, timeout=1, replay=1, reaped=2, ok=1)


def verify_phase(t, sample, prior, messages):
    case, mode = sample['case'], sample['mode']
    check_fields(t, event='ACG_PHASE', run=sample['run'], case=case, mode=mode,
                 step=1, batch=30, prior=prior)
    q = [t[f'q{i}'] for i in range(4)]
    ids = [t[f'm{i}'] for i in range(4)]
    require(ids == messages, 'profile does not match consumed messages')
    order = sorted(range(4), key=lambda i: ids[i])
    require([q[i] for i in order] == sorted(q), 'inconsistent arrival order')
    check_fields(t, last=order[-1] + 1)
    start, release, checked = sample['start'], t['release'], t['checked']
    resumed, commit, missing = t['resumed'], t['commit'], t['missing']
    require(start <= release <= checked <= commit <= start + sample['ticks']
            and 0 <= missing <= 15, 'invalid measurement bounds')
    require((missing == 0) == (resumed == 0), 'spurious resume')
    end = resumed if missing else checked
    require(checked <= end <= commit, 'invalid resume')
    for i, tick in enumerate(q):
        if missing & (1 << i):
            require(checked <= tick <= end, 'missing reply outside wait')
        else:
            require(release <= tick <= checked, 'early reply outside release')
    check_fields(sample, plans=int(bool(missing)), join_blocks=int(bool(missing)))
    ranks = {'ko': [0] * 4, 'kh': [2, 2, 3, 3],
             'kw': [1, 16 if case == 'shallow' else 1, 16 if case == 'deep' else 1, 1],
             'kt': [int(i + 1 == prior) for i in range(4)]}[mode]
    pending = [i for i in range(4) if missing & (1 << i)]
    # Simulate the single slot in message-id order, never in Guest read order.
    grants = initial = 0
    if pending and mode != 'ko':
        holder = max(pending, key=ranks.__getitem__)
        initial = 1 << holder
        grants = 1
        for i in order:
            if i in pending:
                pending.remove(i)
                if i == holder and pending:
                    holder = max(pending, key=ranks.__getitem__)
                    grants += 1
    check_fields(t, initial=initial)
    check_fields(sample, grants=grants, returns=grants, refills=max(grants - 1, 0))
    scale = 1000 / sample['hz']
    last = max(q)
    return dict(phase_ms=(commit - release) * scale, arrival_ms=(last - release) * scale,
                gap_ms=(last - sorted(q)[-2]) * scale,
                resume_ms=(resumed - last) * scale if missing else None,
                commit_ms=(commit - end) * scale, last=t['last'], initial=initial,
                prior=prior, missing=missing)


def graph(rows, case, mode, run, prior, instances, ids):
    events = iter(rows)
    committed = 0
    messages = []
    for step, batch in enumerate(ROUNDS):
        check_fields(next(events), event='ACG_STEP', run=run, step=step,
                     round=batch, batch=batch, committed=committed)
        for i in range(7):
            if not batch & (1 << i):
                continue
            r = next(events)
            check_fields(r, event='ACG_NODE', run=run, step=step, node=chr(65 + i),
                         attempt=1, failed=0, value=VALUES[i],
                         tag=(run << 24) | (step << 16) | (i << 8) | 1)
            require(min(r['pid'], r['instance'], r['msg']) > 0 and r['instance'] not in instances
                    and r['msg'] not in ids, 'invalid worker identity or message')
            instances.add(r['instance'])
            ids.add(r['msg'])
            if step == 1:
                messages.append(r['msg'])
        committed |= batch
    s = next(events)
    check_fields(s, event='ACG_SAMPLE', case=case, mode=mode, run=run, steps=4, committed=127,
                 staged=0, cancelled=0, retries=0, spawned=7, reaped=7, killed=0, joins=1,
                 result=127, error=0, metrics=1, ok=1, balanced=1, pending_delta=0,
                 finished=s['waits'], revoke=s['boost'])
    require(s['hz'] > 0 and 0 <= s['join_blocks'] <= 1 and s['join_blocks'] <= s['waits'] <= 4,
            'invalid wait counts or clock')
    require(0 < s['ticks'] <= s['total_ticks'] and s['start'] > 0, 'invalid time')
    require(all(s[k] >= 0 for k in COUNTERS), 'negative counter')
    check_fields(s, plans=s['join_blocks'], returns=s['grants'])
    record = dict(case=case, mode=mode, graph_ms=1000*s['ticks']/s['hz'],
                  grants=s['grants'], refills=s['refills'], reaped=s['reaped'])
    if mode == 'kn':
        check_fields(s, grants=0, returns=0, refills=0)
    else:
        record.update(verify_phase(next(events), s, prior, messages))
    require(next(events, None) is None, 'extra events')
    return record, s


def validate(cmd, rows):
    _, case, mode, reps = cmd.split()
    require(case in CASES and mode in (*MODES, 'kn') and reps == '1', 'bad command')
    require(len(rows) == 27 - int(mode == 'kn'), 'wrong event count')
    check_fields(rows[-1], event='ACG_END', case=case, mode=mode, exit=0, domain_release=0)
    instances, ids = set(), set()
    warm, first = graph(rows[:13], case, 'ko', 1, 0, instances, ids)
    prior = warm['last'] if mode == 'kt' else 0
    test, second = graph(rows[13:-1], case, mode, 2, prior, instances, ids)
    require(first['hz'] == second['hz'] and first['start'] + first['ticks'] <= second['start'],
            'overlapping graphs or incompatible clock')
    return warm, test


def summarize(blocks):
    def paired(a, b, metric):
        def group(key):
            return [dict(median_ms=block[key][metric]) for block in blocks]
        return compare(group(b), group(a))

    groups, comparisons = {}, {}
    for case in CASES:
        for mode in MODES:
            key = f'{case}/{mode}'
            rows = [block[key] for block in blocks]
            group = dict(n=len(rows), blocked=sum(bool(r['missing']) for r in rows),
                         initial=dict(Counter(str(r['initial']) for r in rows)),
                         last=dict(Counter(str(r['last']) for r in rows)))
            for metric in METRICS:
                values = [r[metric] for r in rows if r[metric] is not None]
                group[metric] = median(values) if values else None
            groups[key] = group
            if mode != 'ko':
                require(any(r['initial'] for r in rows), f'no lending observed for {key}')
        for test, base in (('kw', 'kh'), ('kt', 'kh'), ('kh', 'ko'), ('kw', 'ko'), ('kt', 'ko')):
            for metric in ('phase_ms', 'graph_ms'):
                comparisons[f'{case}/{test}/{base}/{metric}'] = paired(
                    f'{case}/{test}', f'{case}/{base}', metric)
    comparisons['overhead/ko/kn/graph_ms'] = paired('overhead/ko', 'overhead/kn', 'graph_ms')
    primary = comparisons['shallow/kw/kh/phase_ms']
    gates = dict(enough_blocks=len(blocks) >= 8, balanced_order=len(blocks) % 4 == 0,
                 gain=primary['improvement_pct'] >= 5, lower=primary['ci95_pct'][0] > 0)
    rows = [r for block in blocks for r in block.values()]
    return dict(groups=groups, comparisons=comparisons, blocks=blocks, gates=gates,
                primary_passed=all(gates.values()), measured=len(rows),
                matrix=len(blocks)*16, reaped=sum(r['reaped'] for r in rows),
                grants=sum(r['grants'] for r in rows), refills=sum(r['refills'] for r in rows))


def execute(images, out, count):
    sessions = list(schedule(count))
    files = [images / (v + ext) for v in ('default', 'p13', 'p14', 'k') for ext in ('.bin', '.img')]
    files.append(ROOT / 'bootloader/rustsbi-qemu.bin')
    out.mkdir(parents=True, exist_ok=False)
    save(out / 'manifest.json', dict(harts=1, boots=sessions, primary='shallow/kw/kh/phase_ms',
                                    bootstrap_seed=SEED, draws=DRAWS,
                                    sha256={p.name: digest(p) for p in files},
                                    scripts={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')}))
    blocks, passed = [], 0
    with (out / 'events.jsonl').open('x') as events, (out / 'samples.jsonl').open('x') as samples:
        for name, variant, commands in sessions:
            session = boot(images / (variant + '.bin'), images / (variant + '.img'),
                           out / name, commands)
            block = {}
            with closing(session):
                for i, (cmd, output) in enumerate(session, 1):
                    meta = dict(boot=name, command_id=i, command=cmd)
                    try:
                        rows = list(parse(output))
                        for row in rows:
                            print(json.dumps(dict(**meta, **row)), file=events)
                        if name.startswith('block-'):
                            warm, test = validate(cmd, rows)
                            workload = test['case'] if i <= 16 else 'overhead'
                            key = workload + '/' + test['mode']
                            require(key not in block, f'duplicate {key}')
                            block[key] = test
                            for role, rec in [('calibration', warm), ('measurement', test)]:
                                print(json.dumps(dict(**meta, role=role, workload=workload, **rec)),
                                      file=samples)
                        else:
                            probe(rows, variant == 'k')
                    except (ValueError, KeyError, StopIteration) as exc:
                        raise RuntimeError(f'{meta}, see {out / name}/serial.log') from exc
                    passed += 1
            if name.startswith('block-'):
                require(len(block) == 18, 'incomplete block')
                blocks.append(block)
            print(f'PASS {name}: {len(commands)} commands', flush=True)
    require(len(blocks) == count and passed == 4 + count*18, 'incomplete experiment')
    summary = summarize(blocks)
    save(out / 'summary.json', dict(passed=passed, **summary))
    print(f'PASS {passed} commands, primary gates={summary["gates"]}')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--images', type=Path, required=True)
    cli.add_argument('--out', type=Path, required=True)
    cli.add_argument('--blocks', type=int, default=8)
    args = cli.parse_args()
    if args.blocks < 1:
        cli.error('blocks must be positive')
    execute(args.images.resolve(strict=True), args.out, args.blocks)
