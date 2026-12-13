"""Calibrate a transparent VP9 Alpha motion clip against the built-in idle loop.

Geometry (ticket 08)
    Sample the first and last stance windows.  The median silhouette centre and
    sole line are matched to the same measurements from ``idle.webm`` with one
    fixed scale/translation for the whole clip.  Every frame is scanned first,
    so the transform is shrunk or nudged only as far as needed to keep the
    busiest pose inside the canvas.

Colour (ticket 09)
    The calibrated stance is compared with the idle stance in three normalised
    body bands.  Per-band RGB gains are computed with a hard clamp and applied
    through one fixed row ramp for the whole clip.  No frame-local statistics
    are used, so the grade cannot shimmer from frame to frame.

Both passes stream RGBA frames through FFmpeg (libvpx-vp9), preserve the source
frame rate and alpha, never write the source file, and produce a JSON analysis
report plus a checkerboard contact sheet.

Examples::

    python scripts/calibrate_motion.py assets/motion/wave.webm \
        -o out/wave.calibrated.webm

    # Sleeping clips keep a seated pose, so keep their own placement.
    python scripts/calibrate_motion.py assets/motion/sleep_loop.webm \
        -o out/sleep_loop.calibrated.webm --disable-geometry
"""

from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass
from datetime import datetime, timezone
from fractions import Fraction
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

try:
    import cv2
    import numpy as np
except ImportError as error:  # pragma: no cover - dependency guard
    raise SystemExit(
        'calibrate_motion.py requires numpy and opencv-python '
        f'({error})'
    ) from error


ROOT = Path(__file__).resolve().parent.parent
DEFAULT_REFERENCE = ROOT / 'assets' / 'motion' / 'idle.webm'
ALPHA_FOREGROUND = 128
ALPHA_SOLID = 200
BAND_EDGES = (0.0, 0.46, 0.74, 1.0)
BAND_LABELS = ('upper', 'middle', 'lower')


class CalibrationError(RuntimeError):
    """A problem that should be printed without a traceback."""


# --------------------------------------------------------------------------- #
# Process and probe helpers
# --------------------------------------------------------------------------- #


def resolve_executable(value, label):
    resolved = shutil.which(value)
    if resolved is None:
        raise CalibrationError(
            f'{label} not found: {value!r}; install FFmpeg or pass --{label}'
        )
    return resolved


def derive_ffprobe(ffmpeg):
    path = Path(ffmpeg)
    sibling = path.with_name('ffprobe' + path.suffix)
    if sibling.is_file():
        return str(sibling)
    return 'ffprobe'


def run_capture(command, what):
    try:
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    except OSError as error:
        raise CalibrationError(f'{what}: {error}') from error
    if result.returncode:
        detail = result.stderr.decode('utf-8', errors='replace').strip()
        raise CalibrationError(f'{what} failed: {detail[-2000:]}')
    return result.stdout


def tool_version(tool):
    try:
        result = subprocess.run(
            [tool, '-version'], stdout=subprocess.PIPE, stderr=subprocess.STDOUT
        )
    except OSError:
        return None
    if result.returncode:
        return None
    for line in result.stdout.decode('utf-8', errors='replace').splitlines():
        if line.strip():
            return line.strip()
    return None


def check_vp9_capabilities(ffmpeg):
    encoders = run_capture([ffmpeg, '-hide_banner', '-encoders'], 'ffmpeg -encoders')
    decoders = run_capture([ffmpeg, '-hide_banner', '-decoders'], 'ffmpeg -decoders')
    if b'libvpx-vp9' not in encoders:
        raise CalibrationError(
            f'{ffmpeg} has no libvpx-vp9 encoder; use a build with libvpx'
        )
    if b'libvpx-vp9' not in decoders:
        raise CalibrationError(
            f'{ffmpeg} has no libvpx-vp9 decoder; use a build with libvpx'
        )


def parse_rate(value):
    if not value:
        return None
    try:
        rate = Fraction(value)
    except (ValueError, ZeroDivisionError):
        return None
    return rate if rate > 0 else None


def parse_float(value):
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


@dataclass
class VideoInfo:
    path: Path
    codec: str
    width: int
    height: int
    pix_fmt: str
    fps: Fraction
    duration: float | None
    nb_frames: int | None
    alpha_mode: str | None
    format_name: str
    size: int | None

    def as_dict(self):
        return {
            'path': str(self.path),
            'codec': self.codec,
            'width': self.width,
            'height': self.height,
            'pix_fmt': self.pix_fmt,
            'fps': str(self.fps),
            'fps_float': round(float(self.fps), 6),
            'duration_seconds': round(self.duration, 4) if self.duration is not None else None,
            'nb_frames': self.nb_frames,
            'alpha_mode': self.alpha_mode,
            'format': self.format_name,
            'bytes': self.size,
        }


def probe_video(path, ffprobe):
    command = [
        ffprobe,
        '-v', 'error',
        '-select_streams', 'v:0',
        '-show_entries',
        'stream=codec_name,width,height,pix_fmt,r_frame_rate,avg_frame_rate,'
        'duration,nb_frames:stream_tags=alpha_mode:format=format_name,duration,size',
        '-of', 'json',
        str(path),
    ]
    payload = json.loads(run_capture(command, f'ffprobe {path.name}').decode('utf-8'))
    streams = payload.get('streams') or []
    if not streams:
        raise CalibrationError(f'{path}: no video stream')
    stream = streams[0]
    fps = parse_rate(stream.get('avg_frame_rate')) or parse_rate(stream.get('r_frame_rate'))
    if fps is None:
        raise CalibrationError(f'{path}: cannot determine frame rate')
    width = int(stream.get('width') or 0)
    height = int(stream.get('height') or 0)
    if width <= 0 or height <= 0:
        raise CalibrationError(f'{path}: invalid video dimensions {width}x{height}')
    format_info = payload.get('format') or {}
    nb_frames = None
    raw_frames = stream.get('nb_frames')
    if isinstance(raw_frames, str) and raw_frames.isdigit():
        nb_frames = int(raw_frames)
    duration = parse_float(stream.get('duration'))
    if duration is None:
        duration = parse_float(format_info.get('duration'))
    size = None
    raw_size = format_info.get('size')
    if isinstance(raw_size, str) and raw_size.isdigit():
        size = int(raw_size)
    tags = stream.get('tags') or {}
    return VideoInfo(
        path=path,
        codec=stream.get('codec_name') or '',
        width=width,
        height=height,
        pix_fmt=stream.get('pix_fmt') or '',
        fps=fps,
        duration=duration,
        nb_frames=nb_frames,
        alpha_mode=tags.get('alpha_mode'),
        format_name=format_info.get('format_name') or '',
        size=size,
    )


# --------------------------------------------------------------------------- #
# Streaming RGBA decode
# --------------------------------------------------------------------------- #


def decode_command(path, ffmpeg):
    return [
        ffmpeg,
        '-hide_banner',
        '-loglevel', 'error',
        '-nostdin',
        '-noautorotate',
        '-c:v', 'libvpx-vp9',
        '-i', str(path),
        '-map', '0:v:0',
        '-an', '-sn', '-dn',
        '-fps_mode', 'passthrough',
        '-f', 'rawvideo',
        '-pix_fmt', 'rgba',
        'pipe:1',
    ]


