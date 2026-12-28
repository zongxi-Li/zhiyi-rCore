#!/usr/bin/env python3
"""Drive the rCore serial shell only. Each invocation boots a disposable disk."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[3]


def read_prompt(proc, log, seconds):
    buf = bytearray()
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        if not select.select([proc.stdout], [], [], 0.2)[0]:
            continue
        block = os.read(proc.stdout.fileno(), 65536)
        if not block:
            break
        buf.extend(block)
        log.write(block)
        log.flush()
        if b'panicked at' in buf.lower():
            break
        if buf.endswith(b'>> '):
            return buf.decode('utf-8', 'replace').replace('\r', '')
    raise RuntimeError(f'Guest stopped or timed out (rc={proc.poll()}) {buf[-1500:]!r}')


def boot(kernel, image, out, commands, timeout=45):
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp, (out / 'serial.log').open('wb') as log:
        disk = Path(tmp) / 'disk.img'
        shutil.copyfile(image, disk)
        args = [
            'qemu-system-riscv64', '-machine', 'virt', '-smp', '1',
            '-bios', str(ROOT / 'bootloader/rustsbi-qemu.bin'),
            '-serial', 'stdio', '-display', 'none', '-monitor', 'none',
            '-device', f'loader,file={kernel},addr=0x80200000',
            '-drive', f'file={disk},if=none,format=raw,id=x0',
            '-device', 'virtio-blk-device,drive=x0', '-device', 'virtio-gpu-device',
            '-device', 'virtio-keyboard-device', '-device', 'virtio-mouse-device',
            '-device', 'virtio-net-device,netdev=net0', '-netdev', 'user,id=net0,restrict=on',
        ]
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, cwd=ROOT)
        try:
            read_prompt(proc, log, timeout)
            for command in commands:
                for byte in (command + '\n').encode():
                    proc.stdin.write(bytes([byte]))
                    proc.stdin.flush()
                    time.sleep(0.003)
                yield command, read_prompt(proc, log, timeout)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


MODES = ('b1', 'b2', 'b3', 'k')
BENCH = ('wide', 'chain', 'patrol')
ERRORS = {'failure': -125, 'timeout': -110, 'exit': -32}
ROUNDS = {
    'strict': [1, 6, 8, 16], 'diamond': [1, 6, 8],
    'patrol': [1, 14, 16, 32, 64], 'wide': [1, 126, 128, 256],
    'chain': [1 << i for i in range(8)],
}


def plan(experiment, reps):
    yield 'agent_smoke'
    mode = 'k' if experiment else 'b1'
    yield 'acg_demo probe k' if experiment else 'acg_demo diamond k'
    for case in (*ROUNDS, 'retry', *ERRORS):
        yield f'acg_demo {case} {mode}'
    if experiment:
        yield 'acg_demo wide b1'
        # Rotate the first mode. Each timed command starts in a new domain.
        for rep in range(reps):
            offset = rep % len(MODES)
            for case in BENCH:
                for mode in MODES[offset:] + MODES[:offset]:
                    yield f'acg_bench {case} {mode} 1'


def require(condition, message):
    if not condition:
        raise ValueError(message)


def parse(output):
    for line in output.splitlines():
        if not line.startswith('ACG_'):
            continue
        event, *fields = line.split()
        row = {'event': event}
        for field in fields:
            key, value = field.split('=', 1)
            require(key not in row and value, f'invalid field in {line}')
            row[key] = int(value) if value.lstrip('-').isdigit() else value
        yield row


def check_fields(row, **expected):
    for key, value in expected.items():
        require(row.get(key) == value, f'expected {key}={value} in {row}')


def trace(case, mode):
    rounds = ROUNDS.get(case, ROUNDS['strict'])
    committed = 0
    for step, mask in enumerate(rounds):
        batches = [mask]
        if mask == 126:
            batches = [30, 96] if mode == 'b1' else [102, 24]
        if case == 'retry' and step == 1:
            batches.append(4)
        for attempt, batch in enumerate(batches, 1):
            yield dict(event='ACG_STEP', run=1, step=step, round=mask,
                       batch=batch, committed=committed)
            if step == 1 and case in ('timeout', 'exit'):
                return  # The batch returned no result vector.
            order = 'FGBC' if batch == 102 and mode in MODES else 'ABCDEFGHI'
            for node in order:
                index = ord(node) - ord('A')
                if batch & (1 << index):
                    n = attempt if case == 'retry' else 1
                    failed = node == 'C' and n == 1 and case in ('failure', 'retry')
                    yield dict(event='ACG_NODE', run=1, step=step, node=node,
                               attempt=n, failed=int(failed),
                               tag=(1 << 24) | (step << 16) | (index << 8) | n)
        if step == 1 and case == 'failure':
            return
        committed |= mask


def validate(command, output, rows, experiment):
    if command == 'agent_smoke':
        require('[agent-smoke] PASS' in output and not rows, 'smoke failed')
        return
    program, case, mode, *_ = command.split()
    denied = mode == 'k' and not experiment
    require(len(rows) >= 2, 'incomplete event stream')
    check_fields(rows[-1], event='ACG_END', case=case, mode=mode,
                 exit=int(denied), domain_release=0)
    if denied or case == 'probe':
        require(len(rows) == 2, 'unexpected probe events')
        if denied:
            check_fields(rows[0], event='ACG_ERROR', code=-38)
        else:
            check_fields(rows[0], event='ACG_PROBE', identity=1, bounds=1, partial=1,
                         timeout=1, replay=1, unrelated=1, nested=1, reaped=3, ok=1)
        return
    expected = list(trace(case, mode)) if program == 'acg_demo' else []
    require(len(rows) == len(expected) + 2, 'unexpected event count')
    instances = set()
    for row, fields in zip(rows, expected):
        check_fields(row, **fields)
        if row['event'] == 'ACG_NODE':
            require(row['instance'] not in instances and min(row[k] for k in
                    ('pid', 'instance', 'msg')) > 0, f'invalid worker identity {row}')
            instances.add(row['instance'])
    return validate_sample(case, mode, rows[-2], experiment)


def validate_sample(case, mode, sample, experiment, index=1):
    rounds = ROUNDS.get(case, ROUNDS['strict'])
    complete = sum(rounds)
    error = ERRORS.get(case, 0)
    retry = int(case == 'retry')
    spawned = 3 if error else bin(complete).count('1') + retry
    joins = (2 if case == 'wide' else 1) if mode.startswith('k') and case != 'chain' else 0
    result = 2 if case == 'patrol' else complete
    check_fields(sample, event='ACG_SAMPLE', run=index, case=case, mode=mode, ok=1,
                 steps=1 if error else len(rounds), error=error, retries=retry,
                 committed=1 if error else complete, staged=2 if case == 'failure' else 0,
                 cancelled=2 if error else 0, result=0 if error else result,
                 spawned=spawned, reaped=spawned, joins=joins, metrics=int(experiment))
    if case != 'exit':
        check_fields(sample, killed=int(case == 'timeout'))
    require(sample['ticks'] >= 0 and sample['hz'] > 0, 'invalid clock')
    if experiment:
        check_fields(sample, pending_delta=0, balanced=1, revoke=sample['boost'])
        require(0 <= sample['join_blocks'] <= min(joins, sample['waits']),
                f'inconsistent waits {sample}')
    else:
        check_fields(sample, hz=1000, pending_delta=-1, balanced=-1,
                     waits=-1, join_blocks=-1, boost=-1, revoke=-1)
    return sample


def summarize(samples, reps):
    groups = {}
    for case in BENCH:
        for mode in MODES:
            group = [s for s in samples if s['case'] == case and s['mode'] == mode]
            require(len(group) == reps, f'missing samples {case} {mode}')
            elapsed = [1000 * s['ticks'] / s['hz'] for s in group]
            stats = dict(n=len(group), median_ms=statistics.median(elapsed),
                         min_ms=min(elapsed), max_ms=max(elapsed))
            for key in ('joins', 'join_blocks', 'waits', 'boost', 'revoke'):
                stats['median_' + key] = statistics.median(s[key] for s in group)
                stats['total_' + key] = sum(s[key] for s in group)
            groups[f'{case}/{mode}'] = stats
    require(groups['wide/k']['total_join_blocks'] > 0, 'no kernel join blocked')
    return groups


def p11_regression(kernel, image, out, timeout):
    command = 'agent_p11 E2 13'
    for _, output in boot(kernel, image, out, [command], max(180, timeout)):
        require('P11_VERIFY experiment=E2 seed=13 status=ok cases=66 edges_final=0' in output
                and 'P11_END experiment=E2 seed=13 exit=0 domain_release=0' in output,
                f'P11 wait regression failed, see {out}/serial.log')
    print(f'PASS {command} (independent boot)')


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            h.update(chunk)
    return h.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--kernel', type=Path, required=True)
    parser.add_argument('--image', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True, help='new results directory')
    parser.add_argument('--variant', choices=('default', 'experiment'), required=True)
    parser.add_argument('--reps', type=int, default=8, help='samples per experimental group')
    parser.add_argument('--timeout', type=int, default=45, help='seconds per shell prompt')
    parser.add_argument('--p11', action='store_true', help='also boot E2 on the metrics kernel')
    args = parser.parse_args()
    if args.p11 and args.variant != 'experiment':
        parser.error('--p11 requires --variant experiment')
    if args.reps < 1 or args.timeout < 1:
        parser.error('reps and timeout must be positive')
    experiment = args.variant == 'experiment'
    commands = list(plan(experiment, args.reps))
    kernel, image = args.kernel.resolve(strict=True), args.image.resolve(strict=True)
    metadata = dict(variant=args.variant, harts=1, commands=commands, p11=args.p11,
                    kernel_sha256=digest(kernel), image_sha256=digest(image),
                    bios_sha256=digest(ROOT / 'bootloader/rustsbi-qemu.bin'),
                    runner_sha256=digest(Path(__file__)),
                    qemu=subprocess.check_output(['qemu-system-riscv64', '--version'],
                                                 text=True).splitlines()[0])
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    (out / 'manifest.json').write_text(json.dumps(metadata, indent=2) + '\n')
    samples = []
    session = boot(kernel, image, out, commands, args.timeout)
    try:
        with (out / 'events.jsonl').open('w') as events, (out / 'samples.jsonl').open('w') as data:
            for i, (command, output) in enumerate(session, 1):
                rows = list(parse(output))
                for row in rows:
                    print(json.dumps(dict(command_id=i, command=command, **row)), file=events)
                try:
                    sample = validate(command, output, rows, experiment)
                except (KeyError, ValueError, TypeError) as exc:
                    raise RuntimeError(f'command {i} ({command}), see {out}/serial.log') from exc
                if command.startswith('acg_bench '):
                    sample = dict(command_id=i, **sample)
                    samples.append(sample)
                    print(json.dumps(sample), file=data)
                elif i <= 12:
                    print(f'PASS {command}', flush=True)
    finally:
        session.close()
    groups = summarize(samples, args.reps) if experiment else {}
    if args.p11:
        p11_regression(kernel, image, out / 'p11', args.timeout)
    summary = dict(**metadata, passed=len(commands), samples=len(samples), groups=groups)
    (out / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(f'PASS {len(commands)} commands, {len(samples)} timed samples in {out}')


if __name__ == '__main__':
    main()
