use std::{
    borrow::Cow,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use windows_sys::Win32::Graphics::Gdi::{
    AlphaBlend, CreateRoundRectRgn, DeleteObject, ExtSelectClipRgn, RestoreDC, SaveDC,
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, RGN_AND,
};

use super::*;
use crate::{
    motion::{self, ActionOptions, Source},
    scene::{self, Bubble, Scene},
    video::Request,
};

// Requests can outlive the settings window that issued them.
static NEXT_STILL: AtomicU64 = AtomicU64::new(1);
static NEXT_ACTION: AtomicU64 = AtomicU64::new(1);

struct ActionPreview {
    id: u64,
    source: Source,
    options: ActionOptions,
    idle: Source,
    style: (u8, bool),
    playing: bool,
    error: Option<String>,
    frame: Option<Frame>,
    queued: Option<(Instant, Option<Frame>)>,
    clock: Option<(Instant, i64)>,
    first_pts: Option<i64>,
    total: Option<Duration>,
    ended: bool,
    layout: Option<ActionLayout>,
}

struct ActionLayout {
    dpi: u32,
    idle_mirror: bool,
    body: RECT,
    guide: POINT,
    idle_bounds: Option<RECT>,
}

impl ActionPreview {
    fn due(&self, frame: &Frame, now: Instant) -> Instant {
        self.clock.map_or(now, |(started, first_pts)| {
            started + Duration::from_micros(frame.pts.saturating_sub(first_pts).max(0) as u64)
        })
    }

    fn advance(&mut self, now: Instant) -> Option<Vec<u8>> {
        let (due, frame) = self.queued.take_if(|(due, _)| now >= *due)?;
        let Some(frame) = frame else {
            self.playing = false;
            self.ended = true;
            return None;
        };
        if self.clock.is_none() || now.saturating_duration_since(due) >= frame.duration {
            self.clock = Some((now, frame.pts));
        }
        Some(
            self.frame
                .replace(frame)
                .map_or_else(Vec::new, |old| old.pixels),
        )
    }

    fn stop(&mut self, requests: &Sender<Request>) {
        if self.playing {
            self.playing = false;
            if let Err(error) = requests.send(Request::ActionPreviewStop) {
                eprintln!("停止动作预览：{error}");
            }
        }
    }
}

enum IdleReference {
    Pending(u64),
    Ready(Frame),
    Failed,
}

#[derive(Default)]
pub(crate) struct Preview {
    scene: Scene,
    bounds: RECT,
    bubble: Option<Bubble>,
    avatar: Option<(PathBuf, AvatarMode)>,
    still: Option<Result<Frame, String>>,
    pending_still: Option<u64>,
    next: Option<Instant>,
    ready: bool,
    failed: bool,
    action: Option<ActionPreview>,
    idle_reference: Option<IdleReference>,
    idle_scene: Scene,
    repaint: bool,
    poster: Option<thumbnails::Thumbnail>,
    background: u8,
}

impl Preview {
    pub(super) fn set_poster(&mut self, poster: Option<thumbnails::Thumbnail>) {
        self.poster = poster.filter(|kind| !matches!(kind, thumbnails::Thumbnail::Imported));
        self.repaint = true;
    }

    pub(crate) fn start_action(
        &mut self,
        action: &motion::Action,
        options: &ActionOptions,
        style: (u8, bool),
        idle: &Source,
        requests: &Sender<Request>,
    ) -> crate::Result<()> {
        let id = NEXT_ACTION.fetch_add(1, Ordering::Relaxed);
        requests.send(Request::ActionPreview(id, action.source.clone()))?;
        self.action = Some(ActionPreview {
            id,
            source: action.source.clone(),
            options: ActionOptions {
                foot: options.foot,
                scale: options.scale,
                no_mirror: options.no_mirror,
                ..ActionOptions::default()
            },
            idle: idle.clone(),
            style,
            playing: true,
            error: None,
            frame: None,
            queued: None,
            clock: None,
            first_pts: None,
            total: None,
            ended: false,
            layout: None,
        });
        self.ready = false;
        self.repaint = true;
        Ok(())
    }

    pub(crate) fn action_finished(
        &mut self,
        id: u64,
        result: Result<Option<Frame>, String>,
        total: Option<Duration>,
        requests: &Sender<Request>,
    ) -> bool {
        let Some(action) = &mut self.action else {
            return false;
        };
        if action.id != id || !action.playing {
            return false;
        }
        action.total = total;
        match result {
            Ok(frame) => {
                let now = Instant::now();
                let due = if let Some(frame) = &frame {
                    action.first_pts.get_or_insert(frame.pts);
                    action.due(frame, now)
                } else {
                    let last = action.frame.as_ref().expect("preview EOF follows a frame");
                    action.due(last, now) + last.duration
                };
                action.queued = Some((due, frame));
            }
            Err(error) => self.fail_action(error, requests),
        }
        true
    }

    pub(super) fn action_progress(&self) -> Option<(Duration, Option<Duration>)> {
        let action = self.action.as_ref()?;
        let frame = action.frame.as_ref()?;
        let first = action
            .first_pts
            .expect("preview frame follows its first PTS");
        let elapsed = Duration::from_micros(frame.pts.saturating_sub(first).max(0) as u64);
        if action.ended {
            let end = elapsed + frame.duration;
            Some((end, Some(end)))
        } else {
            Some((elapsed, action.total))
        }
    }

    fn fail_action(&mut self, error: String, requests: &Sender<Request>) {
        let action = self.action.as_mut().unwrap();
        eprintln!("动作预览：{error}");
        action.error = Some(error);
        action.queued = None;
        action.stop(requests);
    }

    pub(crate) fn stop_action(&mut self, requests: &Sender<Request>) {
        if let Some(mut action) = self.action.take() {
            action.stop(requests);
            self.ready = false;
            self.repaint = true;
            self.frame_changed();
        }
    }

    pub(crate) fn action_deadline(&self) -> Option<Instant> {
        self.action.as_ref()?.queued.as_ref().map(|(due, _)| *due)
    }

    pub(crate) fn action_error(&self) -> Option<&str> {
        self.action.as_ref()?.error.as_deref()
    }

    pub(crate) fn action_playing(&self) -> bool {
        self.action.as_ref().is_some_and(|action| action.playing)
    }

    pub(crate) fn set_action_style(&mut self, style: (u8, bool)) {
        self.background = style.0;
        if let Some(action) = &mut self.action {
            if action.style.1 != style.1 {
                action.layout = None;
            }
            action.style = style;
        }
        self.repaint = true;
    }

    pub(super) fn invalidate_style(&mut self) {
        self.bubble = None;
        self.next = None;
        self.failed = false;
        self.repaint = true;
        if let Some(action) = &mut self.action {
            action.layout = None;
        }
    }

    pub(super) fn update_assets(&mut self, settings: &Settings) {
        let avatar = settings
            .avatar_path
            .as_ref()
            .map(|path| (path, settings.avatar_import_mode));
        if self.avatar.as_ref().map(|(path, mode)| (path, *mode)) != avatar {
            self.avatar = avatar.map(|(path, mode)| (path.clone(), mode));
            self.still = None;
            self.pending_still = None;
        }
        self.invalidate_style();
    }

    pub(super) fn finish_still(&mut self, id: u64, result: Result<Frame, String>) -> bool {
        if matches!(self.idle_reference, Some(IdleReference::Pending(pending)) if pending == id) {
            self.idle_reference = Some(match result {
                Ok(frame) => IdleReference::Ready(frame),
                Err(error) => {
                    eprintln!("动作预览参考图：{error}");
                    IdleReference::Failed
                }
            });
            if let Some(action) = &mut self.action {
                action.layout = None;
            }
            return true;
        }
        if self.pending_still != Some(id) {
            return false;
        }
        self.pending_still = None;
        self.still = Some(result);
        true
    }

    pub(super) fn frame_changed(&mut self) {
        self.next = None;
        self.failed = false;
    }

    pub(super) fn update(
        &mut self,
        view: HWND,
        dpi: u32,
        pet: &crate::Pet,
        now: Instant,
        actions: bool,
    ) {
        if std::mem::take(&mut self.repaint) {
            unsafe { InvalidateRect(view, ptr::null(), 0) };
        }
        if self.action.is_some() {
            if let Err(error) = self.render_action(view, dpi, pet, now) {
                self.fail_action(error.to_string(), &pet.worker.requests);
            }
            return;
        }
        if self.failed || (actions && self.poster.is_some()) {
            return;
        }
        if let Err(error) = self.render(view, dpi, pet, now) {
            self.failed = true;
            self.ready = false;
            unsafe { InvalidateRect(view, ptr::null(), 0) };
            eprintln!("设置预览：{error}");
        }
    }

    fn render_action(
        &mut self,
        view: HWND,
        dpi: u32,
        pet: &crate::Pet,
        now: Instant,
    ) -> crate::Result<()> {
        let action = self.action.as_mut().unwrap();
        let idle_mirror = pet.store.settings.mirrored;
        let mirror = idle_mirror && !action.options.no_mirror;
        if action.style.1 && self.idle_reference.is_none() {
            let id = NEXT_STILL.fetch_add(1, Ordering::Relaxed);
            pet.worker.requests.send(Request::Preview(id, None))?;
            self.idle_reference = Some(IdleReference::Pending(id));
        }
        let ended_before = action.ended;
        let pixels = action.advance(now);
        let finished = action.ended && !ended_before;
        let layout_changed = action
            .layout
            .as_ref()
            .is_none_or(|layout| layout.dpi != dpi || layout.idle_mirror != idle_mirror);
        if layout_changed {
            let mut area = RECT::default();
            unsafe { GetClientRect(view, &mut area) };
            let width = area.right - area.left;
            let height = area.bottom - area.top;
            let base = (width.min(height) * 4 / 5).max(1) as u32;
            let size = (base * u32::from(action.options.scale) + 50) / 100;
            let anchor = action.options.anchor(&action.source, size);
            let idle_anchor = action.idle.anchor(base);
            let idle_x = if idle_mirror {
                base as i32 - idle_anchor.x
            } else {
                idle_anchor.x
            };
            let foot = POINT {
                x: area.left + (width - base as i32) / 2 + idle_x,
                y: area.top + (height - base as i32) / 2 + idle_anchor.y,
            };
            let body = scene::body_rect(foot, size as i32, anchor, mirror, None);
            let guide = scene::constrain_foot(foot, body, area);
            let mut idle_bounds = None;
            if let (true, Some(IdleReference::Ready(frame))) =
                (action.style.1, &self.idle_reference)
            {
                let idle_body =
                    scene::body_rect(guide, base as i32, idle_anchor, idle_mirror, None);
                match compose_frame(&mut self.idle_scene, frame, idle_body, idle_mirror) {
                    Ok(bounds) => idle_bounds = Some(bounds),
                    Err(error) => {
                        eprintln!("动作预览参考图：{error}");
                        self.idle_reference = Some(IdleReference::Failed);
                    }
                }
            }
            action.layout = Some(ActionLayout {
                dpi,
                idle_mirror,
                body: scene::body_rect(guide, size as i32, anchor, mirror, None),
                guide,
                idle_bounds,
            });
        }
        if pixels.is_some() || layout_changed || finished {
            if let Some(frame) = &action.frame {
                let body = action.layout.as_ref().unwrap().body;
                self.bounds = compose_frame(&mut self.scene, frame, body, mirror)?;
                self.ready = true;
            }
            unsafe { InvalidateRect(view, ptr::null(), 0) };
        }
        if let Some(pixels) = pixels {
            pet.worker
                .requests
                .send(Request::ActionPreviewNext(action.id, pixels))?;
        }
        Ok(())
    }

    fn render(
        &mut self,
        view: HWND,
        dpi: u32,
        pet: &crate::Pet,
        now: Instant,
    ) -> crate::Result<()> {
        if pet.visible && self.ready && self.next.is_some_and(|next| now < next) {
            return Ok(());
        }
        let settings = &pet.store.settings;
        let (clip, frame) = match &pet.displayed {
            Some((clip, frame)) => (*clip, frame),
            None if pet.visible => return Ok(()),
            None => {
                let Some(still) = &self.still else {
                    if self.pending_still.is_none() {
                        let id = NEXT_STILL.fetch_add(1, Ordering::Relaxed);
                        pet.worker
                            .requests
                            .send(Request::Preview(id, self.avatar.clone()))?;
                        self.pending_still = Some(id);
                    }
                    return Ok(());
                };
                (None, still.as_ref().map_err(Clone::clone)?)
            }
        };
        self.next = Some(now + Duration::from_millis(66));
        let mut area = RECT::default();
        unsafe { GetClientRect(view, &mut area) };
        let mut size = (f64::from(physical(104, dpi)) * settings.scale / 0.72).round() as u32;
        let anchor = if let Some(id) = clip {
            let action = &pet.catalog.actions[id];
            size = (size * u32::from(action.options.scale) + 50) / 100;
            action.anchor(size)
        } else {
            pet.catalog.fallback.anchor(size)
        };
        let mirror = pet.clip_mirrored(clip);
        let anchor_x = if mirror {
            size as i32 - anchor.x
        } else {
            anchor.x
        };
        let foot = POINT {
            x: (area.right - size as i32) / 2 + anchor_x,
            y: area.bottom - physical(36, dpi),
        };
        let press = pet.press_pose();
        let body = scene::body_rect(foot, size as i32, anchor, mirror, press);
        let (body, angle) = if let Some(pose) = press {
            (body, pose.angle)
        } else if let Some(pose) = pet.idle_pose(now) {
            (crate::idle::pose_rect(body, dpi, pose), pose.angle)
        } else {
            (body, 0.)
        };
        let reaction = crate::proximity::Reaction { dx: 0., angle };
        if self.bubble.is_none() {
            self.bubble = Some(Bubble::new(
                Cow::Borrowed("我在。"),
                now,
                crate::speech::Priority::Ambient,
                dpi,
                settings,
                pet.media.background.as_ref(),
                pet.bubble_font(),
                area,
            )?);
        }
        let bubble = self
            .bubble
            .as_ref()
            .map(|bubble| (bubble.rect(body, area), bubble));
        let (bounds, _) = self.scene.compose(
            &frame.pixels,
            frame.canvas,
            body,
            mirror,
            bubble,
            reaction,
            press.map(|_| foot),
            &[],
            scene::BodyTint::None,
        )?;
        self.bounds = bounds;
        self.ready = true;
        unsafe { InvalidateRect(view, ptr::null(), 0) };
        Ok(())
    }

    pub(super) fn paint(
        &self,
        draw: &DRAWITEMSTRUCT,
        hwnd: HWND,
        thumbnails: Option<&thumbnails::Thumbnails>,
    ) {
        let p = chrome::palette(hwnd);
        let actions = action_page(hwnd);
        let region = begin_preview_clip(draw, hwnd, p.card);
        if actions {
            paint_action_background(draw, self.background, p.checker);
            if self.action.is_none() {
                if let (Some(kind), Some(thumbnails)) = (self.poster, thumbnails) {
                    let bounds = draw.rcItem;
                    let inset = (bounds.bottom - bounds.top) / 12;
                    let art = RECT {
                        top: bounds.top + inset,
                        bottom: bounds.bottom - inset,
                        ..bounds
                    };
                    thumbnails.paint_poster(draw.hDC, art, kind);
                    end_preview_clip(draw, region);
                    return;
                }
            }
        } else {
            fill(draw.hDC, &draw.rcItem, p.checker[0]);
        }
        if let Some(action) = &self.action {
            if let (true, Some(layout)) = (action.style.1, &action.layout) {
                if let Some(bounds) = layout.idle_bounds {
                    paint_scene(draw, &self.idle_scene, bounds, 100);
                }
            }
        }
        if self.ready {
            paint_scene(draw, &self.scene, self.bounds, 255);
        }
        if let Some(action) = &self.action {
            if let (true, Some(layout)) = (action.style.1, &action.layout) {
                paint_guide(draw, layout.guide);
            }
        }
        end_preview_clip(draw, region);
    }
}

fn begin_preview_clip(draw: &DRAWITEMSTRUCT, hwnd: HWND, card: u32) -> i32 {
    let area = draw.rcItem;
    fill(draw.hDC, &area, card);
    let diameter = physical(24, layout_dpi(hwnd));
    unsafe {
        let saved = SaveDC(draw.hDC);
        if saved == 0 {
            return 0;
        }
        let region = CreateRoundRectRgn(
            area.left,
            area.top,
            area.right,
            area.bottom,
            diameter,
            diameter,
        );
        if !region.is_null() {
            ExtSelectClipRgn(draw.hDC, region, RGN_AND);
            DeleteObject(region);
        }
        saved
    }
}

fn end_preview_clip(draw: &DRAWITEMSTRUCT, saved: i32) {
    if saved != 0 {
        unsafe { RestoreDC(draw.hDC, saved) };
    }
}

fn compose_frame(
    scene: &mut Scene,
    frame: &Frame,
    body: RECT,
    mirror: bool,
) -> crate::Result<RECT> {
    let (bounds, _) = scene.compose(
        &frame.pixels,
        frame.canvas,
        body,
        mirror,
        None,
        crate::proximity::Reaction { dx: 0., angle: 0. },
        None,
        &[],
        scene::BodyTint::None,
    )?;
    Ok(bounds)
}

fn paint_scene(draw: &DRAWITEMSTRUCT, scene: &Scene, bounds: RECT, alpha: u8) {
    let bitmap = scene.bitmap.as_ref().unwrap();
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    unsafe {
        AlphaBlend(
            draw.hDC,
            bounds.left,
            bounds.top,
            width,
            height,
            bitmap.dc,
            0,
            0,
            width,
            height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        );
    }
}

fn paint_action_background(draw: &DRAWITEMSTRUCT, style: u8, checker: [u32; 2]) {
    let area = &draw.rcItem;
    match style {
        1 => fill(draw.hDC, area, 0xffffff),
        2 => fill(draw.hDC, area, 0x151319),
        _ => {
            const TILE: i32 = 12;
            fill(draw.hDC, area, checker[0]);
            for (row, top) in (area.top..area.bottom).step_by(TILE as usize).enumerate() {
                let start = area.left + (row % 2) as i32 * TILE;
                for left in (start..area.right).step_by(2 * TILE as usize) {
                    let cell = RECT {
                        left,
                        top,
                        right: (left + TILE).min(area.right),
                        bottom: (top + TILE).min(area.bottom),
                    };
                    fill(draw.hDC, &cell, checker[1]);
                }
            }
        }
    }
}

fn paint_guide(draw: &DRAWITEMSTRUCT, foot: POINT) {
    const GUIDE_COLOR: u32 = 0xdd8042;
    let area = &draw.rcItem;
    if area.left >= area.right || area.top >= area.bottom {
        return;
    }
    let x = foot.x.clamp(area.left, area.right - 1);
    let y = foot.y.clamp(area.top, area.bottom - 1);
    let baseline = RECT {
        left: area.left,
        top: y,
        right: area.right,
        bottom: y + 1,
    };
    let marker = RECT {
        left: x,
        top: (y - 5).max(area.top),
        right: x + 1,
        bottom: (y + 6).min(area.bottom),
    };
    fill(draw.hDC, &baseline, GUIDE_COLOR);
    fill(draw.hDC, &marker, GUIDE_COLOR);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_avatar_discards_an_outstanding_preview_result() {
        let mut preview = Preview::default();
        preview.pending_still = Some(1);
        let settings = Settings {
            avatar_path: Some(PathBuf::from("new.png")),
            ..Settings::default()
        };
        preview.update_assets(&settings);
        preview.pending_still = Some(2);

        assert!(!preview.finish_still(1, Err("old avatar failed".into())));
        assert!(preview.finish_still(
            2,
            Ok(Frame {
                pixels: vec![1, 2, 3, 255],
                canvas: 1,
                pts: 0,
                duration: Duration::ZERO,
            }),
        ));
        assert_eq!(preview.still.unwrap().unwrap().pixels, [1, 2, 3, 255]);
    }
}
