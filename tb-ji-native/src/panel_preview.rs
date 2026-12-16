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
    action_seam::{PreviewClip, Seam},
    motion::{self, ActionOptions, Source},
    scene::{self, Bubble, Scene},
    video::Request,
};

// Requests can outlive the settings window that issued them.
static NEXT_STILL: AtomicU64 = AtomicU64::new(1);
static NEXT_ACTION: AtomicU64 = AtomicU64::new(1);

struct ActionPreview {
    id: u64,
    clips: Vec<PreviewClip>,
    current: usize,
    group: bool,
    idle: Source,
    style: (u8, bool),
    playing: bool,
    switching: bool,
    error: Option<String>,
    frame: Option<Frame>,
    queued: Option<(Instant, Option<Frame>)>,
    clock: Option<(Instant, i64)>,
    first_pts: Option<i64>,
    total: Option<Duration>,
    ended: bool,
    layout: Option<ActionLayout>,
}

impl ActionPreview {
    fn clip(&self) -> &PreviewClip {
        &self.clips[self.current]
    }

    fn options(&self) -> &ActionOptions {
        &self.clip().options
    }
}

struct ActionLayout {
    dpi: u32,
    size: (i32, i32),
    idle_mirror: bool,
    body: RECT,
    guide: POINT,
    idle_bounds: Option<RECT>,
}

impl ActionPreview {
    fn scaled(&self, duration: Duration) -> Duration {
        motion::playback_duration(duration, self.options().speed_percent)
    }

    fn due(&self, frame: &Frame, now: Instant) -> Instant {
        self.clock.map_or(now, |(started, first_pts)| {
            started
                + self.scaled(Duration::from_micros(
                    frame.pts.saturating_sub(first_pts).max(0) as u64,
                ))
        })
    }

