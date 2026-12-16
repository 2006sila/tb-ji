//! Frame-accurate action seam comparison for the settings preview.
//!
//! The window keeps the tail of the selected clip and the head of its
//! successor. Frames arrive through the ordinary action-preview channel, so a
//! long clip is decoded incrementally and never stalls desktop playback. The
//! comparison always draws the same foot point and ground line for both sides,
//! plus the opposite seam frame as an outline.

use std::{io, sync::mpsc::Sender};

use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{
        AlphaBlend, DrawTextW, FillRect, GetStockObject, SelectObject, SetBkMode, SetDCBrushColor,
        SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, DC_BRUSH, DEFAULT_GUI_FONT,
        DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, TRANSPARENT,
    },
    UI::Controls::DRAWITEMSTRUCT,
};

use crate::{
    motion::{ActionOptions, Source},
    panel::preview::{compose_frame, paint_scene},
    scene::{self, Scene},
    video::{Frame, Request},
    window::Bitmap,
};

/// Number of frames kept on each side of the seam.
pub(crate) const SEAM_WINDOW: usize = 12;

const GUIDE_A: u32 = 0xdd8042;
const GUIDE_B: u32 = 0x4280dd;
const SEPARATOR: u32 = 0x8a8398;
const TRACE_A: [u8; 4] = [0x33, 0x64, 0xad, 0xc8];
const TRACE_B: [u8; 4] = [0xad, 0x64, 0x33, 0xc8];

#[derive(Clone)]
pub(crate) struct PreviewClip {
    pub source: Source,
    pub options: ActionOptions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Tail,
    Head,
    Ready,
    Failed,
}

// Reserve the union of both canvases in each pane, including the opposite outline.
fn fit_pair(
    a: &PreviewClip,
    b: &PreviewClip,
    mirrored: bool,
    width: i32,
    height: i32,
) -> (u32, POINT) {
    let bounds = |clip: &PreviewClip| {
        let size = u32::from(clip.options.scale) * 10;
        let anchor = clip.options.anchor(&clip.source, size);
        scene::body_rect(
            POINT::default(),
            size as i32,
            anchor,
            mirrored && !clip.options.no_mirror,
            None,
        )
    };
    let (a, b) = (bounds(a), bounds(b));
    let left = a.left.min(b.left);
    let right = a.right.max(b.right);
    let top = a.top.min(b.top);
    let bottom = a.bottom.max(b.bottom);
    let base = ((width - 6) * 1000 / (right - left))
        .min((height - 6) * 1000 / (bottom - top))
        .min(width * 4 / 5)
        .max(1);
    let foot = POINT {
        x: (width - (right + left) * base / 1000) / 2,
        y: height - 3 - bottom * base / 1000,
    };
    (base as u32, foot)
}

#[test]
fn scaled_and_mirrored_seams_fit_both_panes_with_offset_feet() {
    let clip = |scale, foot, no_mirror| PreviewClip {
        source: Source {
            path: "clip.webm".into(),
            canvas: [640, 640],
            foot: [320, 616],
        },
        options: ActionOptions {
            scale,
            foot: Some(foot),
            no_mirror,
            ..Default::default()
        },
    };
    let a = clip(150, [0, 1024], false);
    let b = clip(125, [1024, 100], true);
    for mirrored in [false, true] {
        let (base, foot) = fit_pair(&a, &b, mirrored, 162, 210);
        for item in [&a, &b] {
            let size = (base * u32::from(item.options.scale) + 50) / 100;
            let anchor = item.options.anchor(&item.source, size);
            let rect = scene::body_rect(
                foot,
                size as i32,
                anchor,
                mirrored && !item.options.no_mirror,
                None,
            );
            assert!(rect.left >= 0 && rect.right <= 162 && rect.top >= 0 && rect.bottom <= 210);
        }
    }
}
struct SeamLayout {
    width: i32,
    height: i32,
    dpi: u32,
    mirrored: bool,
    area: RECT,
    pane_a: RECT,
    pane_b: RECT,
    ground: i32,
    foot_a: POINT,
    foot_b: POINT,
    cross_a: RECT,
    cross_b: RECT,
}

