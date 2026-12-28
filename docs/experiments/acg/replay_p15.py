#!/usr/bin/env python3
"""Offline serial replay and rejection checks for a completed P15 lab directory."""
import argparse
from copy import deepcopy
import json
from pathlib import Path

import p15
from run import digest, parse, require


def corruptions(cmd, rows):
    mutations = [(-2, field) for field in
                 ('q1', 'resumed', 'initial', 'commit', 'm0', 'last', 'missing', 'prior')]
    mutations += [(-3, 'reaped'), (-3, 'grants'), (-1, 'domain_release'), (4, 'tag')]
    for pos, field in mutations:
        bad = deepcopy(rows)
        bad[pos][field] = -1
        try:
            p15.validate(cmd, bad)
        except ValueError:
            continue
        raise ValueError(f'accepted corrupted {field}')
    return len(mutations)


def replay(root):
    data = root / 'p15'
    manifest = json.loads((data / 'manifest.json').read_text())
    summary = json.loads((data / 'summary.json').read_text())
    for directory, field in [(root / 'images', 'sha256'), (Path(__file__).parent, 'scripts')]:
        for name, expected in manifest[field].items():
            require(digest(directory / name) == expected, f'changed {name}')
    sessions = list(p15.schedule(len(summary['blocks'])))
    require(manifest['boots'] == [list(s) for s in sessions], 'changed schedule')
    blocks, events, samples = [], [], []
    rejected = passed = 0
    for name, variant, commands in sessions:
        serial = (data / name / 'serial.log').read_text(errors='replace')
        require('panicked at' not in serial.lower(), 'Guest panic')
        parts = serial.split('>> acg_')[1:]
        require(len(parts) == len(commands), f'missing commands in {name}')
        block = {}
        for i, (part, cmd) in enumerate(zip(parts, commands), 1):
            require('acg_' + part.splitlines()[0].strip() == cmd, f'wrong command {name}/{i}')
            rows = list(parse(part))
            meta = dict(boot=name, command_id=i, command=cmd)
            events.extend(dict(**meta, **r) for r in rows)
            if name.startswith('block-'):
                warm, test = p15.validate(cmd, rows)
                if not rejected and test['mode'] == 'kw':
                    rejected = corruptions(cmd, rows)
                workload = test['case'] if i <= 16 else 'overhead'
                block[workload + '/' + test['mode']] = test
                for role, row in [('calibration', warm), ('measurement', test)]:
                    samples.append(dict(**meta, role=role, workload=workload, **row))
            else:
                p15.probe(rows, variant == 'k')
            passed += 1
        if block:
            blocks.append(block)
    for name, expected in [('events', events), ('samples', samples)]:
        records = (data / (name + '.jsonl')).read_text().splitlines()
        require(expected == list(map(json.loads, records)), f'{name} mismatch')
    require(blocks and rejected and summary == dict(passed=passed, **p15.summarize(blocks)),
            'invalid summary or no measurements')
    print(f'PASS {passed} commands, {len(events)} events, {len(samples)} graphs, '
          f'{rejected} corruptions rejected')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('root', type=Path)
    replay(cli.parse_args().root)
