"""Offline VP9 alpha benchmark for TB Ji motion clips.

For each transparent WebM, extract a short segment at native size and frame
rate, re-encode the exact same RGBA frames with libvpx-vp9 at CRF 24/32/40,
and compare each result with the decoded original segment.

Reported per variant:
  * foreground RGB PSNR (reference alpha >= --fg-alpha-threshold), plus the
    worst per-frame PSNR;
  * alpha MAE, alpha PSNR and the IoU of alpha >= --alpha-iou-threshold masks;
  * encoded size and bitrate, compared with the source's bitrate estimate;
  * decode CPU time and peak working set of an ffmpeg/libvpx-vp9 decode;
  * side-by-side colour and alpha preview sheets.

Everything is written under --output-dir (a fresh temp directory by default).
Source assets are only read; samples are capped at 8 seconds.

Windows only. Requires Python 3.10+, numpy and opencv-python. ffmpeg must be
given explicitly; ffprobe defaults to its sibling. No PATH lookup is performed.
"""

import argparse
import csv
import ctypes
import json
import math
import os
import statistics
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes
from datetime import datetime, timezone
from fractions import Fraction
from pathlib import Path

try:
    import cv2
    import numpy as np
except ImportError as error:
    raise SystemExit(
        f'error: missing dependency: {error}. '
        'Install with: python -m pip install numpy opencv-python'
    ) from error

REPO_ROOT = Path(__file__).resolve().parent.parent
MOTION_DIR = REPO_ROOT / 'assets' / 'motion'

PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010
SYNCHRONIZE = 0x00100000
WAIT_TIMEOUT = 0x00000102

CSV_FIELDS = (
    'input', 'width', 'height', 'fps', 'duration_seconds',
    'sample_start_seconds', 'sample_seconds', 'source_bytes',
    'source_bitrate_kbps', 'source_sample_bytes_estimate',
    'crf', 'bytes', 'bitrate_kbps', 'size_ratio',
    'fg_psnr_db', 'fg_psnr_min_db', 'alpha_mae', 'alpha_mae_pct',
    'alpha_psnr_db', 'alpha_iou', 'frames_compared',
    'frames_reference', 'frames_decoded', 'decode_cpu_ms',
    'decode_wall_ms', 'decode_cpu_ratio', 'peak_working_set_mib',
)

EPILOG = """\
measurement details:
  reference     output-seek a short segment from the source, decode it with
                the libvpx-vp9 decoder and write lossless RGBA PNG frames;
                every CRF variant is encoded from that same frame sequence.
  size/fps      the encoded file is probed and must keep the source width,
                height and frame rate.
  transparency  the reference sample must contain alpha < 255, and every
                decoded variant must retain alpha < 255 somewhere; otherwise
                the input is not transparent or the variant lost its alpha.
  fg PSNR       RGB PSNR over pixels whose reference alpha is at least
                --fg-alpha-threshold; aggregate SSE/count over all frames.
  alpha         MAE in 0..255 over every pixel, PSNR of the alpha plane, and
                mean IoU of alpha >= --alpha-iou-threshold masks.
  size%         variant bytes / (source overall bitrate * sample seconds);
                the source sample is estimated, not re-muxed.
  decode CPU    user+kernel time of `ffmpeg -c:v libvpx-vp9 ... -f null -`,
                median of --decode-runs runs; wall time and the process peak
                working set are reported alongside. Both include ffmpeg
                startup, so treat them as relative numbers between variants.
  previews      checkerboard-composited colour sheet and an alpha sheet, one
                row per sampled frame and one column per variant plus the
                original.
"""


def fail(message):
    raise SystemExit(f'error: {message}')