pub(crate) struct Seam {
    id: u64,
    a: PreviewClip,
    b: PreviewClip,
    tail: Vec<Frame>,
    head: Vec<Frame>,
    phase: Phase,
    selection: usize,
    error: Option<String>,
    layout: Option<SeamLayout>,
    scene_a: Scene,
    scene_b: Scene,
    bounds_a: RECT,
    bounds_b: RECT,
    trace_a: Option<Bitmap>,
    trace_b: Option<Bitmap>,
    traces: bool,
    advice: &'static str,
    dirty: bool,
}

impl Seam {
    pub(crate) fn start(
        id: u64,
        a: PreviewClip,
        b: PreviewClip,
        requests: &Sender<Request>,
    ) -> crate::Result<Self> {
        requests.send(Request::ActionPreviewTail(id, a.source.clone()))?;
        Ok(Self {
            id,
            a,
            b,
            tail: Vec::with_capacity(SEAM_WINDOW),
            head: Vec::with_capacity(SEAM_WINDOW),
            phase: Phase::Tail,
            selection: 0,
            error: None,
            layout: None,
            scene_a: Scene::default(),
            scene_b: Scene::default(),
            bounds_a: RECT::default(),
            bounds_b: RECT::default(),
            trace_a: None,
            trace_b: None,
            traces: false,
            advice: "",
            dirty: true,
        })
    }