    fn advance(&mut self, now: Instant) -> Option<Vec<u8>> {
        let (due, frame) = self.queued.take_if(|(due, _)| now >= *due)?;
        let Some(frame) = frame else {
            if self.current + 1 < self.clips.len() {
                self.current += 1;
                self.first_pts = None;
                self.clock = None;
                self.layout = None;
                self.switching = true;
                return None;
            }
            self.playing = false;
            self.ended = true;
            return None;
        };
        if self.clock.is_none() || now.saturating_duration_since(due) >= self.scaled(frame.duration)
        {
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
    bubble: Option<((i32, i32, u32), Bubble)>,
    bubble_bounds: RECT,
    avatar: Option<(PathBuf, AvatarMode)>,
    still: Option<Result<Frame, String>>,
    pending_still: Option<u64>,
    next: Option<Instant>,
    ready: bool,
    failed: bool,
    action: Option<ActionPreview>,
    seam: Option<Seam>,
    idle_reference: Option<IdleReference>,
    idle_scene: Scene,
    repaint: bool,
    poster: Option<thumbnails::Thumbnail>,
    background: u8,
}

impl Preview {
    pub(super) fn set_poster(&mut self, poster: Option<thumbnails::Thumbnail>) {
        self.poster = poster;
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
        let clip = PreviewClip {
            source: action.source.clone(),
            options: ActionOptions {
                foot: options.foot,
                scale: options.scale,
                no_mirror: options.no_mirror,
                speed_percent: options.speed_percent,
                ..ActionOptions::default()
            },
        };
        self.start_clips(std::slice::from_ref(&clip), style, idle, requests, false)
    }

    /// Streams a whole action group. Each clip's own display options apply to
    /// that clip, so a chain keeps its authored foot and scale across the seam.
    pub(crate) fn start_group(
        &mut self,
        clips: &[PreviewClip],
        style: (u8, bool),
        idle: &Source,
        requests: &Sender<Request>,
    ) -> crate::Result<()> {
        self.start_clips(clips, style, idle, requests, true)
    }

    fn start_clips(
        &mut self,
        clips: &[PreviewClip],
        style: (u8, bool),
        idle: &Source,
        requests: &Sender<Request>,
        group: bool,
    ) -> crate::Result<()> {
        let id = NEXT_ACTION.fetch_add(1, Ordering::Relaxed);
        requests.send(Request::ActionPreview(id, clips[0].source.clone()))?;
        self.action = Some(ActionPreview {
            id,
            clips: clips.to_vec(),
            current: 0,
            group,
            idle: idle.clone(),
            style,
            playing: true,
            switching: false,
            error: None,
            frame: None,
            queued: None,
            clock: None,
            first_pts: None,
            total: None,
            ended: false,
            layout: None,
        });
        self.seam = None;
        self.ready = false;
        self.repaint = true;
        Ok(())
    }

    pub(crate) fn start_seam(
        &mut self,
        a: PreviewClip,
        b: PreviewClip,
        style: (u8, bool),
        requests: &Sender<Request>,
    ) -> crate::Result<()> {
        let id = NEXT_ACTION.fetch_add(1, Ordering::Relaxed);
        self.action = None;
        self.seam = Some(Seam::start(id, a, b, requests)?);
        self.background = style.0;
        self.ready = false;
        self.repaint = true;
        Ok(())
    }

    pub(crate) fn seam_active(&self) -> bool {
        self.seam.is_some()
    }

    pub(crate) fn seam_ready(&self) -> bool {
        self.seam.as_ref().is_some_and(Seam::ready)
    }

    pub(crate) fn seam_step(&mut self, delta: i32) -> bool {
        match &mut self.seam {
            Some(seam) => seam.step(delta),
            None => false,
        }
    }

    pub(crate) fn seam_status(&self) -> Option<String> {
        self.seam.as_ref()?.status()
    }

    pub(crate) fn seam_error(&self) -> Option<&str> {
        self.seam.as_ref()?.error()
    }

    pub(crate) fn action_finished(
        &mut self,
        id: u64,
        result: Result<Option<Frame>, String>,
        total: Option<Duration>,
        requests: &Sender<Request>,
    ) -> bool {
        if let Some(seam) = &mut self.seam {
            if seam.matches(id) {
                seam.on_response(result, requests);
                self.repaint = true;
                return true;
            }
        }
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
                    action.due(last, now) + action.scaled(last.duration)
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
        let first = action.first_pts?;
        let speed_percent = action.options().speed_percent;
        let elapsed = motion::playback_duration(
            Duration::from_micros(frame.pts.saturating_sub(first).max(0) as u64),
            speed_percent,
        );
        if action.ended {
            let end = elapsed + motion::playback_duration(frame.duration, speed_percent);
            Some((end, Some(end)))
        } else {
            let total = action
                .total
                .map(|total| motion::playback_duration(total, speed_percent));
            Some((elapsed, total))
        }
    }

    fn fail_action(&mut self, error: String, requests: &Sender<Request>) {
        let action = self.action.as_mut().unwrap();
        eprintln!("动作预览：{error}");
        action.error = Some(error);
        action.queued = None;
        action.stop(requests);
    }

    /// Stops an action group and any seam comparison. The worker accepts one
    /// stop marker either way, so both are released through the same request.
    pub(crate) fn stop_previews(&mut self, requests: &Sender<Request>) -> bool {
        let stopped = self.action.take().is_some() | self.seam.take().is_some();
        if stopped {
            if let Err(error) = requests.send(Request::ActionPreviewStop) {
                eprintln!("停止动作预览：{error}");
            }
            self.ready = false;
            self.repaint = true;
            self.frame_changed();
        }
        stopped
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

    pub(crate) fn action_group_playing(&self) -> bool {
        self.action
            .as_ref()
            .is_some_and(|action| action.group && action.playing)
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
        if let Some(seam) = &mut self.seam {
            seam.invalidate();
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

    /// Forces the next preview frame to recompose while keeping the cached
    /// bubble sprite, whose pixels do not depend on these fields.
    pub(super) fn invalidate_frame(&mut self) {
        self.frame_changed();
        self.repaint = true;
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
        if self.seam.is_some() {
            let result = self.render_seam(view, dpi, pet);
            if let Err(error) = result {
                let message = error.to_string();
                if let Some(seam) = &mut self.seam {
                    seam.set_error(message.clone());
                }
                eprintln!("接缝预览：{message}");
                unsafe { InvalidateRect(view, ptr::null(), 0) };
            }
            return;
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

    fn render_seam(&mut self, view: HWND, dpi: u32, pet: &crate::Pet) -> crate::Result<()> {
        let mirrored = pet.store.settings.mirrored;
        let mut area = RECT::default();
        unsafe { GetClientRect(view, &mut area) };
        let seam = self.seam.as_mut().unwrap();
        if seam.needs_compose(area, dpi, mirrored) {
            seam.compose(area, dpi, mirrored)?;
            unsafe { InvalidateRect(view, ptr::null(), 0) };
        }
        Ok(())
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
        if action.style.1 && self.idle_reference.is_none() {
            let id = NEXT_STILL.fetch_add(1, Ordering::Relaxed);
            pet.worker.requests.send(Request::Preview(id, None))?;
            self.idle_reference = Some(IdleReference::Pending(id));
        }
        let ended_before = action.ended;
        let pixels = action.advance(now);
        let finished = action.ended && !ended_before;
        let switched = std::mem::take(&mut action.switching);
        if switched {
            let source = action.clip().source.clone();
            pet.worker
                .requests
                .send(Request::ActionPreview(action.id, source))?;
        }
        let mirror = idle_mirror && !action.options().no_mirror;
        let mut area = RECT::default();
        unsafe { GetClientRect(view, &mut area) };
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let layout_changed = action.layout.as_ref().is_none_or(|layout| {
            layout.dpi != dpi || layout.size != (width, height) || layout.idle_mirror != idle_mirror
        });
        if layout_changed {
            // Reserve space for the full 150% scale while keeping a common
            // 100% reference across clips and across separate previews.
            let base = (width.min(height) * 2 / 3).max(1) as u32;
            let size = (base * u32::from(action.options().scale) + 50) / 100;
            let anchor = action.options().anchor(&action.clip().source, size);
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
                size: (width, height),
                idle_mirror,
                body: scene::body_rect(guide, size as i32, anchor, mirror, None),
                guide,
                idle_bounds,
            });
        }
        // While a group switches clips the previous frame stays on screen; it
        // is recomposed only after the new clip's first frame sets its PTS.
        let ready_frame = action.first_pts.is_some();
        if (pixels.is_some() || layout_changed || finished) && ready_frame {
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
        let base_body = pet.body(clip, None);
        let mirror = pet.clip_mirrored(clip);
        let press = pet.press_pose();
        let body = pet.body(clip, press);
        let (body, angle) = if let Some(pose) = press {
            (body, pose.angle)
        } else if let Some(pose) = pet.idle_pose(now) {
            (crate::idle::pose_rect(body, pet.dpi, pose), pose.angle)
        } else {
            (body, 0.)
        };
        let reaction = crate::proximity::Reaction { dx: 0., angle };
        let bubble_rect = pet.bubble_rect(body);
        let bubble_size = (
            bubble_rect.right - bubble_rect.left,
            bubble_rect.bottom - bubble_rect.top,
            pet.dpi,
        );
        if self
            .bubble
            .as_ref()
            .is_none_or(|(size, _)| *size != bubble_size)
        {
            let bubble = Bubble::new(
                Cow::Borrowed("我在。"),
                now,
                crate::speech::Priority::Ambient,
                pet.dpi,
                settings,
                pet.media.background.as_ref(),
                pet.bubble_font(),
                pet.work_area,
            )?;
            self.bubble = Some((bubble_size, bubble));
        }
        // Fit the desktop layout with one scale for the character, bubble and
        // their separation. Keep the unsquashed body in the fit during poses.
        let content = scene::union(base_body, bubble_rect);
        let width = f64::from(content.right - content.left);
        let height = f64::from(content.bottom - content.top);
        let pad = physical(12, dpi);
        let zoom = (f64::from(physical(104, dpi)) / f64::from(crate::character_size(None, 0.72)))
            .min(f64::from((area.right - 2 * pad).max(1)) / width)
            .min(f64::from((area.bottom - 2 * pad).max(1)) / height);
        let left = (area.right - (width * zoom).round() as i32) / 2;
        let top = (area.bottom - (height * zoom).round() as i32) / 2;
        let point = |x, y| POINT {
            x: left + (f64::from(x - content.left) * zoom).round() as i32,
            y: top + (f64::from(y - content.top) * zoom).round() as i32,
        };
        let rect = |bounds: RECT| {
            let start = point(bounds.left, bounds.top);
            let end = point(bounds.right, bounds.bottom);
            RECT {
                left: start.x,
                top: start.y,
                right: end.x.max(start.x + 1),
                bottom: end.y.max(start.y + 1),
            }
        };
        self.bubble_bounds = rect(bubble_rect);
        let (bounds, _) = self.scene.compose(
            &frame.pixels,
            frame.canvas,
            rect(body),
            mirror,
            None,
            reaction,
            press.map(|_| point(pet.foot.x, pet.foot.y)),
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
            if let Some(seam) = &self.seam {
                let backdrop = match self.background {
                    1 => 0xffffff,
                    2 => 0x151319,
                    _ => p.checker[0],
                };
                let red = (backdrop >> 16) & 0xff;
                let green = (backdrop >> 8) & 0xff;
                let blue = backdrop & 0xff;
                let text = if 299 * red + 587 * green + 114 * blue > 140_000 {
                    0x27233c
                } else {
                    0xffffff
                };
                seam.paint(draw, text);
                end_preview_clip(draw, region);
                return;
            }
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
            if self.action.is_none() {
                if let Some((_, bubble)) = &self.bubble {
                    let sprite = bubble.sprite();
                    paint_bitmap(
                        draw,
                        sprite,
                        self.bubble_bounds,
                        sprite.width,
                        sprite.height,
                        255,
                    );
                }
            }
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

pub(crate) fn compose_frame(
    scene: &mut Scene,
    frame: &Frame,
    body: RECT,
    mirror: bool,
) -> std::io::Result<RECT> {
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

pub(crate) fn paint_scene(draw: &DRAWITEMSTRUCT, scene: &Scene, bounds: RECT, alpha: u8) {
    paint_bitmap(
        draw,
        scene.bitmap.as_ref().unwrap(),
        bounds,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        alpha,
    );
}

fn paint_bitmap(
    draw: &DRAWITEMSTRUCT,
    bitmap: &window::Bitmap,
    bounds: RECT,
    source_width: i32,
    source_height: i32,
    alpha: u8,
) {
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
            source_width,
            source_height,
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

    fn source() -> Source {
        Source {
            path: PathBuf::from("clip"),
            canvas: [1, 1],
            foot: [0, 0],
        }
    }

    fn preview_clip(speed_percent: u16) -> PreviewClip {
        PreviewClip {
            source: source(),
            options: ActionOptions {
                speed_percent,
                ..ActionOptions::default()
            },
        }
    }

    fn action(speeds: &[u16], started: Instant) -> ActionPreview {
        ActionPreview {
            id: 0,
            clips: speeds.iter().map(|speed| preview_clip(*speed)).collect(),
            current: 0,
            group: speeds.len() > 1,
            idle: source(),
            style: (0, false),
            playing: true,
            switching: false,
            error: None,
            frame: None,
            queued: None,
            clock: Some((started, 0)),
            first_pts: Some(0),
            total: None,
            ended: false,
            layout: None,
        }
    }

    fn frame(pts: i64, millis: u64) -> Frame {
        Frame {
            pixels: Vec::new(),
            canvas: 1,
            total: None,
            pts,
            duration: Duration::from_millis(millis),
        }
    }

    #[test]
    fn preview_deadlines_and_late_rebase_follow_speed() {
        let started = Instant::now();
        let mut preview = action(&[200], started);
        let first = frame(80_000, 100);
        let due = preview.due(&first, started);
        assert_eq!(due, started + Duration::from_millis(40));
        preview.queued = Some((due, Some(first)));
        assert!(preview.advance(due - Duration::from_millis(1)).is_none());
        assert!(preview.advance(due).is_some());
        assert_eq!(preview.clock, Some((started, 0)));

        let late = frame(200_000, 100);
        let due = preview.due(&late, started);
        assert_eq!(due, started + Duration::from_millis(100));
        preview.queued = Some((due, Some(late)));
        let now = due + Duration::from_millis(50);
        assert!(preview.advance(now).is_some());
        assert_eq!(preview.clock, Some((now, 200_000)));
    }

    #[test]
    fn preview_eof_holds_the_last_frame_for_the_scaled_duration() {
        let started = Instant::now();
        let mut action = action(&[200], started);
        action.frame = Some(frame(0, 100));
        let mut preview = Preview {
            action: Some(action),
            ..Preview::default()
        };
        let (requests, _receiver) = std::sync::mpsc::channel::<Request>();

        assert!(preview.action_finished(0, Ok(None), Some(Duration::from_secs(1)), &requests));

        let (due, frame) = preview.action.as_ref().unwrap().queued.as_ref().unwrap();
        assert_eq!(*due, started + Duration::from_millis(50));
        assert!(frame.is_none());
    }

    #[test]
    fn preview_progress_reports_scaled_time() {
        let started = Instant::now();
        let mut action = action(&[200], started);
        action.frame = Some(frame(200_000, 100));
        action.total = Some(Duration::from_secs(1));
        let mut preview = Preview {
            action: Some(action),
            ..Preview::default()
        };
        assert_eq!(
            preview.action_progress(),
            Some((Duration::from_millis(100), Some(Duration::from_millis(500))))
        );

        preview.action.as_mut().unwrap().ended = true;
        assert_eq!(
            preview.action_progress(),
            Some((Duration::from_millis(150), Some(Duration::from_millis(150))))
        );
    }

    #[test]
    fn group_preview_applies_each_clips_speed() {
        let started = Instant::now();
        let mut preview = action(&[200, 50], started);
        preview.frame = Some(frame(0, 100));
        preview.queued = Some((started, None));
        assert!(preview.advance(started).is_none());
        assert_eq!(preview.current, 1);
        assert!(preview.clock.is_none());

        let first = frame(500_000, 100);
        preview.first_pts = Some(first.pts);
        preview.queued = Some((started, Some(first)));
        assert!(preview.advance(started).is_some());
        assert_eq!(preview.clock, Some((started, 500_000)));
        assert_eq!(
            preview.due(&frame(600_000, 100), started),
            started + Duration::from_millis(200)
        );
    }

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
                total: None,
                canvas: 1,
                pts: 0,
                duration: Duration::ZERO,
            }),
        ));
        assert_eq!(preview.still.unwrap().unwrap().pixels, [1, 2, 3, 255]);
    }
}