def run(command, description):
    completed = subprocess.run(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding='utf-8',
        errors='replace',
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    if completed.returncode != 0:
        detail = '\n'.join(completed.stderr.strip().splitlines()[-8:])
        fail(f'{description} failed ({completed.returncode}):\n{detail}')
    return completed


def as_float(mapping, key):
    try:
        return float(mapping[key])
    except (KeyError, TypeError, ValueError):
        return None


def frame_rate(stream, path):
    for key in ('avg_frame_rate', 'r_frame_rate'):
        text = stream.get(key)
        if not text or text in ('0/0', 'N/A'):
            continue
        try:
            value = Fraction(text)
        except (ValueError, ZeroDivisionError):
            continue
        if value > 0:
            return value
    fail(f'{path}: could not determine a positive frame rate')


def probe(ffprobe, path):
    completed = run(
        [
            str(ffprobe), '-hide_banner', '-v', 'error',
            '-select_streams', 'v:0',
            '-show_entries',
            'stream=codec_name,width,height,pix_fmt,r_frame_rate,'
            'avg_frame_rate,duration,nb_frames,bit_rate',
            '-show_entries', 'format=duration,size,bit_rate',
            '-of', 'json', str(path),
        ],
        f'ffprobe {path.name}',
    )
    try:
        data = json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        fail(f'ffprobe returned invalid JSON for {path}: {error}')
    streams = data.get('streams') or []
    if not streams:
        fail(f'{path}: no video stream')
    stream = streams[0]
    container = data.get('format') or {}

    width = int(stream.get('width') or 0)
    height = int(stream.get('height') or 0)
    if width <= 0 or height <= 0:
        fail(f'{path}: invalid video dimensions')
    pix_fmt = stream.get('pix_fmt') or ''

    fps = frame_rate(stream, path)
    duration = as_float(container, 'duration')
    if duration is None:
        duration = as_float(stream, 'duration')
    if duration is None:
        frames = as_float(stream, 'nb_frames')
        if frames:
            duration = frames / float(fps)
    if not duration or duration <= 0:
        fail(f'{path}: could not determine duration')

    size = as_float(container, 'size')
    if size is None:
        size = path.stat().st_size
    bitrate = as_float(container, 'bit_rate')
    if bitrate is None:
        bitrate = as_float(stream, 'bit_rate')
    if not bitrate:
        bitrate = size * 8.0 / duration

    return {
        'width': width,
        'height': height,
        'pix_fmt': pix_fmt,
        'codec': stream.get('codec_name') or '',
        'fps': fps,
        'duration': duration,
        'size': int(size),
        'bitrate': float(bitrate),
    }


def parse_variants(text):
    values = []
    for part in text.split(','):
        part = part.strip()
        if not part:
            continue
        try:
            value = int(part)
        except ValueError as error:
            raise argparse.ArgumentTypeError(f'not an integer: {part}') from error
        if not 0 <= value <= 63:
            raise argparse.ArgumentTypeError('CRF must be within 0..63')
        if value not in values:
            values.append(value)
    if not values:
        raise argparse.ArgumentTypeError('at least one CRF is required')
    return values


def parse_sample_start(text):
    if text == 'auto':
        return 'auto'
    try:
        return float(text)
    except ValueError as error:
        raise argparse.ArgumentTypeError("expected 'auto' or seconds") from error


def expand_inputs(values):
    sources = []
    seen = set()
    for value in values:
        path = Path(value).resolve()
        if path.is_dir():
            candidates = sorted(path.glob('*.webm'))
            if not candidates:
                fail(f'no .webm files in {path}')
        elif path.is_file():
            candidates = [path]
        else:
            fail(f'input not found: {path}')
        for candidate in candidates:
            if candidate not in seen:
                seen.add(candidate)
                sources.append(candidate)
    return sources


def slugify(path, used):
    base = ''.join(
        character if character.isalnum() or character in '._-' else '_'
        for character in path.stem
    ).strip('._-') or 'clip'
    candidate = base
    index = 2
    while candidate in used:
        candidate = f'{base}-{index}'
        index += 1
    used.add(candidate)
    return candidate


def guard_output(output):
    motion = MOTION_DIR.resolve()
    if output == motion or motion in output.parents:
        fail(f'refusing to write inside the official motion assets: {motion}')


def frame_files(directory):
    return sorted(directory.glob('frame-*.png'))


def extract_reference(ffmpeg, source, start, duration, fps, directory):
    directory.mkdir(parents=True, exist_ok=True)
    pattern = directory / 'frame-%05d.png'
    run(
        [
            str(ffmpeg), '-hide_banner', '-nostdin', '-v', 'error', '-y',
            '-c:v', 'libvpx-vp9', '-i', str(source),
            '-ss', f'{start:.3f}', '-t', f'{duration:.3f}',
            '-map', '0:v:0', '-an', '-sn', '-dn',
            '-fps_mode', 'cfr', '-r', f'{fps.numerator}/{fps.denominator}',
            '-pix_fmt', 'rgba', '-start_number', '0', str(pattern),
        ],
        f'extract reference frames from {source.name}',
    )


def encode_variant(ffmpeg, pattern, fps, crf, output, cpu_used, threads, gop):
    run(
        [
            str(ffmpeg), '-hide_banner', '-nostdin', '-v', 'error', '-y',
            '-framerate', f'{fps.numerator}/{fps.denominator}',
            '-start_number', '0', '-i', str(pattern),
            '-an', '-c:v', 'libvpx-vp9', '-pix_fmt', 'yuva420p', '-b:v', '0',
            '-crf', str(crf), '-auto-alt-ref', '0', '-lag-in-frames', '0',
            '-row-mt', '1', '-cpu-used', str(cpu_used), '-deadline', 'good',
            '-threads', str(threads), '-g', str(gop),
            '-metadata:s:v:0', 'alpha_mode=1', str(output),
        ],
        f'encode CRF {crf} ({output.name})',
    )


def decode_frames(ffmpeg, source, directory, threads):
    directory.mkdir(parents=True, exist_ok=True)
    pattern = directory / 'frame-%05d.png'
    run(
        [
            str(ffmpeg), '-hide_banner', '-nostdin', '-v', 'error', '-y',
            '-threads', str(threads), '-c:v', 'libvpx-vp9', '-i', str(source),
            '-map', '0:v:0', '-an', '-sn', '-dn',
            '-fps_mode', 'passthrough', '-pix_fmt', 'rgba',
            '-start_number', '0', str(pattern),
        ],
        f'decode frames from {source.name}',
    )


class FILETIME(ctypes.Structure):
    _fields_ = [
        ('dwLowDateTime', wintypes.DWORD),
        ('dwHighDateTime', wintypes.DWORD),
    ]


class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [
        ('cb', wintypes.DWORD),
        ('PageFaultCount', wintypes.DWORD),
        ('PeakWorkingSetSize', ctypes.c_size_t),
        ('WorkingSetSize', ctypes.c_size_t),
        ('QuotaPeakPagedPoolUsage', ctypes.c_size_t),
        ('QuotaPagedPoolUsage', ctypes.c_size_t),
        ('QuotaPeakNonPagedPoolUsage', ctypes.c_size_t),
        ('QuotaNonPagedPoolUsage', ctypes.c_size_t),
        ('PagefileUsage', ctypes.c_size_t),
        ('PeakPagefileUsage', ctypes.c_size_t),
        ('PrivateUsage', ctypes.c_size_t),
    ]


_PROCESS_API = None


def process_api():
    global _PROCESS_API
    if _PROCESS_API is None:
        kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
        psapi = ctypes.WinDLL('psapi', use_last_error=True)
        kernel32.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        kernel32.OpenProcess.restype = wintypes.HANDLE
        kernel32.CloseHandle.argtypes = (wintypes.HANDLE,)
        kernel32.CloseHandle.restype = wintypes.BOOL
        kernel32.WaitForSingleObject.argtypes = (wintypes.HANDLE, wintypes.DWORD)
        kernel32.WaitForSingleObject.restype = wintypes.DWORD
        kernel32.GetProcessTimes.argtypes = (
            wintypes.HANDLE,
            ctypes.POINTER(FILETIME),
            ctypes.POINTER(FILETIME),
            ctypes.POINTER(FILETIME),
            ctypes.POINTER(FILETIME),
        )
        kernel32.GetProcessTimes.restype = wintypes.BOOL
        psapi.GetProcessMemoryInfo.argtypes = (
            wintypes.HANDLE,
            ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX),
            wintypes.DWORD,
        )
        psapi.GetProcessMemoryInfo.restype = wintypes.BOOL
        _PROCESS_API = (kernel32, psapi)
    return _PROCESS_API