    pub(crate) fn matches(&self, id: u64) -> bool {
        self.id == id
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn set_error(&mut self, error: String) {
        if self.error.is_none() {
            self.error = Some(error);
        }
        self.phase = Phase::Failed;
        self.dirty = true;
    }

    pub(crate) fn invalidate(&mut self) {
        self.layout = None;
        self.dirty = true;
    }

    pub(crate) fn on_response(
        &mut self,
        result: Result<Option<Frame>, String>,
        requests: &Sender<Request>,
    ) {
        match self.phase {
            Phase::Tail | Phase::Head => {}
            Phase::Ready | Phase::Failed => return,
        }
        match result {
            Ok(Some(frame)) => {
                match self.phase {
                    Phase::Tail => {
                        self.tail.push(frame);
                        if self.tail.len() > SEAM_WINDOW {
                            self.tail.remove(0);
                        }
                        self.send_next(requests);
                    }
                    Phase::Head => {
                        self.head.push(frame);
                        if self.head.len() >= SEAM_WINDOW {
                            self.finish(requests);
                        } else {
                            self.send_next(requests);
                        }
                    }
                    Phase::Ready | Phase::Failed => {}
                }
                self.dirty = true;
            }
            Ok(None) => match self.phase {
                Phase::Tail if self.tail.is_empty() => {
                    self.fail(requests, "起始动作没有可解码画面");
                }
                Phase::Tail => {
                    self.phase = Phase::Head;
                    self.dirty = true;
                    self.send(
                        requests,
                        Request::ActionPreview(self.id, self.b.source.clone()),
                    );
                }
                Phase::Head if self.head.is_empty() => {
                    self.fail(requests, "后续动作没有可解码画面");
                }
                Phase::Head => self.finish(requests),
                Phase::Ready | Phase::Failed => {}
            },
            Err(error) => self.fail(requests, &error),
        }
    }

    fn send(&mut self, requests: &Sender<Request>, request: Request) {
        if let Err(error) = requests.send(request) {
            self.fail(requests, &error.to_string());
        }
    }

    fn send_next(&mut self, requests: &Sender<Request>) {
        self.send(requests, Request::ActionPreviewNext(self.id, Vec::new()));
    }

    fn finish(&mut self, requests: &Sender<Request>) {
        if self.phase == Phase::Ready {
            return;
        }
        self.phase = Phase::Ready;
        self.selection = self.tail.len().saturating_sub(1);
        self.dirty = true;
        // The head window is bounded; release the decoder if it still runs.
        self.send(requests, Request::ActionPreviewStop);
    }

    fn fail(&mut self, requests: &Sender<Request>, message: &str) {
        self.phase = Phase::Failed;
        self.error = Some(format!("接缝对比失败：{message}"));
        self.dirty = true;
        let _ = requests.send(Request::ActionPreviewStop);
    }

    pub(crate) fn ready(&self) -> bool {
        self.phase == Phase::Ready
    }

    pub(crate) fn step(&mut self, delta: i32) -> bool {
        if self.phase != Phase::Ready {
            return false;
        }
        let total = self.tail.len() + self.head.len();
        if total == 0 {
            return false;
        }
        let target = (self.selection as i64 + i64::from(delta)).clamp(0, total as i64 - 1) as usize;
        if target != self.selection {
            self.selection = target;
            self.dirty = true;
        }
        true
    }

    pub(crate) fn status(&self) -> Option<String> {
        match self.phase {
            Phase::Tail => Some("接缝：正在解析起始动作的末帧…".into()),
            Phase::Head => Some("接缝：正在解析后续动作的首帧…".into()),
            Phase::Failed => self.error.clone(),
            Phase::Ready => {
                let tail = self.tail.len();
                let total = tail + self.head.len();
                if total == 0 {
                    return None;
                }
                let index = self.selection.min(total - 1);
                let (side, position, count) = if index < tail {
                    ("前", index + 1, tail)
                } else {
                    ("后", index - tail + 1, self.head.len())
                };
                Some(format!("{side} {position}/{count} · {}", self.advice))
            }
        }
    }

    pub(crate) fn needs_compose(&self, area: RECT, dpi: u32, mirrored: bool) -> bool {
        if self.phase != Phase::Ready {
            return false;
        }
        if self.dirty {
            return true;
        }
        self.layout.as_ref().is_none_or(|layout| {
            layout.width != area.right - area.left
                || layout.height != area.bottom - area.top
                || layout.dpi != dpi
                || layout.mirrored != mirrored
        })
    }

    pub(crate) fn compose(&mut self, area: RECT, dpi: u32, mirrored: bool) -> io::Result<()> {
        if self.phase != Phase::Ready || self.tail.is_empty() || self.head.is_empty() {
            return Ok(());
        }
        if !self.traces {
            self.trace_a = Some(trace(self.tail.last().unwrap(), TRACE_A)?);
            self.trace_b = Some(trace(self.head.first().unwrap(), TRACE_B)?);
            self.traces = true;
        }
        let tail = self.tail.len();
        let selection = self.selection.min(tail + self.head.len() - 1);
        let a_index = if selection < tail {
            selection
        } else {
            tail - 1
        };
        let b_index = if selection >= tail {
            selection - tail
        } else {
            0
        };

        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let gap = scene::physical(10, dpi).max(2);
        let pane_width = ((width - gap) / 2).max(1);
        let caption = 22;
        let (base, foot) = fit_pair(&self.a, &self.b, mirrored, pane_width, height - caption);
        let ground = area.top + caption + foot.y;
        let pane_a = RECT {
            left: area.left,
            top: area.top,
            right: area.left + pane_width,
            bottom: area.bottom,
        };
        let pane_b = RECT {
            left: pane_a.right + gap,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        };

        let mirror_a = mirrored && !self.a.options.no_mirror;
        let mirror_b = mirrored && !self.b.options.no_mirror;
        let size_a = (base * u32::from(self.a.options.scale) + 50) / 100;
        let size_b = (base * u32::from(self.b.options.scale) + 50) / 100;
        // A desktop handoff keeps one fixed foot point, including custom anchors.
        let foot_a = POINT {
            x: pane_a.left + foot.x,
            y: ground,
        };
        let foot_b = POINT {
            x: pane_b.left + foot.x,
            y: ground,
        };
        if self
            .layout
            .as_ref()
            .is_none_or(|layout| layout.mirrored != mirrored)
        {
            self.advice = if crate::seam::aligned(
                (&self.a.source, &self.a.options),
                (&self.b.source, &self.b.options),
                mirrored,
                1024,
            ) {
                crate::seam::compare(self.tail.last().unwrap(), &self.head[0]).label()
            } else {
                "检查位置与比例"
            };
        }
        let anchor_a = self.a.options.anchor(&self.a.source, size_a);
        let anchor_b = self.b.options.anchor(&self.b.source, size_b);
        let body_a = scene::body_rect(foot_a, size_a as i32, anchor_a, mirror_a, None);
        let body_b = scene::body_rect(foot_b, size_b as i32, anchor_b, mirror_b, None);
        let cross_a = scene::body_rect(foot_b, size_a as i32, anchor_a, mirror_a, None);
        let cross_b = scene::body_rect(foot_a, size_b as i32, anchor_b, mirror_b, None);

        self.bounds_a = compose_frame(&mut self.scene_a, &self.tail[a_index], body_a, mirror_a)?;
        self.bounds_b = compose_frame(&mut self.scene_b, &self.head[b_index], body_b, mirror_b)?;
        self.layout = Some(SeamLayout {
            width,
            height,
            dpi,
            mirrored,
            area,
            pane_a,
            pane_b,
            ground,
            foot_a,
            foot_b,
            cross_a,
            cross_b,
        });
        self.dirty = false;
        Ok(())
    }

    pub(crate) fn paint(&self, draw: &DRAWITEMSTRUCT, text_color: u32) {
        let Some(layout) = &self.layout else {
            if let Some(status) = self.status() {
                paint_caption(draw.hDC, draw.rcItem, &status, text_color);
            }
            return;
        };
        paint_scene(draw, &self.scene_a, self.bounds_a, 255);
        paint_scene(draw, &self.scene_b, self.bounds_b, 255);

        let split = RECT {
            left: layout.pane_b.left - (layout.pane_b.left - layout.pane_a.right) / 2,
            top: layout.area.top,
            right: layout.pane_b.left - (layout.pane_b.left - layout.pane_a.right) / 2 + 1,
            bottom: layout.area.bottom,
        };
        fill(draw.hDC, &split, SEPARATOR);
        paint_guide(
            draw.hDC,
            &layout.pane_a,
            layout.foot_a,
            layout.ground,
            GUIDE_A,
        );
        paint_guide(
            draw.hDC,
            &layout.pane_b,
            layout.foot_b,
            layout.ground,
            GUIDE_B,
        );
        if let Some(trace) = &self.trace_b {
            paint_bitmap(draw.hDC, trace, layout.cross_b, 0xc0);
        }
        if let Some(trace) = &self.trace_a {
            paint_bitmap(draw.hDC, trace, layout.cross_a, 0xc0);
        }
        if let Some(status) = self.status() {
            paint_caption(draw.hDC, layout.area, &status, text_color);
        }
    }
}

fn paint_guide(dc: HDC, pane: &RECT, foot: POINT, ground: i32, color: u32) {
    let baseline = RECT {
        left: pane.left,
        top: ground,
        right: pane.right,
        bottom: ground + 1,
    };
    let x = foot.x.clamp(pane.left, pane.right - 1);
    let marker = RECT {
        left: x,
        top: ground - 5,
        right: x + 1,
        bottom: ground + 6,
    };
    fill(dc, &baseline, color);
    fill(dc, &marker, color);
}

fn paint_bitmap(dc: HDC, bitmap: &Bitmap, bounds: RECT, alpha: u8) {
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if width <= 0 || height <= 0 {
        return;
    }
    unsafe {
        AlphaBlend(
            dc,
            bounds.left,
            bounds.top,
            width,
            height,
            bitmap.dc,
            0,
            0,
            bitmap.width,
            bitmap.height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        );
    }
}

fn paint_caption(dc: HDC, area: RECT, text: &str, color: u32) {
    let mut bounds = RECT {
        left: area.left + 4,
        top: area.top + 2,
        right: area.right - 4,
        bottom: area.top + 20,
    };
    let text = crate::window::wide(text);
    unsafe {
        let font = GetStockObject(DEFAULT_GUI_FONT) as HFONT;
        let previous = SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut bounds,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
    }
}

fn fill(dc: HDC, rect: &RECT, color: u32) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, rect, GetStockObject(DC_BRUSH) as HBRUSH);
    }
}

fn trace(frame: &Frame, color: [u8; 4]) -> io::Result<Bitmap> {
    let canvas = frame.canvas as i32;
    let mut bitmap = Bitmap::new(canvas, canvas)?;
    let pixels = frame.pixels.as_slice();
    let output = bitmap.pixels_mut();
    let alpha_at = |x: i32, y: i32| -> u8 {
        if x < 0 || y < 0 || x >= canvas || y >= canvas {
            0
        } else {
            pixels[((y * canvas + x) * 4 + 3) as usize]
        }
    };
    for y in 0..canvas {
        for x in 0..canvas {
            let index = ((y * canvas + x) * 4) as usize;
            let alpha = pixels[index + 3];
            let edge = alpha >= 24
                && (alpha_at(x - 1, y) < 24
                    || alpha_at(x + 1, y) < 24
                    || alpha_at(x, y - 1) < 24
                    || alpha_at(x, y + 1) < 24);
            output[(y * canvas + x) as usize] = if edge { color } else { [0; 4] };
        }
    }
    Ok(bitmap)
}