class FrameDecoder:
    """Yield reusable RGBA views backed by one shared byte buffer."""

    def __init__(self, path, info, ffmpeg):
        self.path = path
        self.width = info.width
        self.height = info.height
        self.frame_bytes = self.width * self.height * 4
        self.buffer = bytearray(self.frame_bytes)
        self.view = memoryview(self.buffer)
        self.index = 0
        self.returncode = None
        self._closed = False
        self.process = subprocess.Popen(
            decode_command(path, ffmpeg),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            bufsize=0,
        )

    def frames(self):
        while True:
            filled = 0
            while filled < self.frame_bytes:
                chunk = self.process.stdout.readinto(self.view[filled:])
                if not chunk:
                    break
                filled += chunk
            if filled == 0:
                break
            if filled != self.frame_bytes:
                raise CalibrationError(
                    f'{self.path}: truncated frame {self.index} '
                    f'({filled} of {self.frame_bytes} bytes)'
                )
            self.index += 1
            yield np.frombuffer(self.buffer, dtype=np.uint8).reshape(
                self.height, self.width, 4
            )

    def _finish(self):
        if self._closed:
            return ''
        self._closed = True
        try:
            self.process.stdout.close()
        except OSError:
            pass
        stderr = self.process.stderr.read().decode('utf-8', errors='replace').strip()
        self.returncode = self.process.wait()
        return stderr

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, traceback):
        stderr = self._finish()
        if exc_type is None and self.returncode:
            raise CalibrationError(
                f'ffmpeg decode failed for {self.path}: {stderr[-2000:]}'
            )
        return False


# --------------------------------------------------------------------------- #
# Silhouette scan and stance selection
# --------------------------------------------------------------------------- #


@dataclass
class FrameStat:
    index: int
    center: float
    foot: float
    bbox: tuple[int, int, int, int]
    frame: np.ndarray  # RGBA copy, consumed only by stance/colour calibration


@dataclass
class SideStats:
    name: str
    stats: list[FrameStat]
    center: float
    foot: float
    top: float
    bottom: float
    representative: FrameStat

    def as_dict(self):
        return {
            'frames': len(self.stats),
            'indices': [stat.index for stat in self.stats],
            'median_center_x': round(self.center, 3),
            'median_foot_y': round(self.foot, 3),
            'median_top_y': round(self.top, 3),
            'median_bottom_y': round(self.bottom, 3),
            'union_bbox': [
                min(stat.bbox[0] for stat in self.stats),
                min(stat.bbox[1] for stat in self.stats),
                max(stat.bbox[2] for stat in self.stats),
                max(stat.bbox[3] for stat in self.stats),
            ],
            'representative_index': self.representative.index,
        }


@dataclass
class Scan:
    info: VideoInfo
    frames: int
    bbox: tuple[int, int, int, int]
    alpha_min: int
    sides: dict[str, SideStats | None]
    selected_names: list[str]
    selected: list[FrameStat]
    anchor: tuple[float, float]
    seconds: float

    def as_dict(self):
        return {
            'video': self.info.as_dict(),
            'decoded_frames': self.frames,
            'decoded_seconds': round(self.frames / float(self.info.fps), 4),
            'alpha_min': self.alpha_min,
            'content_bbox': list(self.bbox),
            'selected_sides': self.selected_names,
            'selected_frames': len(self.selected),
            'anchor': {
                'center_x': round(self.anchor[0], 3),
                'foot_y': round(self.anchor[1], 3),
            },
            'sides': {
                name: side.as_dict()
                for name, side in self.sides.items()
                if side is not None
            },
            'scan_seconds': round(self.seconds, 3),
        }


