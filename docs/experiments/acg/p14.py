#!/usr/bin/env python3
"""Paired P14 cold boots and Guest-only scheduler checks (Python 3.8+)."""
import argparse
from contextlib import closing
import json
import math
from pathlib import Path
import random
from statistics import median

from run import (BENCH, ERRORS, ROOT, ROUNDS, boot, check_fields, digest, parse,
                 require, validate, validate_sample)

MODES = ('k0', 'kn', 'kf', 'kp')
WEIGHTS = {'fair': 1, 'fair2': 2}
CASES = (*BENCH, *WEIGHTS)
PAIRS = (('kp', 'k0'), ('kn', 'k0'), ('kf', 'kn'), ('kp', 'kf'))
COUNTERS = ('spawned', 'reaped', 'joins', 'join_blocks', 'waits', 'finished',
            'requeues', 'boost', 'revoke', 'plans', 'grants', 'returns', 'refills')
SEED = 1409
DRAWS = 10000


def schedule(blocks):
    for variant in ('default', 'p13'):
        yield variant, variant, [f'acg_demo wide {m}' for m in MODES]
    checks = ['acg_demo probe kp', 'acg_demo rotate kp']
    checks.extend(f'acg_demo {case} {m}' for case in (*ROUNDS, 'retry', *ERRORS)
                  for m in MODES)
    yield 'checks', 'k', checks
    for block in range(blocks):
        commands = []
        for i, case in enumerate(CASES):
            # Williams design: each mode occupies every position and precedes
            # each other mode once per four boots within a workload.
            for offset in (0, 1, 3, 2):
                mode = MODES[(block + i + offset) % 4]
                reps = '' if case in WEIGHTS else ' 1'
                commands.append(f'acg_bench {case} {mode}{reps}')
        yield f'block-{block + 1:02d}', 'k', commands


def check_plan(s):
    mode = s['mode']
    check_fields(s, plans=0 if mode == 'k0' else s['join_blocks'], returns=s['grants'])
    require(0 < s['ticks'] <= s['total_ticks'] and s['start'] > 0, f'clock {s}')
    require(all(s[k] >= 0 for k in COUNTERS), f'negative counter {s}')
    if mode in ('k0', 'kn') or not s['plans']:
        check_fields(s, grants=0, refills=0)
    else:
        initial = s['grants'] - s['refills']
        require(s['plans'] <= initial <= 2 * s['plans'] and s['grants'] <= 4 * s['plans'],
                f'invalid loan counts {s}')


def check_demo(variant, cmd, output, rows):
    _, case, mode = cmd.split()
    denied = variant == 'default' or (variant == 'p13' and mode != 'k0')
    if not denied and case not in ('probe', 'rotate'):
        check_plan(validate(cmd, output, rows, True))
        return
    require(len(rows) == 2, f'unexpected probe events {rows}')
    check_fields(rows[1], event='ACG_END', case=case, mode=mode,
                 exit=int(denied), domain_release=0)
    if denied:
        check_fields(rows[0], event='ACG_ERROR', code=-38)
    elif case == 'probe':
        check_fields(rows[0], event='ACG_PLAN_PROBE', bounds=1, auth=1, foreign=1,
                     ranked=1, equal=1, refills=4, partial=1, timeout=1, signal=1, ok=1)
    else:
        check_fields(rows[0], event='ACG_ROTATE', error=-116, grants=1, returns=1, ok=1)


def check_bench(cmd, output, rows):
    _, case, mode, *_ = cmd.split()
    if case not in WEIGHTS:
        sample = validate(cmd, output, rows, True)
        check_plan(sample)
        return [sample], None
    require(len(rows) >= 4, 'missing load or measurement')
    *samples, load, window, end = rows
    check_fields(end, event='ACG_END', case=case, mode=mode, exit=0, domain_release=0, released=2)
    check_fields(load, event='ACG_LOAD', runs=len(samples))
    check_fields(window, event='ACG_FAIR', a_weight=WEIGHTS[case], b_weight=1)
    start, stop, hz = window['start'], window['end'], window['hz']
    require(load['start'] <= start < stop <= load['end'], 'load misses CPU window')
    require(hz > 0 and (stop - start) * 1000 >= 599 * hz, 'short CPU window')
    require(min(window[k] for k in ('a_ticks', 'b_ticks', 'a_dispatch', 'b_dispatch')) > 0
            and min(window[k] for k in ('ordinary_ticks', 'a_max_ms', 'b_max_ms')) >= 0,
            f'invalid CPU counters {window}')
    complete = []
    previous = load['start']
    for i, s in enumerate(samples, 1):
        validate_sample('wide', mode, s, True, i)
        check_plan(s)
        check_fields(s, hz=hz)
        finish = s['start'] + s['ticks']
        require(previous <= s['start'] < finish <= load['end'], 'invalid graph intervals')
        previous = finish
        if start <= s['start'] and finish <= stop:
            complete.append(s)
    require(complete, 'no complete wide graph in CPU window')
    return complete, window


def percentile(values, p):
    return sorted(values)[math.ceil(len(values) * p) - 1]


def block_result(samples, window):
    elapsed = [1000 * s['ticks'] / s['hz'] for s in samples]
    result = dict(n=len(samples), median_ms=median(elapsed), p95_ms=percentile(elapsed, .95),
                  total_ms=median(1000 * s['total_ticks'] / s['hz'] for s in samples))
    if window:
        share = 100 * window['a_ticks'] / (window['a_ticks'] + window['b_ticks'])
        target = 100 * window['a_weight'] / (window['a_weight'] + window['b_weight'])
        result.update(share_pct=share, error_pp=abs(share - target), window=window)
    return result


