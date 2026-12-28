#!/usr/bin/env python3
"""P16 paired single-hart trials. Decisions and state accounting live in rCore."""
import argparse
from contextlib import closing
import json
from pathlib import Path
from statistics import median

from p14 import COUNTERS, DRAWS, SEED, WEIGHTS, block_result, compare, save
from p15 import ROUNDS, VALUES
from run import ROOT, boot, check_fields, digest, parse, require

MODES = ('ks', 'ka')
SOLO = ('stall', 'cpu4')
CASES = (*SOLO, *WEIGHTS)
OFF = ('default', 'p13', 'p14', 'p15')
PRIMARY = 'stall/ka/ks/phase_ms'
STATES = ('ready', 'running', 'timer', 'message', 'other')
CHANGES = ('transfers', 'parks', 'preemptions')


def schedule(count):
    for variant in OFF:
        yield variant, variant, ['acg_demo probe ka']
    yield 'checks', 'k', ['acg_demo probe ka']
    for block in range(count):
        commands = []
        for j in range(len(CASES)):
            i = (block // 2 + j) % len(CASES)
            case = CASES[i]
            for mode in MODES if (block + i) % 2 == 0 else reversed(MODES):
                suffix = ' 1' if case in SOLO else ''
                commands.append(f'acg_bench {case} {mode}{suffix}')
        yield f'block-{block + 1:02d}', 'k', commands


def probe(rows, enabled):
    require(len(rows) == 2, 'invalid probe stream')
    check_fields(rows[1], event='ACG_END', case='probe', mode='ka',
                 exit=int(not enabled), domain_release=0)
    if enabled:
        check_fields(rows[0], event='ACG_RUN_PROBE', auth=1, bounds=1, stale=1,
                     timeout=1, replay=1, transfer=1, preempt=1, park=1, signal=1, ok=1)
    else:
        check_fields(rows[0], event='ACG_ERROR', code=-38)


def nodes(rows, run, instances, ids):
    events = iter(rows)
    committed, messages = 0, []
    for step, batch in enumerate(ROUNDS):
        check_fields(next(events), event='ACG_STEP', run=run, step=step, round=batch,
                     batch=batch, committed=committed)
        for i, value in enumerate(VALUES):
            if batch & (1 << i):
                r = next(events)
                check_fields(r, event='ACG_NODE', run=run, step=step, node=chr(65+i),
                             attempt=1, failed=0, value=value,
                             tag=(run << 24) | (step << 16) | (i << 8) | 1)
                require(min(r['pid'], r['instance'], r['msg']) > 0 and r['instance'] not in instances
                        and r['msg'] not in ids, 'worker instance or message reused')
                instances.add(r['instance'])
                ids.add(r['msg'])
                if step == 1:
                    messages.append(r['msg'])
        committed |= batch
    require(next(events, None) is None, 'extra trace')
    return messages


def graph(rows, case, mode, index, messages=None):
    s, t, *lanes, slot = rows
    check_fields(s, event='ACG_SAMPLE', case=case, mode=mode, run=index, steps=4, committed=127,
                 staged=0, cancelled=0, retries=0, spawned=7, reaped=7, killed=0, joins=1,
                 result=127, error=0, metrics=1, ok=1, balanced=1, pending_delta=0,
                 finished=s['waits'], revoke=s['boost'], returns=s['grants'])
    require(0 < s['ticks'] <= s['total_ticks'] and min(s['hz'], s['start']) > 0, 'bad clock')
    require(all(s[k] >= 0 for k in COUNTERS) and s['join_blocks'] <= s['waits'] <= 4,
            'invalid counters')
    check_fields(t, event='ACG_PHASE', case=case, mode=mode, run=index, step=1, batch=30, prior=0)
    check_fields(slot, event='ACG_SLOT', run=index)
    q = [t[f'q{i}'] for i in range(4)]
    ids = [t[f'm{i}'] for i in range(4)]
    require(min(ids) > 0 and len(set(ids)) == 4 and (messages is None or messages == ids),
            'reply identity mismatch')
    order = sorted(range(4), key=ids.__getitem__)
    require([q[i] for i in order] == sorted(q), 'arrival order')
    check_fields(t, last=order[-1]+1)
    release, checked, commit = t['release'], t['checked'], t['commit']
    missing, initial, resumed = t['missing'], t['initial'], t['resumed']
    require(0 <= missing <= 15 and initial in (0, 1, 2, 4, 8) and initial & missing == initial,
            'invalid masks')
    require(bool(missing) == bool(resumed) and s['start'] <= release <= checked
            <= (resumed or checked) <= commit <= s['start'] + s['ticks'], 'phase boundaries')
    require(len(lanes) == 4 and min(slot[k] for k in CHANGES) >= 0, 'invalid slot')
    for i, lane in enumerate(lanes):
        check_fields(lane, event='ACG_RESIDENCY', run=index, lane=i)
        fields = (*STATES, 'grants', 'ended', 'blocked_loan')
        require(min(lane[k] for k in fields) >= 0, 'negative residency')
        if not missing & (1 << i):
            require(release <= q[i] <= checked and not any(lane[k] for k in fields),
                    'early lane accounted')
            continue
        require(checked <= q[i] <= lane['ended'] <= resumed and
                sum(lane[k] for k in STATES) == lane['ended'] - checked, 'broken partition')
        require(lane['blocked_loan'] <= sum(lane[k] for k in STATES[2:]) and
                (lane['grants'] or not (lane['blocked_loan'] or initial & (1 << i))),
                'invalid loan overlap')
        # Only B on stall calls sleep. No worker subscribes or blocks for IPC.
        check_fields(lane, message=0, other=0)
        if case == 'cpu4' or i:
            check_fields(lane, timer=0)
    grants = sum(l['grants'] for l in lanes)
    check_fields(s, plans=int(bool(missing)), join_blocks=int(bool(missing)), grants=grants,
                 refills=grants-int(bool(initial)))
    require(sum(slot[k] for k in CHANGES) <= s['refills'], 'impossible slot changes')
    if mode == 'ks' or case == 'cpu4':
        check_fields(slot, transfers=0, parks=0, preemptions=0)
        pending = missing
        check_fields(t, initial=pending & -pending)
        expected = [0]*4
        for i in order:
            if pending & (1 << i) and pending & -pending == 1 << i:
                expected[i] = 1
            pending &= ~(1 << i)
        require(expected == [l['grants'] for l in lanes], 'wrong fixed slot sequence')
        check_fields(lanes[0], blocked_loan=lanes[0]['timer'])
    else:
        require(sum(slot[k] for k in ('transfers', 'parks')) <= 1 and slot['preemptions'] <= 1,
                'multiple transitions for one sleep')
        if not lanes[0]['timer']:
            check_fields(slot, transfers=0, parks=0, preemptions=0)
            check_fields(t, initial=missing & -missing)
        elif initial == 1:
            require(slot['transfers'] + slot['parks'] == 1, 'sleeping holder retained')
    scale = 1000 / s['hz']
    return dict(case=case, mode=mode, run=index, hz=s['hz'], start=s['start'], ticks=s['ticks'],
                total_ticks=s['total_ticks'], graph_ms=s['ticks']*scale, phase_ms=(commit-release)*scale,
                arrival_ms=(max(q)-release)*scale, b_ms=(q[0]-release)*scale,
                tail_ms=(max(q)-q[0])*scale, commit_ms=(commit-max(q))*scale,
                blocked_loan_ms=sum(l['blocked_loan'] for l in lanes)*scale,
                timer_ms=lanes[0]['timer']*scale, ready_ms=sum(l['ready'] for l in lanes)*scale,
                running_ms=sum(l['running'] for l in lanes)*scale, initial=initial, missing=missing,
                last=t['last'], **{k: slot[k] for k in CHANGES}, **{k: s[k] for k in COUNTERS})


def validate(cmd, rows):
    _, case, mode, *args = cmd.split()
    require(case in CASES and mode in MODES and args == (['1'] if case in SOLO else []),
            'unexpected command')
    require(rows, 'no events')
    check_fields(rows[-1], event='ACG_END', case=case, mode=mode, exit=0, domain_release=0)
    records = []
    if case in SOLO:
        require(len(rows) == 37, 'wrong event count')
        instances, ids = set(), set()
        for i, policy in enumerate(('ks', mode)):
            group = rows[18*i:18*i+18]
            messages = nodes(group[:11], i+1, instances, ids)
            rec = graph(group[11:], case, policy, i+1, messages)
            records.append(dict(role='measurement' if i else 'warmup', **rec))
        a, b = records
        require(a['start'] + a['ticks'] <= b['start'] and a['hz'] == b['hz'], 'overlap or clock')
        return b, records

    require(len(rows) >= 10 and (len(rows)-3) % 7 == 0, 'invalid contention stream')
    load, w, end = rows[-3:]
    check_fields(end, released=2)
    check_fields(load, event='ACG_LOAD', runs=(len(rows)-3)//7)
    check_fields(w, event='ACG_FAIR', a_weight=WEIGHTS[case], b_weight=1)
    start, stop, hz = w['start'], w['end'], w['hz']
    require(load['start'] <= start < stop <= load['end'] and hz > 0
            and (stop-start)*1000 >= 599*hz, 'invalid contention window')
    require(min(w[k] for k in ('a_ticks', 'b_ticks', 'a_dispatch', 'b_dispatch')) > 0
            and min(w[k] for k in ('ordinary_ticks', 'a_max_ms', 'b_max_ms')) >= 0,
            'invalid CPU counters')
    previous = load['start']
    ids = set()
    complete = []
    for i in range(load['runs']):
        group = rows[7*i:7*i+7]
        rec = graph(group, 'stall', mode, i+1)
        check_fields(rec, hz=hz)
        ids.update(group[1][f'm{j}'] for j in range(4))
        finish = rec['start'] + rec['ticks']
        require(previous <= rec['start'] < finish <= load['end'], 'invalid graph interval')
        previous = finish
        inside = start <= rec['start'] and finish <= stop
        if inside:
            complete.append(rec)
        records.append(dict(role='in_window' if inside else 'outside', **rec))
    require(complete and len(ids) == 4*load['runs'], 'empty window or reused message ID')
    return block_result(complete, w), records


def summarize(blocks, records):
    groups, pairs = {}, {}
    for case in CASES:
        base, test = [[b[f'{case}/{mode}'] for b in blocks] for mode in MODES]
        if case in SOLO:
            for metric in ('phase_ms', 'graph_ms'):
                pairs[f'{case}/ka/ks/{metric}'] = compare(
                    [dict(median_ms=r[metric]) for r in base],
                    [dict(median_ms=r[metric]) for r in test])
        else:
            pairs[f'{case}/ka/ks/graph_ms'] = compare(base, test)
        for mode, data in zip(MODES, (base, test)):
            key = f'{case}/{mode}'
            rows = [r for r in records if r['workload'] == case and r['mode'] == mode
                    and r['role'] in ('measurement', 'in_window')]
            require(len(rows) == sum(b.get('n', 1) for b in data), f'incomplete {key}')
            groups[key] = dict(n=len(rows), sums={k: sum(r[k] for r in rows)
                                                 for k in (*COUNTERS, *CHANGES)})
            if case in SOLO:
                for k in ('graph_ms', 'phase_ms', 'arrival_ms', 'b_ms', 'tail_ms', 'commit_ms',
                          'blocked_loan_ms', 'timer_ms', 'ready_ms', 'running_ms'):
                    groups[key][k] = median(r[k] for r in rows)
                groups[key]['initial_b'] = sum(r['initial'] == 1 for r in rows)
            else:
                for k in ('median_ms', 'share_pct', 'error_pp'):
                    groups[key][k] = median(b[k] for b in data)
    primary = pairs[PRIMARY]
    gates = dict(enough_blocks=len(blocks) >= 8, balanced_order=len(blocks) % 2 == 0,
                 gain=primary['improvement_pct'] >= 5, lower=primary['ci95_pct'][0] > 0)
    fair = all(pairs[f'{c}/ka/ks/graph_ms']['error_delta_pp'] <= 2 for c in WEIGHTS)
    return dict(groups=groups, comparisons=pairs, blocks=blocks, gates=gates,
                primary_passed=all(gates.values()), fairness_passed=fair, graphs=len(records),
                totals={k: sum(r[k] for r in records) for k in (*COUNTERS, *CHANGES)})


def manifest(images, count, bios):
    files = [images / (v + ext) for v in (*OFF, 'k') for ext in ('.bin', '.img')]
    return dict(harts=1, boots=[list(s) for s in schedule(count)], primary=PRIMARY,
                bootstrap_seed=SEED, draws=DRAWS, min_gain_pct=5, max_error_delta_pp=2,
                sha256={p.name: digest(p) for p in [*files, bios]},
                scripts={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')})


def audit(sessions, read, emit):
    records, blocks, passed = [], [], 0
    for name, variant, commands in sessions:
        block = {}
        with closing(read(name, variant, commands)) as session:
            for i, (cmd, output) in enumerate(session, 1):
                meta = dict(boot=name, command_id=i, command=cmd)
                require(i <= len(commands) and cmd == commands[i-1], 'unexpected command')
                try:
                    rows = list(parse(output))
                    for row in rows:
                        emit('events', dict(**meta, **row))
                    if name.startswith('block-'):
                        case, mode = cmd.split()[1:3]
                        key = f'{case}/{mode}'
                        require(key not in block, f'duplicate {key}')
                        block[key], graphs = validate(cmd, rows)
                        for r in graphs:
                            record = dict(**meta, workload=case, **r)
                            records.append(record)
                            emit('samples', record)
                    else:
                        probe(rows, variant == 'k')
                except (ValueError, TypeError, KeyError, StopIteration) as exc:
                    raise RuntimeError(f'{meta}, inspect {name}/serial.log') from exc
                passed += 1
        if name.startswith('block-'):
            require(len(block) == len(CASES)*2, 'incomplete block')
            blocks.append(block)
        print(f'PASS {name}, {len(commands)} commands', flush=True)
    require(blocks and passed == sum(len(s[2]) for s in sessions), 'incomplete experiment')
    return dict(passed=passed, **summarize(blocks, records))


def execute(images, out, count):
    def read(name, variant, commands):
        return boot(images / (variant + '.bin'), images / (variant + '.img'), out / name, commands)

    out.mkdir(parents=True, exist_ok=False)
    plan = manifest(images, count, ROOT / 'bootloader/rustsbi-qemu.bin')
    save(out / 'manifest.json', plan)
    with (out / 'events.jsonl').open('x') as events, (out / 'samples.jsonl').open('x') as samples:
        def emit(kind, record):
            print(json.dumps(record), file=events if kind == 'events' else samples)
        summary = audit(plan['boots'], read, emit)
    save(out / 'summary.json', summary)
    print('P16 primary', summary['comparisons'][PRIMARY], 'gates', summary['gates'])


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--images', type=Path, required=True)
    cli.add_argument('--out', type=Path, required=True)
    cli.add_argument('--blocks', type=int, default=8)
    args = cli.parse_args()
    if args.blocks < 1:
        cli.error('blocks must be positive')
    execute(args.images.resolve(strict=True), args.out, args.blocks)