def measure_frame(frame, threshold):
    mask = frame[..., 3] >= threshold
    rows = np.count_nonzero(mask, axis=1)
    if not rows.any():
        return None
    ys, xs = np.nonzero(mask)
    center = float(xs.mean())
    solid = np.flatnonzero(rows >= max(2, frame.shape[1] // 256))
    foot = float(solid[-1]) if solid.size else float(ys.max())
    bbox = (int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max()))
    return center, foot, bbox


def make_side(name, stats):
    if not stats:
        return None
    centers = [stat.center for stat in stats]
    feet = [stat.foot for stat in stats]
    tops = [stat.bbox[1] for stat in stats]
    bottoms = [stat.bbox[3] + 1 for stat in stats]
    center = float(np.median(centers))
    foot = float(np.median(feet))
    representative = min(
        stats, key=lambda stat: abs(stat.center - center) + abs(stat.foot - foot)
    )
    return SideStats(
        name=name,
        stats=list(stats),
        center=center,
        foot=foot,
        top=float(np.median(tops)),
        bottom=float(np.median(bottoms)),
        representative=representative,
    )


def visible_sides(stance, sides):
    names = []
    if stance in ('first', 'both') and sides.get('first') is not None:
        names.append('first')
    if stance in ('last', 'both') and sides.get('last') is not None:
        names.append('last')
    return names


def scan_video(path, info, ffmpeg, threshold, window, stance):
    started = time.perf_counter()
    first = []
    last = deque(maxlen=window)
    bbox = None
    alpha_min = 255
    count = 0
    with FrameDecoder(path, info, ffmpeg) as decoder:
        for index, frame in enumerate(decoder.frames()):
            count += 1
            alpha_min = min(alpha_min, int(frame[..., 3].min()))
            measured = measure_frame(frame, threshold)
            if measured is None:
                continue
            center, foot, box = measured
            if bbox is None:
                bbox = box
            else:
                bbox = (
                    min(bbox[0], box[0]),
                    min(bbox[1], box[1]),
                    max(bbox[2], box[2]),
                    max(bbox[3], box[3]),
                )
            # FrameDecoder reuses one byte buffer for all frames.
            stat = FrameStat(index, center, foot, box, frame.copy())
            if index < window:
                first.append(stat)
            last.append(stat)

    if count == 0:
        raise CalibrationError(f'{path}: decoder returned no frames')
    if alpha_min == 255:
        raise CalibrationError(
            f'{path}: decoded frames are fully opaque; expected a transparent '
            'VP9 Alpha WebM'
        )
    if bbox is None:
        raise CalibrationError(f'{path}: every frame is fully transparent')

    sides = {
        'first': make_side('first', first),
        'last': make_side('last', last),
    }
    names = visible_sides(stance, sides)
    if not names:
        raise CalibrationError(
            f'{path}: no opaque silhouette in the requested {stance!r} stance'
        )

    seen = set()
    selected = []
    for name in names:
        for stat in sides[name].stats:
            if stat.index not in seen:
                seen.add(stat.index)
                selected.append(stat)
    selected.sort(key=lambda stat: stat.index)
    anchor = (
        float(np.median([stat.center for stat in selected])),
        float(np.median([stat.foot for stat in selected])),
    )
    return Scan(
        info=info,
        frames=count,
        bbox=bbox,
        alpha_min=alpha_min,
        sides=sides,
        selected_names=names,
        selected=selected,
        anchor=anchor,
        seconds=time.perf_counter() - started,
    )


# --------------------------------------------------------------------------- #
# Fixed affine placement
# --------------------------------------------------------------------------- #


@dataclass
class Affine:
    scale: float
    dx: float
    dy: float


def finalize_translation(scale, dx, dy, bbox, out_w, out_h, margin, guard):
    rounded = False
    clamped = False
    if abs(scale - 1.0) < 1e-9:
        rounded_dx = int(round(dx))
        rounded_dy = int(round(dy))
        rounded = rounded_dx != dx or rounded_dy != dy
        if guard:
            low_x = math.ceil(margin - bbox[0] * scale)
            high_x = math.floor(out_w - margin - (bbox[2] + 1) * scale)
            low_y = math.ceil(margin - bbox[1] * scale)
            high_y = math.floor(out_h - margin - (bbox[3] + 1) * scale)
            if low_x <= high_x:
                value = min(max(rounded_dx, low_x), high_x)
                clamped = clamped or value != rounded_dx
                rounded_dx = value
            if low_y <= high_y:
                value = min(max(rounded_dy, low_y), high_y)
                clamped = clamped or value != rounded_dy
                rounded_dy = value
        return float(rounded_dx), float(rounded_dy), rounded, clamped

    if guard:
        low_x = margin - scale * bbox[0]
        high_x = out_w - margin - scale * (bbox[2] + 1)
        low_y = margin - scale * bbox[1]
        high_y = out_h - margin - scale * (bbox[3] + 1)
        if low_x <= high_x:
            value = min(max(dx, low_x), high_x)
            clamped = clamped or abs(value - dx) > 1e-9
            dx = value
        if low_y <= high_y:
            value = min(max(dy, low_y), high_y)
            clamped = clamped or abs(value - dy) > 1e-9
            dy = value
    return dx, dy, rounded, clamped


def fit_affine(info, width, height, user_scale=1.0):
    """Scale the whole source canvas into the output and centre it."""
    fit = min(width / info.width, height / info.height)
    scale = fit * min(user_scale, 1.0)
    dx = (width - info.width * scale) / 2.0
    dy = (height - info.height * scale) / 2.0
    dx, dy, _, _ = finalize_translation(
        scale, dx, dy,
        (0, 0, info.width - 1, info.height - 1),
        width, height, 0, False,
    )
    return Affine(scale, dx, dy)


def translate_frame(frame, dx, dy, width, height):
    source_h, source_w = frame.shape[:2]
    output = np.zeros((height, width, 4), np.uint8)
    x0 = max(0, -dx)
    x1 = min(source_w, width - dx)
    y0 = max(0, -dy)
    y1 = min(source_h, height - dy)
    if x1 > x0 and y1 > y0:
        output[y0 + dy:y1 + dy, x0 + dx:x1 + dx] = frame[y0:y1, x0:x1]
    return output


def warp_frame(frame, affine, width, height):
    # Premultiplied resampling keeps transparent black from bleeding into edges.
    alpha = frame[..., 3].astype(np.float32) * (1.0 / 255.0)
    premultiplied = np.empty((frame.shape[0], frame.shape[1], 4), np.float32)
    premultiplied[..., :3] = frame[..., :3].astype(np.float32) * alpha[..., None]
    premultiplied[..., 3] = alpha
    matrix = np.array(
        [[affine.scale, 0.0, affine.dx], [0.0, affine.scale, affine.dy]],
        np.float32,
    )
    warped = cv2.warpAffine(
        premultiplied,
        matrix,
        (width, height),
        flags=cv2.INTER_LINEAR,
        borderMode=cv2.BORDER_CONSTANT,
        borderValue=0,
    )
    warped_alpha = warped[..., 3]
    rgb = warped[..., :3] / np.maximum(warped_alpha[..., None], 1e-6)
    output = np.empty((height, width, 4), np.uint8)
    output[..., :3] = np.clip(rgb, 0.0, 255.0).astype(np.uint8)
    output[..., 3] = np.clip(warped_alpha * 255.0 + 0.5, 0.0, 255.0).astype(np.uint8)
    output[output[..., 3] == 0, :3] = 0
    return output


def place_frame(frame, affine, width, height):
    if (
        abs(affine.scale - 1.0) < 1e-9
        and float(affine.dx).is_integer()
        and float(affine.dy).is_integer()
    ):
        return translate_frame(
            frame, int(affine.dx), int(affine.dy), width, height
        )
    return warp_frame(frame, affine, width, height)


@dataclass
class Geometry:
    enabled: bool
    affine: Affine
    requested_scale: float
    base_scale: float
    scale_reduced: bool
    translation_rounded: bool
    translation_clamped: bool
    reference_anchor: tuple[float, float]
    target_anchor: tuple[float, float]
    result_anchor: tuple[float, float]
    output_bbox: tuple[float, float, float, float]
    fits: bool

    def as_dict(self, margin):
        error = (
            self.result_anchor[0] - self.reference_anchor[0],
            self.result_anchor[1] - self.reference_anchor[1],
        )
        return {
            'enabled': self.enabled,
            'scale': round(self.affine.scale, 6),
            'translation': [round(self.affine.dx, 4), round(self.affine.dy, 4)],
            'requested_scale': round(self.requested_scale, 6),
            'base_scale': round(self.base_scale, 6),
            'scale_reduced': self.scale_reduced,
            'translation_rounded': self.translation_rounded,
            'translation_clamped': self.translation_clamped,
            'margin': margin,
            'reference_anchor': [round(value, 3) for value in self.reference_anchor],
            'target_anchor': [round(value, 3) for value in self.target_anchor],
            'result_anchor': [round(value, 3) for value in self.result_anchor],
            'anchor_error': [round(value, 3) for value in error],
            'content_bbox': [round(value, 3) for value in self.output_bbox],
            'fits_canvas': self.fits,
        }


def solve_geometry(scan, ref_scan, ref_affine, preview, out_w, out_h, args):
    info = scan.info
    bbox = scan.bbox
    bbox_w = bbox[2] + 1 - bbox[0]
    bbox_h = bbox[3] + 1 - bbox[1]
    base_scale = min(out_w / info.width, out_h / info.height)
    if not args.disable_geometry:
        def stance_height(clip):
            return float(np.median([s.bbox[3] + 1 - s.bbox[1] for s in clip.selected]))

        height = stance_height(scan)
        target_height = stance_height(ref_scan) * ref_affine.scale
        # Avoid resampling a matching pose for a single antialiased edge pixel.
        if abs(height * base_scale - target_height) > 1:
            base_scale = target_height / height
    requested_scale = base_scale * args.scale
    reference_anchor = (
        ref_affine.dx + ref_affine.scale * ref_scan.anchor[0],
        ref_affine.dy + ref_affine.scale * ref_scan.anchor[1],
    )

    if args.disable_geometry:
        scale = preview.scale
        scale_reduced = requested_scale > scale + 1e-9
        affine = preview
        rounded = False
        clamped = False
    else:
        available_w = out_w - 2 * args.margin
        available_h = out_h - 2 * args.margin
        if available_w <= 0 or available_h <= 0:
            raise CalibrationError(
                f'--margin {args.margin} leaves no drawable area in '
                f'{out_w}x{out_h}'
            )
        fit_scale = min(available_w / bbox_w, available_h / bbox_h)
        scale = min(requested_scale, fit_scale)
        scale_reduced = requested_scale > fit_scale + 1e-9
        desired_dx = reference_anchor[0] - scale * scan.anchor[0]
        desired_dy = reference_anchor[1] - scale * scan.anchor[1]
        dx, dy, rounded, clamped = finalize_translation(
            scale, desired_dx, desired_dy, bbox,
            out_w, out_h, args.margin, True,
        )
        affine = Affine(scale, dx, dy)

    output_bbox = (
        affine.scale * bbox[0] + affine.dx,
        affine.scale * bbox[1] + affine.dy,
        affine.scale * (bbox[2] + 1) + affine.dx,
        affine.scale * (bbox[3] + 1) + affine.dy,
    )
    epsilon = 1e-6
    fits = (
        output_bbox[0] >= -epsilon
        and output_bbox[1] >= -epsilon
        and output_bbox[2] <= out_w + epsilon
        and output_bbox[3] <= out_h + epsilon
    )
    if not args.disable_geometry and not fits:
        raise CalibrationError(
            'crop guard could not fit the scanned silhouette: '
            f'{output_bbox} into {out_w}x{out_h}'
        )
    result_anchor = (
        affine.scale * scan.anchor[0] + affine.dx,
        affine.scale * scan.anchor[1] + affine.dy,
    )
    return Geometry(
        enabled=not args.disable_geometry,
        affine=affine,
        requested_scale=requested_scale,
        base_scale=base_scale,
        scale_reduced=scale_reduced,
        translation_rounded=rounded,
        translation_clamped=clamped,
        reference_anchor=reference_anchor,
        target_anchor=scan.anchor,
        result_anchor=result_anchor,
        output_bbox=output_bbox,
        fits=fits,
    )


# --------------------------------------------------------------------------- #
# Fixed, band-limited colour calibration
# --------------------------------------------------------------------------- #


@dataclass
class BandStats:
    top: float
    bottom: float
    medians: list[np.ndarray | None]


@dataclass
class ColorPlan:
    enabled: bool
    gains: np.ndarray | None
    row_gain: np.ndarray | None
    reference: BandStats | None
    target: BandStats | None
    clamped: list[list[bool]] | None
    borrowed_from: list[int | None] | None
    message: str | None


def band_statistics(frames, alpha_threshold):
    if not frames:
        return None
    tops = []
    bottoms = []
    for frame in frames:
        rows = np.flatnonzero((frame[..., 3] >= alpha_threshold).any(axis=1))
        if rows.size:
            tops.append(int(rows[0]))
            bottoms.append(int(rows[-1]) + 1)
    if not tops:
        return None
    top = float(np.median(tops))
    bottom = float(np.median(bottoms))
    if bottom <= top:
        bottom = top + 1.0
    height = bottom - top
    row_index = np.arange(frames[0].shape[0], dtype=np.float32)[:, None]
    per_frame = [[] for _ in range(3)]
    for frame in frames:
        mask = frame[..., 3] >= alpha_threshold
        if not mask.any():
            continue
        rgb = frame[..., :3]
        for band in range(3):
            low = top + height * BAND_EDGES[band]
            high = top + height * BAND_EDGES[band + 1]
            selected = mask & (row_index >= low) & (row_index < high)
            values = rgb[selected]
            if values.shape[0] >= 64:
                per_frame[band].append(np.median(values, axis=0))
    medians = [
        np.median(np.stack(values), axis=0) if values else None
        for values in per_frame
    ]
    return BandStats(top=top, bottom=bottom, medians=medians)


def build_row_gain(gains, top, bottom, out_h):
    height = max(bottom - top, 1.0)
    centres = np.array(
        [
            top + height * (BAND_EDGES[band] + BAND_EDGES[band + 1]) * 0.5
            for band in range(3)
        ],
        np.float64,
    )
    rows = np.arange(out_h, dtype=np.float64)
    row_gain = np.empty((out_h, 3), np.float32)
    for channel in range(3):
        row_gain[:, channel] = np.interp(rows, centres, gains[:, channel])
    return row_gain


def calibrate_color(ref_scan, ref_affine, scan, target_affine, out_w, out_h, max_gain):
    reference_frames = [
        place_frame(stat.frame, ref_affine, out_w, out_h)
        for stat in ref_scan.selected
    ]
    target_frames = [
        place_frame(stat.frame, target_affine, out_w, out_h)
        for stat in scan.selected
    ]
    reference = band_statistics(reference_frames, ALPHA_SOLID)
    target = band_statistics(target_frames, ALPHA_SOLID)
    if reference is None or target is None:
        return ColorPlan(
            False, None, None, reference, target, None, None,
            'not enough opaque stance pixels for a colour match',
        )

    gains = np.ones((3, 3), np.float64)
    clamped = [[False, False, False] for _ in range(3)]
    borrowed = [None, None, None]
    common = [
        band for band in range(3)
        if reference.medians[band] is not None and target.medians[band] is not None
    ]
    if not common:
        return ColorPlan(
            False, None, None, reference, target, None, None,
            'no body band contains samples in both stances',
        )
    low = 1.0 - max_gain
    high = 1.0 + max_gain
    for band in common:
        for channel in range(3):
            target_value = max(float(target.medians[band][channel]), 1.0)
            raw = float(reference.medians[band][channel]) / target_value
            value = min(max(raw, low), high)
            gains[band, channel] = value
            clamped[band][channel] = abs(value - raw) > 1e-9
    for band in range(3):
        if band not in common:
            nearest = min(common, key=lambda candidate: abs(candidate - band))
            gains[band] = gains[nearest]
            borrowed[band] = nearest

    row_gain = build_row_gain(gains, target.top, target.bottom, out_h)
    if np.allclose(row_gain, 1.0, atol=1e-6):
        row_gain = None
    return ColorPlan(
        True, gains, row_gain, reference, target, clamped, borrowed, None
    )


def color_report(plan, max_gain):
    if plan is None:
        return None
    report = {
        'enabled': plan.enabled,
        'message': plan.message,
        'max_gain': max_gain,
        'bands': [],
    }
    if plan.gains is not None:
        for band, label in enumerate(BAND_LABELS):
            report['bands'].append(
                {
                    'name': label,
                    'normalised_range': [
                        BAND_EDGES[band], BAND_EDGES[band + 1]
                    ],
                    'reference_rgb': (
                        [round(float(value), 3) for value in plan.reference.medians[band]]
                        if plan.reference and plan.reference.medians[band] is not None
                        else None
                    ),
                    'target_rgb': (
                        [round(float(value), 3) for value in plan.target.medians[band]]
                        if plan.target and plan.target.medians[band] is not None
                        else None
                    ),
                    'gain_rgb': [round(float(value), 5) for value in plan.gains[band]],
                    'clamped_rgb': plan.clamped[band] if plan.clamped else None,
                    'borrowed_from': plan.borrowed_from[band] if plan.borrowed_from else None,
                }
            )
    if plan.reference is not None:
        report['reference_band_extent'] = [
            round(plan.reference.top, 3), round(plan.reference.bottom, 3)
        ]
    if plan.target is not None:
        report['target_band_extent'] = [
            round(plan.target.top, 3), round(plan.target.bottom, 3)
        ]
    report['application'] = (
        'one fixed row ramp through the target stance band centres'
        if plan.row_gain is not None else 'none'
    )
    return report


def apply_color(frame, row_gain, scratch):
    if row_gain is None:
        return
    np.multiply(frame[..., :3], row_gain[:, None, :], out=scratch)
    np.clip(scratch, 0.0, 255.0, out=scratch)
    np.rint(scratch, out=scratch)
    np.copyto(frame[..., :3], scratch, casting='unsafe')


def pose_overlaps(ref_scan, ref_affine, scan, target_affine,
                  out_w, out_h, names, threshold):
    overlaps = {}
    for name in names:
        reference = ref_scan.sides.get(name)
        target = scan.sides.get(name)
        if reference is None or target is None:
            continue
        ref_frame = place_frame(
            reference.representative.frame, ref_affine, out_w, out_h
        )
        target_frame = place_frame(
            target.representative.frame, target_affine, out_w, out_h
        )
        ref_mask = ref_frame[..., 3] >= threshold
        target_mask = target_frame[..., 3] >= threshold
        union = int(np.count_nonzero(ref_mask | target_mask))
        if union:
            overlaps[name] = int(np.count_nonzero(ref_mask & target_mask)) / union
    return overlaps


# --------------------------------------------------------------------------- #
# Contact sheet
# --------------------------------------------------------------------------- #


def checkerboard(width, height, cell=16):
    yy, xx = np.indices((height, width))
    odd = ((yy // cell) ^ (xx // cell)) & 1
    return np.where(
        odd[..., None],
        np.array([188, 188, 192], np.uint8),
        np.array([126, 126, 132], np.uint8),
    )


def thumbnail(frame, width, height):
    source_h, source_w = frame.shape[:2]
    alpha = frame[..., 3:4].astype(np.float32) * (1.0 / 255.0)
    premultiplied = np.empty((source_h, source_w, 4), np.float32)
    premultiplied[..., :3] = frame[..., :3].astype(np.float32) * alpha
    premultiplied[..., 3] = alpha[..., 0]
    resized = cv2.resize(
        premultiplied, (width, height), interpolation=cv2.INTER_AREA
    )
    background = checkerboard(width, height).astype(np.float32)
    composited = (
        resized[..., :3] + background * (1.0 - resized[..., 3:4])
    )
    return np.clip(composited + 0.5, 0.0, 255.0).astype(np.uint8)


def draw_anchor(canvas, anchor, out_w, out_h, panel_w, panel_h, x0, y0, color,
                style='cross'):
    if anchor is None:
        return
    scale_x = panel_w / out_w
    scale_y = panel_h / out_h
    x = int(round(anchor[0] * scale_x))
    y = int(round(anchor[1] * scale_y))
    if x < 0 or y < 0 or x >= panel_w or y >= panel_h:
        return
    if style == 'cross':
        cv2.line(canvas, (x0, y0 + y), (x0 + panel_w, y0 + y), color, 1)
        cv2.line(canvas, (x0 + x, y0), (x0 + x, y0 + panel_h), color, 1)
    cv2.drawMarker(
        canvas, (x0 + x, y0 + y), color,
        markerType=cv2.MARKER_CROSS, markerSize=9, thickness=1,
        line_type=cv2.LINE_AA,
    )


def build_contact_rows(scan, ref_scan, ref_affine, geometry, preview,
                       captured, out_w, out_h):
    rows = []
    for name in scan.selected_names:
        target = scan.sides.get(name)
        if target is None:
            continue
        reference = ref_scan.sides.get(name)
        after = captured.get(target.representative.index)
        if after is None:
            raise CalibrationError(
                f'no calibrated frame captured for {name} stance '
                f'#{target.representative.index}'
            )
        before = place_frame(
            target.representative.frame, preview, out_w, out_h
        )
        if reference is not None:
            reference_image = place_frame(
                reference.representative.frame, ref_affine, out_w, out_h
            )
            reference_anchor = (
                ref_affine.dx + ref_affine.scale * reference.center,
                ref_affine.dy + ref_affine.scale * reference.foot,
            )
            reference_index = reference.representative.index
        else:
            reference_image = None
            reference_anchor = None
            reference_index = None
        rows.append(
            {
                'side': name,
                'reference': reference_image,
                'before': before,
                'after': after,
                'reference_anchor': reference_anchor,
                'before_anchor': (
                    preview.dx + preview.scale * target.center,
                    preview.dy + preview.scale * target.foot,
                ),
                'after_anchor': (
                    geometry.affine.dx + geometry.affine.scale * target.center,
                    geometry.affine.dy + geometry.affine.scale * target.foot,
                ),
                'reference_index': reference_index,
                'input_index': target.representative.index,
            }
        )
    return rows


def render_contact_sheet(rows, out_w, out_h, summary, path):
    panel_w = 320
    panel_h = max(1, int(round(panel_w * out_h / out_w)))
    gap = 10
    header = 24
    row_height = header + panel_h
    summary_height = len(summary) * 18 + 10
    sheet_w = 3 * panel_w + 4 * gap
    sheet_h = gap + len(rows) * (row_height + gap) + summary_height
    canvas = np.full((sheet_h, sheet_w, 3), 28, np.uint8)

    columns = ('reference', 'input', 'calibrated')
    for row_index, row in enumerate(rows):
        row_y = gap + row_index * (row_height + gap)
        for column_index, column in enumerate(columns):
            x0 = gap + column_index * (panel_w + gap)
            y0 = row_y + header
            label = (
                f'{column} {row["side"]} '
                f'#{row["input_index"] if column != "reference" else row["reference_index"]}'
            )
            cv2.putText(
                canvas, label, (x0, row_y + 17),
                cv2.FONT_HERSHEY_SIMPLEX, 0.45, (230, 230, 235), 1,
                cv2.LINE_AA,
            )
            image = (
                row['reference'] if column == 'reference'
                else row['before'] if column == 'input'
                else row['after']
            )
            if image is None:
                canvas[y0:y0 + panel_h, x0:x0 + panel_w] = checkerboard(
                    panel_w, panel_h
                )
                cv2.putText(
                    canvas, 'n/a', (x0 + 8, y0 + 22),
                    cv2.FONT_HERSHEY_SIMPLEX, 0.5, (245, 245, 245), 1,
                    cv2.LINE_AA,
                )
            else:
                canvas[y0:y0 + panel_h, x0:x0 + panel_w] = thumbnail(
                    image, panel_w, panel_h
                )
            cv2.rectangle(
                canvas, (x0 - 1, y0 - 1), (x0 + panel_w, y0 + panel_h),
                (82, 82, 92), 1,
            )
            cyan = (70, 215, 240)
            yellow = (250, 210, 70)
            green = (90, 235, 125)
            if column == 'reference':
                draw_anchor(
                    canvas, row['reference_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, cyan,
                )
                draw_anchor(
                    canvas, row['reference_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, green, style='dot',
                )
            elif column == 'input':
                draw_anchor(
                    canvas, row['reference_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, cyan,
                )
                draw_anchor(
                    canvas, row['before_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, yellow, style='dot',
                )
            else:
                draw_anchor(
                    canvas, row['reference_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, cyan,
                )
                draw_anchor(
                    canvas, row['after_anchor'], out_w, out_h,
                    panel_w, panel_h, x0, y0, green, style='dot',
                )

    text_y = gap + len(rows) * (row_height + gap) + 6
    for line in summary:
        cv2.putText(
            canvas, line, (gap, text_y + 14),
            cv2.FONT_HERSHEY_SIMPLEX, 0.44, (220, 220, 226), 1,
            cv2.LINE_AA,
        )
        text_y += 18

    success, buffer = cv2.imencode(
        '.png', cv2.cvtColor(canvas, cv2.COLOR_RGB2BGR)
    )
    if not success:
        raise CalibrationError('failed to encode the contact sheet PNG')
    atomic_write(path, buffer.tobytes())


# --------------------------------------------------------------------------- #
# Encode and verify
# --------------------------------------------------------------------------- #


def encode_command(ffmpeg, output, width, height, fps, crf):
    return [
        ffmpeg,
        '-hide_banner',
        '-loglevel', 'error',
        '-y',
        '-f', 'rawvideo',
        '-pixel_format', 'rgba',
        '-video_size', f'{width}x{height}',
        '-framerate', f'{fps.numerator}/{fps.denominator}',
        '-i', 'pipe:0',
        '-an', '-sn', '-dn',
        '-c:v', 'libvpx-vp9',
        '-pix_fmt', 'yuva420p',
        '-auto-alt-ref', '0',
        '-b:v', '0',
        '-crf', str(crf),
        '-row-mt', '1',
        '-f', 'webm',
        str(output),
    ]


def count_output_frames(path, ffprobe):
    command = [
        ffprobe,
        '-v', 'error',
        '-select_streams', 'v:0',
        '-count_frames',
        '-show_entries', 'stream=nb_read_frames',
        '-of', 'json',
        str(path),
    ]
    payload = json.loads(run_capture(command, f'ffprobe --count_frames {path.name}'))
    streams = payload.get('streams') or []
    value = streams[0].get('nb_read_frames') if streams else None
    if not isinstance(value, str) or not value.isdigit():
        raise CalibrationError(f'{path}: ffprobe could not count encoded frames')
    return int(value)


def first_frame_alpha(path, ffmpeg, width, height):
    command = [
        ffmpeg,
        '-hide_banner',
        '-loglevel', 'error',
        '-nostdin',
        '-c:v', 'libvpx-vp9',
        '-i', str(path),
        '-frames:v', '1',
        '-f', 'rawvideo',
        '-pix_fmt', 'rgba',
        'pipe:1',
    ]
    payload = run_capture(command, f'ffmpeg alpha check {path.name}')
    frame_bytes = width * height * 4
    if len(payload) < frame_bytes:
        raise CalibrationError(
            f'{path}: alpha check returned {len(payload)} of {frame_bytes} bytes'
        )
    alpha = np.frombuffer(payload[:frame_bytes], np.uint8).reshape(
        height, width, 4
    )[..., 3]
    return int(alpha.min()), int(np.count_nonzero(alpha < 255))


def verify_output(path, expected_frames, width, height, fps, ffprobe, ffmpeg):
    info = probe_video(path, ffprobe)
    issues = []
    if info.codec != 'vp9':
        issues.append(f'codec is {info.codec!r}, expected vp9')
    if (info.width, info.height) != (width, height):
        issues.append(
            f'size is {info.width}x{info.height}, expected {width}x{height}'
        )
    if abs(float(info.fps) - float(fps)) > 1e-3:
        issues.append(f'frame rate is {info.fps}, expected {fps}')
    counted = count_output_frames(path, ffprobe)
    if counted != expected_frames:
        issues.append(f'{counted} frames encoded, expected {expected_frames}')
    expected_duration = expected_frames / float(fps)
    duration_delta = None
    if info.duration is not None:
        duration_delta = abs(info.duration - expected_duration)
        if duration_delta > 1.5 / float(fps):
            issues.append(
                f'duration is {info.duration:.3f}s, expected '
                f'{expected_duration:.3f}s'
            )
    alpha_min, transparent_pixels = first_frame_alpha(
        path, ffmpeg, width, height
    )
    if alpha_min == 255 or transparent_pixels == 0:
        issues.append('first encoded frame has no transparent pixels')
    if issues:
        raise CalibrationError(
            f'encoded output failed verification: {"; ".join(issues)}'
        )
    return {
        'codec': info.codec,
        'width': info.width,
        'height': info.height,
        'fps': str(info.fps),
        'frames': counted,
        'frames_match': counted == expected_frames,
        'duration_seconds': round(info.duration, 4) if info.duration is not None else None,
        'duration_delta_seconds': (
            round(duration_delta, 6) if duration_delta is not None else None
        ),
        'first_frame_alpha_min': alpha_min,
        'first_frame_transparent_pixels': transparent_pixels,
        'alpha_mode_tag': info.alpha_mode,
    }


def encode_and_verify(motion_path, motion_info, scan, geometry, color_plan,
                      out_w, out_h, capture_indices, ffmpeg, ffprobe, args):
    output = args.output
    output.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(
        dir=output.parent, prefix=f'.{output.stem}.', suffix='.webm'
    )
    os.close(descriptor)
    temporary = Path(temporary)
    started = time.perf_counter()
    captured = {}
    scratch = (
        np.empty((out_h, out_w, 3), np.float32)
        if color_plan.row_gain is not None else None
    )
    process = None
    try:
        command = encode_command(
            ffmpeg, temporary, out_w, out_h, motion_info.fps, args.crf
        )
        process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stderr=subprocess.PIPE
        )
        rendered = 0
        try:
            with FrameDecoder(motion_path, motion_info, ffmpeg) as decoder:
                for index, frame in enumerate(decoder.frames()):
                    output_frame = place_frame(
                        frame, geometry.affine, out_w, out_h
                    )
                    apply_color(output_frame, color_plan.row_gain, scratch)
                    if index in capture_indices:
                        captured[index] = output_frame.copy()
                    process.stdin.write(output_frame.tobytes())
                    rendered += 1
            if rendered != scan.frames:
                raise CalibrationError(
                    f'second decode returned {rendered} frames, expected '
                    f'{scan.frames}'
                )
            process.stdin.close()
            stderr = process.stderr.read().decode('utf-8', errors='replace')
            returncode = process.wait()
            if returncode:
                raise CalibrationError(
                    f'ffmpeg encode failed: {stderr.strip()[-2000:]}'
                )
        except BrokenPipeError as error:
            raise CalibrationError(
                'ffmpeg encoder exited before all frames were sent'
            ) from error
        verification = verify_output(
            temporary, rendered, out_w, out_h, motion_info.fps, ffprobe, ffmpeg
        )
        os.replace(temporary, output)
        return rendered, captured, verification, time.perf_counter() - started
    except BaseException:
        if process is not None and process.poll() is None:
            process.kill()
            process.wait()
        try:
            temporary.unlink()
        except OSError:
            pass
        raise
    finally:
        if process is not None and process.stdin and not process.stdin.closed:
            try:
                process.stdin.close()
            except OSError:
                pass


# --------------------------------------------------------------------------- #
# Report and CLI
# --------------------------------------------------------------------------- #


def atomic_write(path, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(
        dir=path.parent, prefix=f'.{path.name}.', suffix='.tmp'
    )
    try:
        with os.fdopen(descriptor, 'wb') as stream:
            stream.write(payload)
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except OSError:
            pass
        raise


def path_key(path):
    return os.path.normcase(os.path.realpath(str(path)))


def ensure_distinct_paths(motion, reference, output, report, contact):
    protected = {
        path_key(motion): 'input',
        path_key(reference): 'reference',
    }
    seen = {}
    for label, path in (
        ('output', output),
        ('report', report),
        ('contact sheet', contact),
    ):
        key = path_key(path)
        if key in protected:
            raise CalibrationError(
                f'{label} path collides with {protected[key]}: {path}'
            )
        if key in seen:
            raise CalibrationError(
                f'{label} path collides with {seen[key]}: {path}'
            )
        seen[key] = label


def build_parser():
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        'motion', type=Path,
        help='input transparent VP9 Alpha WebM to calibrate',
    )
    parser.add_argument(
        '-o', '--output', type=Path, required=True,
        help='destination .webm (the input and reference are never overwritten)',
    )
    parser.add_argument(
        '--reference', type=Path, default=DEFAULT_REFERENCE,
        help=f'stance reference clip (default: {DEFAULT_REFERENCE})',
    )
    parser.add_argument(
        '--ffmpeg', default='ffmpeg',
        help='ffmpeg executable or PATH name (default: ffmpeg)',
    )
    parser.add_argument(
        '--ffprobe', default=None,
        help='ffprobe executable; defaults to a sibling of --ffmpeg or PATH',
    )
    parser.add_argument(
        '--stance', choices=('both', 'first', 'last'), default='both',
        help='stance window(s) sampled from the first/last frames (default: both)',
    )
    parser.add_argument(
        '--stance-frames', type=int, default=8,
        help='frames sampled at each stance end, 1-120 (default: 8)',
    )
    parser.add_argument(
        '--disable-geometry', action='store_true',
        help='keep the source placement (use for seated/sleep poses)',
    )
    parser.add_argument(
        '--disable-color', action='store_true',
        help='do not apply the matched, clamped colour gains',
    )
    parser.add_argument(
        '--scale', type=float, default=1.0,
        help='additional fixed scale, 0.25-4; anchored to the stance when '
             'geometry is on (default: 1)',
    )
    parser.add_argument(
        '--width', type=int,
        help='output canvas width (default: reference width)',
    )
    parser.add_argument(
        '--height', type=int,
        help='output canvas height (default: reference height)',
    )
    parser.add_argument(
        '--margin', type=int, default=2,
        help='crop-guard border in output pixels (default: 2)',
    )
    parser.add_argument(
        '--alpha-threshold', type=int, default=16,
        help='alpha value treated as silhouette for scanning, 1-250 (default: 16)',
    )
    parser.add_argument(
        '--crf', type=int, default=24,
        help='libvpx-vp9 CRF, 0-63 (default: 24)',
    )
    parser.add_argument(
        '--max-gain', type=float, default=0.15,
        help='maximum absolute RGB gain, 0-0.5 (default: 0.15)',
    )
    parser.add_argument(
        '--report', type=Path,
        help='JSON report path (default: <output>.report.json)',
    )
    parser.add_argument(
        '--contact-sheet', type=Path,
        help='PNG contact-sheet path (default: <output>.contact.png)',
    )
    return parser


def run(args):
    started = time.perf_counter()
    motion = args.motion
    reference = args.reference
    if not motion.is_file():
        raise CalibrationError(f'input not found: {motion}')
    if not reference.is_file():
        raise CalibrationError(f'reference not found: {reference}')
    if args.output.suffix.lower() != '.webm':
        raise CalibrationError(f'output must end in .webm: {args.output}')
    if args.stance_frames < 1 or args.stance_frames > 120:
        raise CalibrationError('--stance-frames must be between 1 and 120')
    if args.margin < 0 or args.margin > 128:
        raise CalibrationError('--margin must be between 0 and 128')
    if args.alpha_threshold < 1 or args.alpha_threshold > 250:
        raise CalibrationError('--alpha-threshold must be between 1 and 250')
    if args.crf < 0 or args.crf > 63:
        raise CalibrationError('--crf must be between 0 and 63')
    if not math.isfinite(args.scale) or not 0.25 <= args.scale <= 4.0:
        raise CalibrationError('--scale must be between 0.25 and 4')
    if not math.isfinite(args.max_gain) or not 0.0 <= args.max_gain <= 0.5:
        raise CalibrationError('--max-gain must be between 0 and 0.5')
    if (args.width is None) != (args.height is None):
        raise CalibrationError('--width and --height must be supplied together')
    if args.width is not None and (
        args.width < 64 or args.height < 64
        or args.width > 8192 or args.height > 8192
    ):
        raise CalibrationError('output dimensions must be between 64 and 8192')

    report = args.report or args.output.with_suffix('.report.json')
    contact = args.contact_sheet or args.output.with_suffix('.contact.png')
    ensure_distinct_paths(motion, reference, args.output, report, contact)

    ffmpeg = resolve_executable(args.ffmpeg, 'ffmpeg')
    ffprobe_value = args.ffprobe or derive_ffprobe(args.ffmpeg)
    ffprobe = resolve_executable(ffprobe_value, 'ffprobe')
    ffmpeg_version = tool_version(ffmpeg)
    ffprobe_version = tool_version(ffprobe)
    check_vp9_capabilities(ffmpeg)

    motion_info = probe_video(motion, ffprobe)
    reference_info = probe_video(reference, ffprobe)
    for info in (motion_info, reference_info):
        if info.codec != 'vp9':
            raise CalibrationError(
                f'{info.path}: codec is {info.codec!r}; expected transparent VP9'
            )
    out_w = args.width or reference_info.width
    out_h = args.height or reference_info.height
    if 2 * args.margin >= min(out_w, out_h):
        raise CalibrationError(
            f'--margin {args.margin} is too large for {out_w}x{out_h}'
        )

    print(f'scanning {motion} ...', flush=True)
    motion_scan = scan_video(
        motion, motion_info, ffmpeg,
        args.alpha_threshold, args.stance_frames, args.stance,
    )
    print(
        f'  {motion_scan.frames} frames, anchor '
        f'({motion_scan.anchor[0]:.2f}, {motion_scan.anchor[1]:.2f}), '
        f'bbox {motion_scan.bbox}',
        flush=True,
    )
    print(f'scanning {reference} ...', flush=True)
    reference_scan = scan_video(
        reference, reference_info, ffmpeg,
        args.alpha_threshold, args.stance_frames, args.stance,
    )
    print(
        f'  {reference_scan.frames} frames, anchor '
        f'({reference_scan.anchor[0]:.2f}, {reference_scan.anchor[1]:.2f})',
        flush=True,
    )

    reference_affine = fit_affine(reference_info, out_w, out_h)
    preview_affine = fit_affine(motion_info, out_w, out_h, args.scale)
    geometry = solve_geometry(
        motion_scan, reference_scan, reference_affine, preview_affine,
        out_w, out_h, args,
    )
    if args.disable_color:
        color_plan = ColorPlan(
            False, None, None, None, None, None, None,
            'disabled by --disable-color',
        )
    else:
        color_plan = calibrate_color(
            reference_scan, reference_affine,
            motion_scan, geometry.affine,
            out_w, out_h, args.max_gain,
        )
    overlaps = pose_overlaps(
        reference_scan, reference_affine,
        motion_scan, geometry.affine,
        out_w, out_h, motion_scan.selected_names, ALPHA_FOREGROUND,
    )

    capture_indices = {
        motion_scan.sides[name].representative.index
        for name in motion_scan.selected_names
        if motion_scan.sides.get(name) is not None
    }
    print(
        f'encoding {motion_scan.frames} frames at {motion_info.fps} fps ...',
        flush=True,
    )
    rendered, captured, verification, encode_seconds = encode_and_verify(
        motion, motion_info, motion_scan, geometry, color_plan,
        out_w, out_h, capture_indices, ffmpeg, ffprobe, args,
    )

    warnings = []
    if (
        args.stance == 'both'
        and motion_scan.sides.get('first') is not None
        and motion_scan.sides.get('last') is not None
    ):
        first = motion_scan.sides['first']
        last = motion_scan.sides['last']
        delta = (
            abs(first.center - last.center),
            abs(first.foot - last.foot),
        )
        if delta[0] > 4 or delta[1] > 4:
            warnings.append(
                'first and last stances differ by '
                f'({delta[0]:.1f}, {delta[1]:.1f}) px; '
                'the combined anchor is a compromise, consider --stance first/last'
            )
    decoded_seconds = motion_scan.frames / float(motion_info.fps)
    if (
        motion_info.nb_frames is not None
        and motion_info.nb_frames != motion_scan.frames
    ):
        warnings.append(
            f'container reports {motion_info.nb_frames} frames but the decoder '
            f'returned {motion_scan.frames}; the output is CFR at {motion_info.fps}'
        )
    if (
        motion_info.duration is not None
        and abs(motion_info.duration - decoded_seconds)
        > 1.5 / float(motion_info.fps)
    ):
        warnings.append(
            f'source duration {motion_info.duration:.3f}s differs from '
            f'{decoded_seconds:.3f}s; the output is CFR at {motion_info.fps}'
        )
    if geometry.scale_reduced:
        warnings.append(
            f'scale reduced from {geometry.requested_scale:.4f} to '
            f'{geometry.affine.scale:.4f} to keep every frame on canvas'
        )
    if geometry.translation_clamped:
        warnings.append(
            'translation clamped by the crop guard; the stance anchor moved by '
            f'({geometry.result_anchor[0] - geometry.reference_anchor[0]:+.2f}, '
            f'{geometry.result_anchor[1] - geometry.reference_anchor[1]:+.2f}) px'
        )
    if not geometry.fits:
        warnings.append('scanned content reaches the output canvas edge')
    if geometry.enabled:
        for name, value in overlaps.items():
            if value < 0.75:
                warnings.append(
                    f'{name} stance overlaps the reference by only {value:.2f}; '
                    'check --stance or --disable-geometry'
                )
    if not color_plan.enabled and not args.disable_color:
        warnings.append(f'colour calibration skipped: {color_plan.message}')
    elif color_plan.enabled and color_plan.clamped is not None:
        if any(any(row) for row in color_plan.clamped):
            warnings.append(
                f'one or more colour gains hit the +/-{args.max_gain:.2f} clamp'
            )

    sheet_rows = build_contact_rows(
        motion_scan, reference_scan, reference_affine, geometry,
        preview_affine, captured, out_w, out_h,
    )
    summary = []
    summary.append(
        f'geometry {"off" if not geometry.enabled else "on"}: '
        f'scale {geometry.affine.scale:.4f}, '
        f'translation ({geometry.affine.dx:+.2f}, {geometry.affine.dy:+.2f}), '
        f'margin {args.margin}px, rounded {geometry.translation_rounded}, '
        f'clamped {geometry.translation_clamped}'
    )
    if color_plan.enabled and color_plan.gains is not None:
        parts = []
        for band, label in enumerate(BAND_LABELS):
            gain = color_plan.gains[band]
            parts.append(
                f'{label[0].upper()} R{gain[0]:.3f} G{gain[1]:.3f} B{gain[2]:.3f}'
            )
        summary.append('colour gains: ' + ' | '.join(parts))
    else:
        summary.append(
            'colour: ' + ('disabled' if args.disable_color else 'skipped')
        )
    overlap_text = ', '.join(
        f'{name} {value:.3f}' for name, value in overlaps.items()
    ) or 'n/a'
    summary.append(
        f'{motion_scan.frames} frames @ {motion_info.fps} fps; '
        f'stance {args.stance}; pose overlap {overlap_text}'
    )
    summary.append(
        'markers: cyan=reference anchor, yellow=input, green=calibrated'
    )
    for warning in warnings[:2]:
        summary.append('warn: ' + warning)
    render_contact_sheet(sheet_rows, out_w, out_h, summary, contact)

    elapsed = time.perf_counter() - started
    report_payload = {
        'tool': 'calibrate_motion.py',
        'generated_at': datetime.now(timezone.utc).isoformat(timespec='seconds'),
        'inputs': {
            'motion': str(motion),
            'reference': str(reference),
            'output': str(args.output),
        },
        'tools': {
            'ffmpeg': ffmpeg,
            'ffmpeg_version': ffmpeg_version,
            'ffprobe': ffprobe,
            'ffprobe_version': ffprobe_version,
        },
        'options': {
            'stance': args.stance,
            'stance_frames': args.stance_frames,
            'disable_geometry': args.disable_geometry,
            'disable_color': args.disable_color,
            'scale': args.scale,
            'width': out_w,
            'height': out_h,
            'margin': args.margin,
            'alpha_threshold': args.alpha_threshold,
            'color_sample_alpha': ALPHA_SOLID,
            'crf': args.crf,
            'max_gain': args.max_gain,
        },
        'motion': motion_scan.as_dict(),
        'reference': reference_scan.as_dict(),
        'geometry': geometry.as_dict(args.margin),
        'color': color_report(color_plan, args.max_gain),
        'pose_overlap': {
            name: round(value, 4) for name, value in overlaps.items()
        },
        'temporal_stability': {
            'fixed_transform': True,
            'fixed_color_gains': color_plan.row_gain is not None,
            'per_frame_statistics': False,
        },
        'output': {
            'path': str(args.output),
            'width': out_w,
            'height': out_h,
            'frames': rendered,
            'fps': str(motion_info.fps),
            'duration_seconds': round(rendered / float(motion_info.fps), 4),
            'bytes': args.output.stat().st_size,
            'verification': verification,
        },
        'report': str(report),
        'contact_sheet': str(contact),
        'warnings': warnings,
        'elapsed_seconds': round(elapsed, 3),
        'encode_seconds': round(encode_seconds, 3),
    }
    atomic_write(
        report,
        json.dumps(report_payload, ensure_ascii=False, indent=2).encode('utf-8'),
    )

    print(
        f'wrote {args.output} ({args.output.stat().st_size / 1_000_000:.2f} MB)',
        flush=True,
    )
    print(f'report {report}', flush=True)
    print(f'contact sheet {contact}', flush=True)
    if warnings:
        for warning in warnings:
            print(f'warning: {warning}', flush=True)
    return 0


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return run(args)
    except CalibrationError as error:
        print(f'error: {error}', file=sys.stderr)
        return 2
    except OSError as error:
        print(f'error: {error}', file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print('interrupted', file=sys.stderr)
        return 130


if __name__ == '__main__':
    raise SystemExit(main())
