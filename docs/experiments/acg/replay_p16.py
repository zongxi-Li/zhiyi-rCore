#!/usr/bin/env python3
"""Rebuild the P16 ledger from serial transcripts and exercise rejection paths."""
import argparse
from copy import deepcopy
import json
from pathlib import Path

import p16
from run import parse, require


def corruptions(cmd, rows):
    case = cmd.split()[1]
    if case == 'stall':
        mutations = [(4, 'tag'), (29, 'reaped'), (29, 'grants'), (29, 'refills'),
                     (29, 'pending_delta'), (30, 'q0'), (30, 'm0'), (30, 'initial'),
                     (30, 'missing'), (30, 'commit'), (30, 'resumed'), (31, 'ended'),
                     (31, 'blocked_loan'), (32, 'grants'), (34, 'lane'), (35, 'transfers'),
                     (-1, 'domain_release')]
        mutations.extend((31, k) for k in p16.STATES)
    elif case == 'fair':
        mutations = [(-3, 'runs'), (-2, 'a_ticks'), (-2, 'a_weight'), (-2, 'end'),
                     (-1, 'released'), (0, 'start'), (2, 'ready')]
    else:
        mutations = [(35, 'preemptions'), (35, 'parks')]
    for pos, field in mutations:
        bad = deepcopy(rows)
        bad[pos][field] = bad[pos][field] + 1 if field in (*p16.STATES, *p16.CHANGES, 'ended') else -1
        try:
            p16.validate(cmd, bad)
        except ValueError:
            continue
        raise ValueError(f'accepted corrupted {case}/{field}')
    return len(mutations)


def replay(root):
    data = root / 'p16'
    plan = json.loads((data / 'manifest.json').read_text())
    saved = json.loads((data / 'summary.json').read_text())
    images = root / 'images'
    require(plan == p16.manifest(images, len(saved['blocks']), images / 'rustsbi-qemu.bin'),
            'manifest, schedule, image or script mismatch')
    rejected = {}
    ledgers = {name: [] for name in ('events', 'samples')}

    def read(name, variant, commands):
        serial = (data / name / 'serial.log').read_text(errors='replace')
        require('panicked at' not in serial.lower() and serial.endswith('>> '), 'incomplete boot')
        parts = serial.split('>> acg_')[1:]
        require(len(parts) == len(commands), f'missing commands in {name}')
        for part in parts:
            cmd = 'acg_' + part.splitlines()[0].strip()
            yield cmd, part
            case, mode = cmd.split()[1:3]
            if case in ('stall', 'cpu4', 'fair') and case not in rejected and mode == 'ka':
                rejected[case] = corruptions(cmd, list(parse(part)))

    def emit(kind, item):
        ledgers[kind].append(item)

    summary = p16.audit(plan['boots'], read, emit)
    for name, expected in ledgers.items():
        lines = (data / (name + '.jsonl')).read_text().splitlines()
        require(expected == list(map(json.loads, lines)), f'{name} mismatch')
    require(len(rejected) == 3 and summary == saved, 'summary mismatch or missing checks')
    print('PASS serial replay,', len(ledgers['events']), 'events,', summary['graphs'],
          'graphs,', sum(rejected.values()), 'corruptions rejected')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('root', type=Path)
    replay(cli.parse_args().root)
