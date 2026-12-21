"""Verify a Windows x64 portable ZIP and smoke-test its packaged executable."""

import argparse
import ctypes
import json
from ctypes import wintypes
from pathlib import Path, PurePosixPath
import os
import subprocess
import tempfile
from time import monotonic, sleep
from zipfile import ZipFile

from package_windows import digest


def extract_checked(archive_path, directory):
    with ZipFile(archive_path) as archive:
        entries = archive.namelist()
        names = set(entries)
        if len(names) != len(entries):
            raise ValueError('Portable ZIP contains duplicate entries')
        lines = archive.read('SHA256SUMS.txt').decode('utf-8').splitlines()
        expected = {}
        for line in lines:
            checksum, name = line.split('  ', 1)
            path = PurePosixPath(name)
            if path.is_absolute() or '..' in path.parts or '\\' in name or ':' in name or name in expected:
                raise ValueError(f'Invalid portable path: {name}')
            expected[name] = checksum
        if names != set(expected) | {'SHA256SUMS.txt'}:
            raise ValueError('Portable ZIP entries differ from SHA256SUMS.txt')
        archive.extractall(directory)
    for name, checksum in expected.items():
        if digest(directory / name) != checksum:
            raise ValueError(f'SHA-256 mismatch: {name}')
    return len(expected)


def wait_for(process, check, description, timeout=20, poll=0.05):
    deadline = monotonic() + timeout
    while monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f'TB Ji exited while waiting for {description}: {process.returncode}')
        result = check()
        if result:
            return result
        sleep(poll)
    raise TimeoutError(f'Timed out waiting for {description}')


def require_trial_closed():
    kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel32.OpenMutexW.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR)
    kernel32.OpenMutexW.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = (wintypes.HANDLE,)
    mutex = kernel32.OpenMutexW(0x00100000, False, r'Local\TBJiNativeDesktopPet')
    if mutex:
        kernel32.CloseHandle(mutex)
        raise RuntimeError('Exit the running trial instance before starting the package smoke test')
    if ctypes.get_last_error() != 2:
        raise ctypes.WinError(ctypes.get_last_error())


def smoke(directory):
    require_trial_closed()
    user32 = ctypes.WinDLL('user32', use_last_error=True)
    user32.FindWindowExW.argtypes = (wintypes.HWND, wintypes.HWND, wintypes.LPCWSTR, wintypes.LPCWSTR)
    user32.FindWindowExW.restype = wintypes.HWND
    user32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    user32.GetWindowThreadProcessId.restype = wintypes.DWORD
    user32.IsWindowVisible.argtypes = (wintypes.HWND,)
    user32.IsWindowVisible.restype = wintypes.BOOL
    user32.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)
    user32.PostMessageW.restype = wintypes.BOOL

    executable = directory / 'TB-Ji-Pet.exe'
    profile = directory / 'smoke-settings.json'
    profile.write_text('{"speechEnabled":false,"proximityReactionEnabled":false}', encoding='utf-8')
    command = [str(executable), '--settings', str(profile)]
    env = {**os.environ, 'PATH': str(Path(os.environ['SystemRoot']) / 'System32')}
    log = directory / 'smoke.stderr'

    def call(*args):
        reply = subprocess.check_output([*command, *args], cwd=directory, env=env, timeout=5)
        return json.loads(reply)

    def window():
        handle = None
        while True:
            handle = user32.FindWindowExW(None, handle, 'TBJiNativePet', None)
            if not handle:
                return None
            pid = wintypes.DWORD()
            if user32.GetWindowThreadProcessId(handle, ctypes.byref(pid)) and pid.value == process.pid:
                return handle

    def visible_window():
        handle = window()
        return handle if handle and user32.IsWindowVisible(handle) else None

    def playing():
        lines = log.read_text(encoding='utf-8', errors='replace').splitlines()
        return [line.removeprefix('playing ') for line in lines if line.startswith('playing ')]

    expected_chain = ['eat_in', 'eat', 'eat_out', 'idle']

    def meal_finished():
        clips = playing()
        if 'eat_in' not in clips:
            return False
        start = clips.index('eat_in')
        return clips[start:start + len(expected_chain)] == expected_chain

    with log.open('wb') as output:
        process = subprocess.Popen([*command, '--action-server'], cwd=directory, env=env, stderr=output)
        try:
            handle = wait_for(process, visible_window, 'visible pet window')
            wait_for(process, lambda: 'idle' in playing(), 'decoded idle video')
            catalog = call('--action-list')
            if not catalog['ok'] or not catalog['available']:
                raise RuntimeError(f'Unexpected action list: {catalog}')
            internal = {'walk_right_in', 'walk_right_loop', 'walk_right_out',
                        'walk_left_in', 'walk_left_loop', 'walk_left_out'}
            listed = {item['id'] for item in catalog['actions']}
            missing = sorted(name for name in internal
                             if not (directory / 'assets' / 'motion' / f'{name}.webm').is_file())
            if {'wave', 'eat_in'} - listed or internal & listed or missing:
                raise RuntimeError(f'Unexpected action list: {catalog}; missing={missing}')
            receipt = call('--action-play', 'eat_in')
            if not receipt['ok'] or receipt['state'] != 'accepted':
                raise RuntimeError(f'Unexpected playback receipt: {receipt}')
            wait_for(process, meal_finished, 'eat_in → eat → eat_out → idle')
            status = call('--action-status', str(receipt['requestId']))
            if not status['ok'] or status['playback']['state'] != 'ended':
                raise RuntimeError(f'Unexpected playback status: {status}')
            if not user32.PostMessageW(handle, 0x0010, 0, 0):  # WM_CLOSE
                raise ctypes.WinError(ctypes.get_last_error())
            if process.wait(timeout=5) != 0:
                raise RuntimeError(f'TB Ji failed to exit: {process.returncode}')
        except Exception:
            print(log.read_text(encoding='utf-8', errors='replace'))
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='TB 姬 release smoke ') as temporary:
        directory = Path(temporary)
        count = extract_checked(args.archive, directory)
        smoke(directory)
    print(f'{count} file checksums verified. Windows startup, meal chain, idle and exit passed.')


if __name__ == '__main__':
    main()
