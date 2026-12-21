"""Measure a portable TB Ji on Windows x64. Write one JSON record per sample."""

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import tempfile
from time import monotonic, sleep

from bench_counters import sample
from bench_panel import measure_panel, user, window
from package_windows import digest
from smoke_windows import require_trial_closed, wait_for

# Built-in walk segments are internal playback resources, not library rows.
INTERNAL_ACTION_IDS = frozenset({
    'walk_right_in', 'walk_right_loop', 'walk_right_out',
    'walk_left_in', 'walk_left_loop', 'walk_left_out',
})


def make_profile(root, motion, count, builtins):
    profile = root / f'bench-{count}.json'
    profile.write_text(json.dumps(dict(speechEnabled=False, proximityReactionEnabled=False,
                                       autonomyEnabled=False, idleStateEnabled=False,
                                       settingsWindowWidth=1200, settingsWindowHeight=780)), encoding='utf-8')
    library = profile.with_suffix('.json.actions')
    if not library.exists():
        library.mkdir()
        for index in range(count - builtins):
            clip = library / f'bench{index:04}.webm'
            # Link only temporary copies, never the user's original media.
            clip.hardlink_to(motion[index % len(motion)])
            clip.with_suffix('.webm.json').write_text(json.dumps({'label': f'测试动作{index:04}'}), encoding='utf-8')
    return profile


def record(kind, **data):
    print(json.dumps(dict(kind=kind, utc=datetime.now(timezone.utc).isoformat(), **data)), flush=True)


def soak(process, command, seconds, interval):
    def call(*args):
        result = json.loads(subprocess.check_output([*command, *args], timeout=10))
        if not result['ok']:
            raise RuntimeError(result)
        return result

    start = previous = monotonic()
    first = sample(process.pid)
    record('baseline', pid=process.pid, **first)
    actions = ('wave', 'stretch', 'eat_in', 'march')
    index = 0
    while previous - start < seconds:
        action = actions[index % len(actions)]
        receipt = call('--action-play', action)
        if receipt['state'] != 'accepted':
            raise RuntimeError(receipt)
        target = previous + min(interval, max(15, start + seconds - previous))
        try:
            process.wait(timeout=max(0, target - monotonic()))
        except subprocess.TimeoutExpired:
            pass
        else:
            raise RuntimeError(f'Unexpected pet exit: {process.returncode}')
        status = call('--action-status', str(receipt['requestId']))['playback']['state']
        if status != 'ended':
            raise RuntimeError(f'{action} did not finish: {status}')
        current = sample(process.pid)
        now = monotonic()
        cpu = 100 * (current['cpu_seconds'] - first['cpu_seconds']) / (now - previous) / os.cpu_count()
        record('sample', elapsed_s=round(now - start, 2), cpu_pct=round(cpu, 4),
               action=action, state=status, **current)
        previous, first = now, current
        index += 1
    return dict(samples=index, elapsed_s=round(previous - start, 2))


def run(exe, profile, count, seconds, interval):
    command = [str(exe), '--settings', str(profile)]
    with profile.with_suffix('.stderr').open('w+b') as log:
        start = monotonic()
        process = subprocess.Popen([*command, '--action-server'], cwd=exe.parent, stderr=log)
        hwnd = None
        try:
            hwnd = wait_for(process, lambda: window(process.pid, 'TBJiNativePet'), 'visible pet', poll=0.002)
            startup = (monotonic() - start) * 1000
            sleep(0.24)
            if seconds:
                return soak(process, command, seconds, interval)
            memory = sample(process.pid)
            timings = measure_panel(process, hwnd, count)
            return dict(startup_ms=round(startup, 2), startup_mib=memory['working_mib'], **timings)
        finally:
            if process.poll() is None:
                if hwnd:
                    user.PostMessageW(hwnd, 0x0010, 0, 0)
                try:
                    process.wait(timeout=5 if hwnd else 0)
                except subprocess.TimeoutExpired:
                    process.terminate()
                    process.wait(timeout=5)
                    raise
            if process.returncode:
                log.seek(0)
                raise RuntimeError(log.read().decode('utf-8', errors='replace')[-2000:])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('executable', type=Path)
    parser.add_argument('--counts', type=int, nargs='+')
    parser.add_argument('--rounds', type=int, default=3)
    parser.add_argument('--soak-seconds', type=int, default=0)
    parser.add_argument('--interval', type=int, default=60)
    args = parser.parse_args()
    require_trial_closed()
    exe = args.executable.resolve(strict=True)
    assets = exe.parent / 'assets' / 'motion'
    manifest = json.loads((assets / 'actions.json').read_text(encoding='utf-8'))
    builtins = sum(
        1 for action in manifest['actions']
        if action['id'] != manifest['idle'] and action['id'] not in INTERNAL_ACTION_IDS
    )
    counts = args.counts or ([builtins] if args.soak_seconds else [builtins, 50, 100, 200, 300, 500, 1000])
    if args.rounds < 1 or min(counts) < builtins or args.soak_seconds < 0 or args.interval < 15:
        parser.error(f'Use positive rounds, counts >= {builtins}, soak >= 0 and interval >= 15')
    if args.soak_seconds and len(counts) != 1:
        parser.error('Choose a single library size for a soak run')
    record('setup', sha256=digest(exe), counts=counts, logical_cpus=os.cpu_count(),
           soak_seconds=args.soak_seconds, interval=args.interval)
    with tempfile.TemporaryDirectory(prefix='tbji-bench-') as temp:
        root = Path(temp)
        clips = []
        if max(counts) > builtins:
            for name in ('wave.webm', 'stretch.webm', 'march.webm'):
                clips.append(shutil.copyfile(assets / name, root / name))
        rows = {count: [] for count in counts}
        for i in range(args.rounds):
            for count in (counts if i % 2 == 0 else reversed(counts)):
                profile = make_profile(root, clips, count, builtins)
                row = run(exe, profile, count, args.soak_seconds, args.interval)
                if args.soak_seconds:
                    record('soak_finished', **row)
                    return
                record('round', count=count, trial=i + 1, **row)
                rows[count].append(row)
        for count, trials in rows.items():
            record('median', count=count, **{key: round(median(row[key] for row in trials), 2)
                                            for key in trials[0]})


if __name__ == '__main__':
    main()