def filetime_seconds(value):
    return ((value.dwHighDateTime << 32) | value.dwLowDateTime) / 10_000_000.0


def monitor_process(process):
    kernel32, psapi = process_api()
    handle = kernel32.OpenProcess(
        PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | SYNCHRONIZE,
        False,
        process.pid,
    )
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())

    cpu_seconds = 0.0
    peak_bytes = 0

    def sample():
        nonlocal cpu_seconds, peak_bytes
        creation = FILETIME()
        exit_time = FILETIME()
        kernel = FILETIME()
        user = FILETIME()
        if not kernel32.GetProcessTimes(
            handle,
            ctypes.byref(creation),
            ctypes.byref(exit_time),
            ctypes.byref(kernel),
            ctypes.byref(user),
        ):
            raise ctypes.WinError(ctypes.get_last_error())
        cpu_seconds = filetime_seconds(kernel) + filetime_seconds(user)
        counters = PROCESS_MEMORY_COUNTERS_EX()
        counters.cb = ctypes.sizeof(counters)
        if psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            peak_bytes = max(
                peak_bytes,
                int(counters.PeakWorkingSetSize),
                int(counters.WorkingSetSize),
            )

    try:
        while True:
            code = kernel32.WaitForSingleObject(handle, 20)
            sample()
            if code == WAIT_TIMEOUT:
                continue
            if code != 0:
                raise ctypes.WinError(ctypes.get_last_error())
            break
        sample()
    finally:
        kernel32.CloseHandle(handle)

    if peak_bytes == 0:
        raise RuntimeError('GetProcessMemoryInfo returned no working-set data')
    return cpu_seconds, peak_bytes