def bootstrap(values):
    rng = random.Random(SEED)
    draws = [median(rng.choices(values, k=len(values))) for _ in range(DRAWS)]
    draws.sort()
    return [draws[math.ceil(DRAWS * p) - 1] for p in (.025, .975)]


def compare(base, test):
    paired = list(zip(base, test))
    changes = [100 * (a['median_ms'] - b['median_ms']) / a['median_ms'] for a, b in paired]
    result = dict(paired_pct=changes, improvement_pct=median(changes),
                  ci95_pct=bootstrap(changes), wins=sum(v > 0 for v in changes))
    if 'window' in base[0]:
        result['error_delta_pp'] = median(b['error_pp'] - a['error_pp'] for a, b in paired)
    return result


def summarize(blocks, samples):
    groups, pairs = {}, {}
    for case in CASES:
        for mode in MODES:
            key = f'{case}/{mode}'
            data = [block[key] for block in blocks]
            rows = [s for s in samples if s['workload'] == case and s['mode'] == mode]
            elapsed = [1000 * s['ticks'] / s['hz'] for s in rows]
            require(len(rows) == sum(d['n'] for d in data), f'missing samples for {key}')
            g = dict(n=len(rows), median_ms=median(d['median_ms'] for d in data),
                     total_ms=median(d['total_ms'] for d in data),
                     pooled_p95_ms=percentile(elapsed, .95),
                     pooled_total_p95_ms=percentile([1000 * s['total_ticks'] / s['hz']
                                                     for s in rows], .95),
                     sums={k: sum(s[k] for s in rows) for k in COUNTERS})
            if case in WEIGHTS:
                for field in ('share_pct', 'error_pp'):
                    g[field] = median(d[field] for d in data)
                for field in ('a_max_ms', 'b_max_ms'):
                    g[field] = max(d['window'][field] for d in data)
                for field in ('ordinary_ticks', 'a_dispatch', 'b_dispatch'):
                    g[field] = sum(d['window'][field] for d in data)
            if case in ('wide', *WEIGHTS) and mode in ('kf', 'kp'):
                require(g['sums']['grants'] > 0, f'no loans observed for {key}')
            groups[key] = g
        for test, base in PAIRS:
            pairs[f'{case}/{test}/{base}'] = compare(
                [b[f'{case}/{base}'] for b in blocks], [b[f'{case}/{test}'] for b in blocks])
    primary = pairs['fair/kp/k0']
    gates = dict(enough_blocks=len(blocks) >= 8, primary_gain=primary['improvement_pct'] >= 5,
                 positive_lower_bound=primary['ci95_pct'][0] > 0,
                 solo=all(pairs[f'{c}/kp/k0']['improvement_pct'] >= -2 for c in BENCH),
                 fairness=all(pairs[f'{c}/kp/k0']['error_delta_pp'] <= 2 for c in WEIGHTS))
    return dict(groups=groups, comparisons=pairs, gates=gates, passed_gates=all(gates.values()),
                samples=len(samples), reaped=sum(s['reaped'] for s in samples), blocks=blocks)


def save(path, value):
    with path.open('x') as stream:
        print(json.dumps(value, indent=2), file=stream)


def execute(images, out, count, timeout):
    sessions = list(schedule(count))
    files = [images / (v + ext) for v in ('default', 'p13', 'k') for ext in ('.bin', '.img')]
    files.append(ROOT / 'bootloader/rustsbi-qemu.bin')
    out.mkdir(parents=True, exist_ok=False)
    save(out / 'manifest.json', dict(harts=1, boots=sessions, primary='fair/kp/k0',
                                    bootstrap_seed=SEED, draws=DRAWS,
                                    sha256={p.name: digest(p) for p in files},
                                    scripts={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')}))
    records, blocks = [], []
    passed = 0
    with (out / 'events.jsonl').open('x') as events, (out / 'samples.jsonl').open('x') as samples:
        for name, variant, commands in sessions:
            block = {}
            session = boot(images / (variant + '.bin'), images / (variant + '.img'),
                           out / name, commands, timeout)
            with closing(session):
                for i, (cmd, output) in enumerate(session, 1):
                    meta = dict(boot=name, command_id=i, command=cmd)
                    try:
                        rows = list(parse(output))
                        for row in rows:
                            print(json.dumps(dict(**meta, **row)), file=events)
                        if cmd.startswith('acg_demo '):
                            check_demo(variant, cmd, output, rows)
                        else:
                            case, mode = cmd.split()[1:3]
                            kept, window = check_bench(cmd, output, rows)
                            block[f'{case}/{mode}'] = block_result(kept, window)
                            for row in kept:
                                sample = dict(**meta, workload=case, **row)
                                records.append(sample)
                                print(json.dumps(sample), file=samples)
                    except (KeyError, TypeError, ValueError) as exc:
                        raise RuntimeError(f'{meta}, see {out / name}/serial.log') from exc
                    passed += 1
            if block:
                blocks.append(block)
            print(f'PASS {name}: {len(commands)} commands', flush=True)
    require(len(blocks) == count, 'incomplete cold boots')
    summary = summarize(blocks, records)
    save(out / 'summary.json', dict(passed=passed, **summary))
    print(f'PASS {passed} commands, {len(records)} timed graphs, gates={summary["gates"]}')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--images', type=Path, required=True, help='default, p13 and k .bin/.img pairs')
    cli.add_argument('--out', type=Path, required=True, help='new results directory')
    cli.add_argument('--blocks', type=int, default=8)
    cli.add_argument('--timeout', type=int, default=45)
    args = cli.parse_args()
    if min(args.blocks, args.timeout) < 1:
        cli.error('blocks and timeout must be positive')
    execute(args.images.resolve(strict=True), args.out, args.blocks, args.timeout)