def measure_decode(ffmpeg, source, threads, runs, log_dir):
    results = []
    for index in range(runs):
        log_path = log_dir / f'decode-{index}.log'
        start = time.perf_counter()
        with log_path.open('wb') as log:
            process = subprocess.Popen(
                [
                    str(ffmpeg), '-hide_banner', '-nostdin', '-v', 'error',
                    '-threads', str(threads), '-c:v', 'libvpx-vp9',
                    '-i', str(source), '-map', '0:v:0', '-an', '-sn', '-dn',
                    '-f', 'null', '-',
                ],
                stdout=subprocess.DEVNULL,
                stderr=log,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            cpu_seconds, peak_bytes = monitor_process(process)
            process.wait()
        wall_seconds = time.perf_counter() - start
        if process.returncode != 0:
            detail = log_path.read_text(encoding='utf-8', errors='replace').strip()
            fail(f'decode failed for {source.name}:\n{detail}')
        results.append({
            'cpu_seconds': cpu_seconds,
            'wall_seconds': wall_seconds,
            'peak_working_set_bytes': peak_bytes,
        })

    cpu_ms = statistics.median([run['cpu_seconds'] for run in results]) * 1000.0
    wall_ms = statistics.median([run['wall_seconds'] for run in results]) * 1000.0
    return {
        'runs': results,
        'cpu_ms_median': cpu_ms,
        'wall_ms_median': wall_ms,
        'cpu_ratio_median': cpu_ms / wall_ms if wall_ms else None,
        'peak_working_set_mib': max(
            run['peak_working_set_bytes'] for run in results
        ) / (1024 * 1024),
    }


def read_rgba(path):
    buffer = np.fromfile(str(path), dtype=np.uint8)
    image = cv2.imdecode(buffer, cv2.IMREAD_UNCHANGED)
    if image is None:
        fail(f'could not read image: {path}')
    if image.ndim == 2:
        return cv2.cvtColor(image, cv2.COLOR_GRAY2RGBA)
    if image.shape[2] == 3:
        return cv2.cvtColor(image, cv2.COLOR_BGR2RGBA)
    return cv2.cvtColor(image, cv2.COLOR_BGRA2RGBA)


def write_png(path, rgb):
    ok, buffer = cv2.imencode('.png', cv2.cvtColor(rgb, cv2.COLOR_RGB2BGR))
    if not ok:
        fail(f'could not encode preview: {path}')
    buffer.tofile(str(path))


def has_transparency(directory):
    for path in frame_files(directory):
        if int(read_rgba(path)[..., 3].min()) < 255:
            return True
    return False


def psnr(sse, count):
    if count <= 0:
        return None
    if sse <= 0.0:
        return 99.0
    return 10.0 * math.log10(255.0 * 255.0 / (sse / count))


def compare_frames(reference_dir, decoded_dir, fg_threshold, iou_threshold):
    references = frame_files(reference_dir)
    decoded = frame_files(decoded_dir)
    count = min(len(references), len(decoded))
    if count == 0:
        fail(f'no decoded frames in {decoded_dir}')

    fg_sse = 0.0
    fg_count = 0
    alpha_sse = 0.0
    alpha_abs = 0.0
    alpha_count = 0
    alpha_max = 0.0
    result_min_alpha = 255
    per_frame = []
    ious = []

    for reference_path, decoded_path in zip(references[:count], decoded[:count]):
        reference = read_rgba(reference_path)
        result = read_rgba(decoded_path)
        if reference.shape != result.shape:
            fail(
                f'frame size changed: {reference.shape} vs {result.shape} '
                f'({decoded_path.name})'
            )

        mask = reference[..., 3] >= fg_threshold
        if mask.any():
            delta = (
                reference[..., :3][mask].astype(np.float64)
                - result[..., :3][mask].astype(np.float64)
            )
            frame_sse = float(np.square(delta).sum())
            fg_sse += frame_sse
            fg_count += delta.size
            per_frame.append(psnr(frame_sse, delta.size))
        else:
            per_frame.append(None)

        reference_alpha = reference[..., 3].astype(np.float64)
        result_alpha = result[..., 3].astype(np.float64)
        result_min_alpha = min(result_min_alpha, int(result[..., 3].min()))
        delta_alpha = reference_alpha - result_alpha
        alpha_sse += float(np.square(delta_alpha).sum())
        alpha_abs += float(np.abs(delta_alpha).sum())
        alpha_count += delta_alpha.size
        alpha_max = max(alpha_max, float(np.abs(delta_alpha).max()))

        reference_mask = reference_alpha >= iou_threshold
        result_mask = result_alpha >= iou_threshold
        union = int(np.count_nonzero(reference_mask | result_mask))
        ious.append(
            1.0 if union == 0
            else int(np.count_nonzero(reference_mask & result_mask)) / union
        )

    if result_min_alpha == 255:
        fail(f'{decoded_dir}: alpha channel was lost')

    scored = [value for value in per_frame if value is not None]
    return {
        'frames_reference': len(references),
        'frames_decoded': len(decoded),
        'frames_compared': count,
        'fg_psnr_db': psnr(fg_sse, fg_count),
        'fg_psnr_min_db': min(scored) if scored else None,
        'alpha_psnr_db': psnr(alpha_sse, alpha_count),
        'alpha_mae': alpha_abs / alpha_count,
        'alpha_mae_pct': alpha_abs / alpha_count / 255.0 * 100.0,
        'alpha_max_error': alpha_max,
        'alpha_iou': sum(ious) / len(ious),
    }


def checkerboard(height, width, size=16):
    yy, xx = np.mgrid[0:height, 0:width]
    light = (((yy // size) + (xx // size)) & 1).astype(bool)
    board = np.where(light, 200, 120).astype(np.uint8)
    return np.dstack([board, board, board])


def composite(image):
    height, width = image.shape[:2]
    rgb = image[..., :3].astype(np.uint32)
    alpha = image[..., 3:4].astype(np.uint32)
    board = checkerboard(height, width).astype(np.uint32)
    return ((rgb * alpha + board * (255 - alpha) + 127) // 255).astype(np.uint8)


def make_tile(image, label, max_width, alpha=False):
    if alpha:
        plane = image[..., 3]
        picture = np.dstack([plane, plane, plane])
    else:
        picture = composite(image)

    height, width = picture.shape[:2]
    if width > max_width:
        scale = max_width / width
        picture = cv2.resize(
            picture,
            (max_width, max(1, round(height * scale))),
            interpolation=cv2.INTER_AREA,
        )

    bar = 22
    tile = np.full((picture.shape[0] + bar, picture.shape[1], 3), 24, np.uint8)
    tile[:picture.shape[0]] = picture

    scale = 0.45
    (text_width, _), _ = cv2.getTextSize(
        label, cv2.FONT_HERSHEY_SIMPLEX, scale, 1
    )
    available = tile.shape[1] - 12
    if text_width > available:
        scale *= available / text_width
    cv2.putText(
        tile, label, (6, tile.shape[0] - 6),
        cv2.FONT_HERSHEY_SIMPLEX, scale, (240, 240, 240), 1, cv2.LINE_AA,
    )
    return tile


def build_preview(reference_dir, variants, output_path, title, max_width,
                  frame_count, alpha=False):
    references = frame_files(reference_dir)
    if not references:
        return None

    count = min(len(references), frame_count)
    indices = sorted(set(
        np.linspace(0, len(references) - 1, count).round().astype(int).tolist()
    ))
    rows = []
    for index in indices:
        tiles = [
            make_tile(read_rgba(references[index]), 'original', max_width, alpha)
        ]
        for variant in variants:
            frames = frame_files(Path(variant['decoded_dir']))
            if index < len(frames):
                tiles.append(
                    make_tile(read_rgba(frames[index]), variant['label'],
                              max_width, alpha)
                )
            else:
                placeholder = np.full_like(tiles[0], 40)
                cv2.putText(
                    placeholder, 'missing', (8, 24),
                    cv2.FONT_HERSHEY_SIMPLEX, 0.5, (200, 200, 200), 1,
                    cv2.LINE_AA,
                )
                tiles.append(placeholder)
        rows.append(tiles)

    gap = 8
    title_height = 30
    tile_height, tile_width = rows[0][0].shape[:2]
    columns = len(rows[0])
    canvas = np.full(
        (
            title_height + len(rows) * tile_height + (len(rows) + 1) * gap,
            columns * tile_width + (columns + 1) * gap,
            3,
        ),
        236,
        np.uint8,
    )

    scale = 0.55
    (text_width, _), _ = cv2.getTextSize(
        title, cv2.FONT_HERSHEY_SIMPLEX, scale, 1
    )
    available = canvas.shape[1] - 2 * gap
    if text_width > available:
        scale *= available / text_width
    cv2.putText(
        canvas, title, (gap, 21),
        cv2.FONT_HERSHEY_SIMPLEX, scale, (30, 30, 30), 1, cv2.LINE_AA,
    )

    for row_index, tiles in enumerate(rows):
        y = title_height + gap + row_index * (tile_height + gap)
        for column, tile in enumerate(tiles):
            x = gap + column * (tile_width + gap)
            canvas[y:y + tile_height, x:x + tile_width] = tile

    write_png(output_path, canvas)
    return output_path


def number_text(value, digits=1):
    return 'n/a' if value is None else f'{value:.{digits}f}'


def print_summary(results):
    for record in results:
        print()
        print(
            f"{record['input']}  {record['width']}x{record['height']}  "
            f"{record['fps']:.3f} fps  {record['duration_seconds']:.2f}s"
        )
        print(
            f"  sample {record['sample_start_seconds']:.2f}s + "
            f"{record['sample_seconds']:.2f}s "
            f"({record['reference_frames']} frames)  source "
            f"{record['source_bytes'] / 1024:.1f} KiB @ "
            f"{record['source_bitrate_kbps']:.0f} kbps"
        )
        print(
            f"  {'variant':<8}{'KiB':>9}{'kbps':>8}{'size%':>7}"
            f"{'fgPSNR':>8}{'min':>7}{'aMAE':>7}{'aPSNR':>7}"
            f"{'IoU':>6}{'cpu ms':>8}{'WS MiB':>8}"
        )
        for variant in record['variants']:
            quality = variant['quality']
            ratio = variant['size_ratio']
            print(
                f"  {variant['name']:<8}"
                f"{variant['bytes'] / 1024:>9.1f}"
                f"{variant['bitrate_kbps']:>8.0f}"
                f"{(ratio * 100.0 if ratio is not None else float('nan')):>7.1f}"
                f"{number_text(quality['fg_psnr_db']):>8}"
                f"{number_text(quality['fg_psnr_min_db']):>7}"
                f"{quality['alpha_mae']:>7.2f}"
                f"{number_text(quality['alpha_psnr_db']):>7}"
                f"{quality['alpha_iou']:>6.3f}"
                f"{variant['decode']['cpu_ms_median']:>8.1f}"
                f"{variant['decode']['peak_working_set_mib']:>8.1f}"
            )
        print(f"  colour preview: {record['previews']['color']}")
        print(f"  alpha preview:  {record['previews']['alpha']}")


def write_results(output, results, recipe, ffmpeg, ffprobe):
    payload = {
        'generated_at': datetime.now(timezone.utc).isoformat(timespec='seconds'),
        'ffmpeg': str(ffmpeg),
        'ffprobe': str(ffprobe),
        'recipe': recipe,
        'inputs': results,
    }
    json_path = output / 'bench.json'
    json_path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=2),
        encoding='utf-8',
    )

    csv_path = output / 'bench.csv'
    with csv_path.open('w', encoding='utf-8-sig', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=CSV_FIELDS)
        writer.writeheader()
        for record in results:
            for variant in record['variants']:
                quality = variant['quality']
                decode = variant['decode']
                writer.writerow({
                    'input': record['input'],
                    'width': record['width'],
                    'height': record['height'],
                    'fps': record['fps'],
                    'duration_seconds': record['duration_seconds'],
                    'sample_start_seconds': record['sample_start_seconds'],
                    'sample_seconds': record['sample_seconds'],
                    'source_bytes': record['source_bytes'],
                    'source_bitrate_kbps': record['source_bitrate_kbps'],
                    'source_sample_bytes_estimate':
                        record['source_sample_bytes_estimate'],
                    'crf': variant['crf'],
                    'bytes': variant['bytes'],
                    'bitrate_kbps': variant['bitrate_kbps'],
                    'size_ratio': variant['size_ratio'],
                    'fg_psnr_db': quality['fg_psnr_db'],
                    'fg_psnr_min_db': quality['fg_psnr_min_db'],
                    'alpha_mae': quality['alpha_mae'],
                    'alpha_mae_pct': quality['alpha_mae_pct'],
                    'alpha_psnr_db': quality['alpha_psnr_db'],
                    'alpha_iou': quality['alpha_iou'],
                    'frames_compared': quality['frames_compared'],
                    'frames_reference': quality['frames_reference'],
                    'frames_decoded': quality['frames_decoded'],
                    'decode_cpu_ms': decode['cpu_ms_median'],
                    'decode_wall_ms': decode['wall_ms_median'],
                    'decode_cpu_ratio': decode['cpu_ratio_median'],
                    'peak_working_set_mib': decode['peak_working_set_mib'],
                })
    return json_path, csv_path


def build_parser():
    parser = argparse.ArgumentParser(
        description='Benchmark VP9 alpha quality, size and decode cost for TB Ji motion clips.',
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=EPILOG,
    )
    parser.add_argument(
        'inputs', nargs='+',
        help='transparent .webm files, or directories containing them',
    )
    parser.add_argument(
        '--ffmpeg', required=True,
        help='explicit path to ffmpeg.exe (no PATH lookup)',
    )
    parser.add_argument(
        '--ffprobe',
        help='explicit path to ffprobe.exe; defaults to ffprobe.exe next to --ffmpeg',
    )
    parser.add_argument(
        '--output-dir',
        help='directory for work files, previews, bench.json and bench.csv; '
             'defaults to a fresh temp directory',
    )
    parser.add_argument(
        '--sample-seconds', type=float, default=2.0,
        help='sample length, 0.2..8.0 seconds (default 2.0)',
    )
    parser.add_argument(
        '--sample-start', type=parse_sample_start, default='auto',
        help="'auto' centres the sample; otherwise a start time in seconds",
    )
    parser.add_argument(
        '--variants', type=parse_variants, default=parse_variants('24,32,40'),
        help='comma-separated CRF values (default 24,32,40)',
    )
    parser.add_argument('--cpu-used', type=int, default=2, help='libvpx cpu-used (default 2)')
    parser.add_argument('--encode-threads', type=int, default=4, help='encoder threads (default 4)')
    parser.add_argument('--gop-seconds', type=float, default=2.0, help='GOP length in seconds (default 2.0)')
    parser.add_argument('--decode-runs', type=int, default=3, help='decode repetitions (default 3)')
    parser.add_argument('--decode-threads', type=int, default=1, help='decoder threads (default 1)')
    parser.add_argument(
        '--fg-alpha-threshold', type=int, default=16,
        help='reference alpha used for foreground PSNR (default 16)',
    )
    parser.add_argument(
        '--alpha-iou-threshold', type=int, default=128,
        help='alpha threshold for mask IoU (default 128)',
    )
    parser.add_argument('--preview-frames', type=int, default=3, help='frames per preview sheet (default 3)')
    parser.add_argument('--preview-max-width', type=int, default=480, help='preview tile width cap (default 480)')
    return parser


def main():
    args = build_parser().parse_args()

    if os.name != 'nt':
        fail('this benchmark uses Windows process APIs')
    if not 0.2 <= args.sample_seconds <= 8.0:
        fail('--sample-seconds must be between 0.2 and 8.0 (short samples only)')
    if not 0 <= args.cpu_used <= 8:
        fail('--cpu-used must be between 0 and 8')
    if args.encode_threads < 1 or args.decode_threads < 1:
        fail('thread counts must be at least 1')
    if args.decode_runs < 1:
        fail('--decode-runs must be at least 1')
    if args.gop_seconds <= 0:
        fail('--gop-seconds must be positive')
    if not 0 <= args.fg_alpha_threshold <= 255:
        fail('--fg-alpha-threshold must be within 0..255')
    if not 0 <= args.alpha_iou_threshold <= 255:
        fail('--alpha-iou-threshold must be within 0..255')
    if args.preview_frames < 1 or args.preview_max_width < 64:
        fail('--preview-frames must be >= 1 and --preview-max-width >= 64')

    ffmpeg = Path(args.ffmpeg).resolve()
    if not ffmpeg.is_file():
        fail(f'ffmpeg not found: {ffmpeg}')
    ffprobe = (
        Path(args.ffprobe).resolve() if args.ffprobe
        else ffmpeg.with_name('ffprobe.exe')
    )
    if not ffprobe.is_file():
        fail(f'ffprobe not found: {ffprobe} (pass --ffprobe explicitly)')

    if args.output_dir:
        output = Path(args.output_dir).resolve()
    else:
        output = Path(tempfile.mkdtemp(prefix='tbji-motion-bench-'))
    guard_output(output)
    if output.exists() and not output.is_dir():
        fail(f'output path is not a directory: {output}')
    if output.exists() and any(output.iterdir()):
        fail(f'{output} is not empty; choose another --output-dir')
    output.mkdir(parents=True, exist_ok=True)
    preview_dir = output / 'previews'
    preview_dir.mkdir(exist_ok=True)

    sources = expand_inputs(args.inputs)
    recipe = {
        'encoder': 'libvpx-vp9',
        'decoder': 'libvpx-vp9',
        'pix_fmt': 'yuva420p',
        'crf': args.variants,
        'cpu_used': args.cpu_used,
        'deadline': 'good',
        'auto_alt_ref': 0,
        'lag_in_frames': 0,
        'row_mt': 1,
        'encode_threads': args.encode_threads,
        'gop_seconds': args.gop_seconds,
        'decode_threads': args.decode_threads,
        'decode_runs': args.decode_runs,
        'sample_seconds': args.sample_seconds,
        'fg_alpha_threshold': args.fg_alpha_threshold,
        'alpha_iou_threshold': args.alpha_iou_threshold,
    }

    print(f'output: {output}')
    used_slugs = set()
    results = []

    for source in sources:
        info = probe(ffprobe, source)
        sample_seconds = min(args.sample_seconds, info['duration'])
        if args.sample_start == 'auto':
            start = max(0.0, (info['duration'] - sample_seconds) / 2.0)
        else:
            start = min(
                max(0.0, args.sample_start),
                max(0.0, info['duration'] - sample_seconds),
            )

        slug = slugify(source, used_slugs)
        work = output / 'work' / slug
        work.mkdir(parents=True)

        reference_dir = work / 'reference'
        extract_reference(
            ffmpeg, source, start, sample_seconds, info['fps'], reference_dir
        )
        references = frame_files(reference_dir)
        if not references:
            fail(f'{source}: reference extraction produced no frames')
        if not has_transparency(reference_dir):
            fail(f'{source}: sample has no transparent pixels; '
                 'expected a transparent WebM')
        actual_seconds = len(references) / float(info['fps'])
        gop = max(1, round(float(info['fps']) * args.gop_seconds))

        record = {
            'input': str(source),
            'slug': slug,
            'codec': info['codec'],
            'pix_fmt': info['pix_fmt'],
            'width': info['width'],
            'height': info['height'],
            'fps': float(info['fps']),
            'fps_text': f'{info["fps"].numerator}/{info["fps"].denominator}',
            'duration_seconds': info['duration'],
            'source_bytes': info['size'],
            'source_bitrate_kbps': info['bitrate'] / 1000.0,
            'sample_start_seconds': start,
            'sample_seconds': actual_seconds,
            'reference_frames': len(references),
            'gop_frames': gop,
            'source_sample_bytes_estimate':
                info['bitrate'] / 8.0 * actual_seconds,
            'variants': [],
        }

        print(
            f'[{slug}] {info["width"]}x{info["height"]} '
            f'{float(info["fps"]):.3f} fps, sample {start:.2f}s + '
            f'{actual_seconds:.2f}s ({len(references)} frames)',
            file=sys.stderr,
        )

        for crf in args.variants:
            variant_dir = work / f'crf{crf}'
            variant_dir.mkdir()
            encoded = variant_dir / 'encoded.webm'
            encode_variant(
                ffmpeg, reference_dir / 'frame-%05d.png', info['fps'], crf,
                encoded, args.cpu_used, args.encode_threads, gop,
            )
            encoded_info = probe(ffprobe, encoded)
            if (
                encoded_info['width'] != info['width']
                or encoded_info['height'] != info['height']
            ):
                fail(
                    f'CRF {crf}: size changed to '
                    f'{encoded_info["width"]}x{encoded_info["height"]}'
                )
            if abs(float(encoded_info['fps']) - float(info['fps'])) > 0.01:
                fail(
                    f'CRF {crf}: frame rate changed to '
                    f'{float(encoded_info["fps"]):.3f}'
                )

            decoded_dir = variant_dir / 'decoded'
            decode_frames(
                ffmpeg, encoded, decoded_dir, args.decode_threads
            )
            quality = compare_frames(
                reference_dir, decoded_dir,
                args.fg_alpha_threshold, args.alpha_iou_threshold,
            )
            decode = measure_decode(
                ffmpeg, encoded, args.decode_threads, args.decode_runs,
                variant_dir,
            )

            size = encoded.stat().st_size
            bitrate_kbps = size * 8.0 / actual_seconds / 1000.0
            source_estimate = record['source_sample_bytes_estimate']
            size_ratio = size / source_estimate if source_estimate else None
            label = (
                f'CRF{crf}  {number_text(quality["fg_psnr_db"])}dB  '
                f'{size / 1024:.0f}KiB'
            )
            record['variants'].append({
                'crf': crf,
                'name': f'crf{crf}',
                'label': label,
                'file': str(encoded),
                'decoded_dir': str(decoded_dir),
                'bytes': size,
                'bitrate_kbps': bitrate_kbps,
                'size_ratio': size_ratio,
                'encoded': {
                    'width': encoded_info['width'],
                    'height': encoded_info['height'],
                    'fps': float(encoded_info['fps']),
                    'pix_fmt': encoded_info['pix_fmt'],
                },
                'quality': quality,
                'alpha_verified': True,
                'decode': decode,
            })
            print(
                f'[{slug}] {label}  alpha MAE '
                f'{quality["alpha_mae"]:.2f}  cpu '
                f'{decode["cpu_ms_median"]:.0f}ms  ws '
                f'{decode["peak_working_set_mib"]:.1f}MiB',
                file=sys.stderr,
            )

        title = (
            f'{source.name}  {info["width"]}x{info["height"]}  '
            f'{float(info["fps"]):.2f}fps  sample {start:.2f}s+'
            f'{actual_seconds:.2f}s'
        )
        color_path = preview_dir / f'{slug}-color.png'
        alpha_path = preview_dir / f'{slug}-alpha.png'
        build_preview(
            reference_dir, record['variants'], color_path, title,
            args.preview_max_width, args.preview_frames, False,
        )
        build_preview(
            reference_dir, record['variants'], alpha_path, title,
            args.preview_max_width, args.preview_frames, True,
        )
        record['previews'] = {
            'color': str(color_path),
            'alpha': str(alpha_path),
        }
        results.append(record)
        write_results(output, results, recipe, ffmpeg, ffprobe)

    json_path, csv_path = write_results(
        output, results, recipe, ffmpeg, ffprobe
    )
    print_summary(results)
    print()
    print(f'results:  {json_path}')
    print(f'csv:      {csv_path}')
    print(f'previews: {preview_dir}')


if __name__ == '__main__':
    main()
