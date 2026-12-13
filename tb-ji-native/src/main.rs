#![windows_subsystem = "windows"]

mod action_drafts;
mod action_ipc;
mod action_library;
mod action_pack;
mod action_runtime;
mod action_seam;
mod action_ui;
mod batch_actions;
mod config;
mod desktop;
mod desktop_modes;
mod diagnostics;
mod file_picker;
mod floating_speech;
mod focus;
mod focus_presets;
mod follow;
mod font;
mod hotkeys;
mod idle;
mod idle_motion;
mod idle_phase;
mod images;
mod instance;
mod media;
mod migration;
mod motion;
mod panel;
mod peek;
mod pet_controls;
mod physics;
mod press;
mod press_motion;
mod profile_backup;
mod profile_ui;
mod proximity;
mod recycle;
mod recycle_ui;
mod scene;
mod speech;
mod speech_lines;
mod startup;
mod video;
mod wander;
mod window;
mod work_edge;

use std::{
    borrow::Cow,
    env,
    error::Error,
    ffi::OsString,
    io,
    path::PathBuf,
    ptr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use config::Store;
use diagnostics::Code;
use motion::Catalog;
use panel::Panel;
use scene::{Bubble, Scene};
use speech::Priority;
use video::{Frame, Request, Response, Worker};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, POINT, RECT, WAIT_FAILED, WAIT_OBJECT_0},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::{
            GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
            VK_ESCAPE, VK_RETURN,
        },
        WindowsAndMessaging::*,
    },
};

const CHARACTER_BASE_PIXELS: f64 = 610.;
type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;
const DRAG_THRESHOLD: u32 = 5;

struct Options {
    manifest: PathBuf,
    size: Option<u32>,
    settings: Option<PathBuf>,
    import_settings: Option<PathBuf>,
    production: bool,
    rollback: Option<PathBuf>,
    action_server: bool,
    action_command: Option<action_ipc::Command>,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut manifest = None;
        let mut size = None;
        let mut settings = None;
        let mut import_settings = None;
        let mut production = false;
        let mut autostart = false;
        let mut rollback = None;
        let mut action_server = false;
        let mut action_command = None;
        let mut args = args.into_iter();
        while let Some(option) = args.next() {
            if option == "--production" {
                production = true;
                continue;
            }
            if option == "--autostart" {
                autostart = true;
                continue;
            }
            if option == "--action-server" {
                action_server = true;
                continue;
            }
            if option == "--action-list" {
                if action_command.replace(action_ipc::Command::List).is_some() {
                    return Err("一次只能指定一个动作命令".into());
                }
                continue;
            }
            let value = args
                .next()
                .ok_or_else(|| format!("missing value after {}", option.to_string_lossy()))?;
            match option.to_str() {
                Some("--manifest") => manifest = Some(PathBuf::from(value)),
                Some("--size") => size = Some(value.to_str().ok_or("invalid --size")?.parse()?),
                Some("--settings") => settings = Some(PathBuf::from(value)),
                Some("--import-settings") => import_settings = Some(PathBuf::from(value)),
                Some("--rollback") => rollback = Some(PathBuf::from(value)),
                Some("--action-play" | "--action-status" | "--action-event") => {
                    let value = value.into_string().map_err(|_| "动作参数必须为有效文本")?;
                    let command = match option.to_str().unwrap() {
                        "--action-play" => action_ipc::Command::Play(value),
                        "--action-status" => action_ipc::Command::Status(value.parse()?),
                        _ => action_ipc::Command::Event(value),
                    };
                    if action_command.replace(command).is_some() {
                        return Err("一次只能指定一个动作命令".into());
                    }
                }
                _ => return Err(format!("unknown option: {}", option.to_string_lossy()).into()),
            }
        }
        production |= rollback.is_some();
        if production && (settings.is_some() || import_settings.is_some()) {
            return Err(
                "--production 使用正式配置目录，不能搭配 --settings 或 --import-settings".into(),
            );
        }
        if autostart && (!production || rollback.is_some()) {
            return Err("--autostart 需要 --production".into());
        }
        if action_command.is_some()
            && (action_server
                || rollback.is_some()
                || autostart
                || import_settings.is_some()
                || manifest.is_some()
                || size.is_some())
        {
            return Err("动作客户端只接受 --settings 或 --production 选择配置".into());
        }
        if action_server && rollback.is_some() {
            return Err("回退时无法启动本地动作接口".into());
        }
        if size.is_some_and(|value| !(64..=1024).contains(&value)) {
            return Err("--size must be between 64 and 1024 physical pixels".into());
        }
        let manifest = match manifest {
            Some(path) => path,
            None => env::current_exe()?
                .with_file_name("assets")
                .join("motion/actions.json"),
        };
        Ok(Self {
            manifest,
            size,
            settings,
            import_settings,
            production,
            rollback,
            action_server,
            action_command,
        })
    }
}

struct Active {
    id: u64,
    clip: Option<usize>,
    speed_percent: u16,
    started: Instant,
    first_pts: i64,
    origin_pts: i64,
    last_due: Instant,
    last_duration: Duration,
    next: Option<Frame>,
    requested: bool,
    ended: bool,
}

impl Active {
    fn due(&self, frame: &Frame) -> Instant {
        self.started
            + motion::playback_duration(
                Duration::from_micros(frame.pts.saturating_sub(self.first_pts).max(0) as u64),
                self.speed_percent,
            )
    }

    /// Schedules a freshly decoded frame that is ready at `now`. A decoder that
    /// fell at least one whole frame behind has its timeline rebased, so the
    /// recovered frame is shown now instead of every later frame being dropped
    /// as stale while the decoder keeps chasing the original clock.
    fn record(&mut self, frame: &Frame, now: Instant) {
        let due = self.due(frame);
        if now.saturating_duration_since(due)
            >= motion::playback_duration(frame.duration, self.speed_percent)
        {
            self.started = now;
            self.first_pts = frame.pts;
            self.last_due = now;
        } else {
            self.last_due = due;
        }
        self.last_duration = frame.duration;
    }

    fn deadline(&self) -> Option<Instant> {
        if let Some(frame) = &self.next {
            Some(self.due(frame))
        } else if self.ended {
            Some(self.last_due + motion::playback_duration(self.last_duration, self.speed_percent))
        } else {
            None
        }
    }
}

fn sample() -> (f64, f64, f64) {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let bits = time.wrapping_mul(0x9e3779b97f4a7c15);
    let unit = |shift: u32| ((bits >> shift) & 0xffffu64) as f64 / 65535.;
    (unit(0), unit(21), unit(42))
}

struct Drag {
    cursor_start: POINT,
    foot_start: POINT,
    samples: physics::Samples,
    caught: bool,
    dpi: u32,
    moved: bool,
    origin_edge: work_edge::Edge,
    hold_at: Option<Instant>,
    held: bool,
}

impl Drag {
    fn start(
        hwnd: HWND,
        cursor: POINT,
        foot: POINT,
        dpi: u32,
        origin_edge: work_edge::Edge,
        hold_at: Option<Instant>,
        caught: bool,
    ) -> Self {
        unsafe {
            SetCapture(hwnd);
        }
        Self {
            cursor_start: cursor,
            foot_start: foot,
            samples: physics::Samples::new(Instant::now(), foot),
            caught,
            dpi,
            moved: false,
            origin_edge,
            hold_at,
            held: false,
        }
    }

    fn position(&mut self, cursor: POINT) -> Option<POINT> {
        let dx = cursor.x - self.cursor_start.x;
        let dy = cursor.y - self.cursor_start.y;
        if !self.moved
            && dx.unsigned_abs() + dy.unsigned_abs()
                < scene::physical(DRAG_THRESHOLD as i32, self.dpi) as u32
        {
            return None;
        }
        self.moved = true;
        self.hold_at = None;
        self.held = false;
        Some(POINT {
            x: self.foot_start.x + dx,
            y: self.foot_start.y + dy,
        })
    }
}

fn cursor_position() -> io::Result<POINT> {
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cursor)
}

fn window_dpi(hwnd: HWND) -> io::Result<u32> {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(dpi)
    }
}

fn character_size(pixels: Option<u32>, scale: f64) -> u32 {
    pixels.unwrap_or_else(|| (CHARACTER_BASE_PIXELS * scale).round().max(180.) as u32)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{character_size, Active, Frame};

    #[test]
    fn character_canvas_preserves_legacy_physical_dimensions() {
        assert_eq!(character_size(None, 0.15), 180);
        assert_eq!(character_size(None, 0.72), 439);
        assert_eq!(character_size(None, 1.4), 854);
        assert_eq!(character_size(Some(64), 0.72), 64);
    }

    fn active(started: Instant, first_pts: i64) -> Active {
        Active {
            id: 0,
            clip: None,
            speed_percent: 100,
            started,
            first_pts,
            origin_pts: first_pts,
            last_due: started,
            last_duration: Duration::ZERO,
            next: None,
            requested: false,
            ended: false,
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
    fn sustained_late_decoding_rebases_instead_of_starving() {
        let now = Instant::now();
        let mut active = active(now - Duration::from_millis(400), 0);
        let late = frame(200_000, 50);
        assert!(now.saturating_duration_since(active.due(&late)) >= late.duration);

        active.record(&late, now);

        assert_eq!(active.last_due, now);
        assert_eq!((active.started, active.first_pts), (now, 200_000));
        // The following frame waits its own 50 ms instead of inheriting the lag.
        assert_eq!(
            active.due(&frame(250_000, 50)),
            now + Duration::from_millis(50)
        );
    }

    #[test]
    fn speed_percent_scales_frame_deadlines() {
        let started = Instant::now();
        let mut active = active(started, 0);
        active.speed_percent = 200;
        assert_eq!(
            active.due(&frame(100_000, 50)),
            started + Duration::from_millis(50)
        );
        active.speed_percent = 50;
        assert_eq!(
            active.due(&frame(100_000, 50)),
            started + Duration::from_millis(200)
        );
    }

    #[test]
    fn late_rebase_boundary_follows_scaled_frame_duration() {
        let started = Instant::now();
        let late = frame(0, 100);

        let mut active = active(started, 0);
        active.speed_percent = 200;
        active.record(&late, started + Duration::from_millis(49));
        assert_eq!((active.started, active.first_pts), (started, 0));

        active.record(&late, started + Duration::from_millis(50));
        assert_eq!(
            (active.started, active.first_pts),
            (started + Duration::from_millis(50), 0)
        );
    }

    #[test]
    fn end_deadline_uses_scaled_last_duration() {
        let started = Instant::now();
        let mut active = active(started, 0);
        active.speed_percent = 200;
        active.record(&frame(0, 100), started);
        active.ended = true;
        assert_eq!(active.deadline(), Some(started + Duration::from_millis(50)));
    }

    #[test]
    fn on_time_frames_keep_their_original_deadline() {
        let started = Instant::now();
        let mut active = active(started, 0);
        let on_time = frame(100_000, 50);
        let due = active.due(&on_time);

        active.record(&on_time, due + Duration::from_millis(10));

        assert_eq!((active.started, active.first_pts), (started, 0));
        assert_eq!(active.last_due, due);
        assert_eq!(active.last_duration, Duration::from_millis(50));
    }
}

struct Pet {
    hwnd: HWND,
    tray: window::Tray,
    recycle: recycle::Receiver,
    worker: Worker,
    catalog: Catalog,
    actions: action_runtime::State,
    action_ui: action_ui::State,
    action_ipc: Option<action_ipc::Server>,
    manifest: PathBuf,
    fixed_pixels: Option<u32>,
    dpi: u32,
    foot: POINT,
    work_area: RECT,
    scene: Scene,
    media: media::Assets,
    displayed: Option<(Option<usize>, Frame)>,
    active: Option<Active>,
    pending: Option<(u64, Option<usize>)>,
    queued: Option<usize>,
    generation: u64,
    visible: bool,
    modes: desktop_modes::Modes,
    hotkeys: hotkeys::Hotkeys,
    hotkey_status: Option<String>,
    clipped_out: bool,
    startup_at: Option<Instant>,
    dirty: bool,
    store: Store,
    panel: Option<Panel>,
    file_picker: Option<file_picker::Picker>,
    profile_job: Option<profile_ui::Job>,
    profile_restored: bool,
    production: bool,
    system_status: Option<String>,
    controls: pet_controls::Controls,
    drop_count: u32,
    save_at: Option<Instant>,
    moving_left: bool,
    greeting: Option<Instant>,
    speech_at: Option<Instant>,
    pub(crate) dream_at: Option<Instant>,
    last_line: Option<Cow<'static, str>>,
    bubble: Option<Bubble>,
    bubble_origin: Option<(i32, i32)>,
    floating_speech: floating_speech::FloatingSpeech,
    focus_card: focus::FocusCard,
    press: Option<press::Animation>,
    drag: Option<Drag>,
    physics: physics::State,
    wander: wander::State,
    follow: follow::State,
    desktop: desktop::State,
    rest: idle::State,
}

impl Pet {
    fn prepare(&mut self, clip: Option<usize>) -> Result<()> {
        self.clear_successor();
        self.generation += 1;
        self.pending = Some((self.generation, clip));
        let source = clip.map(|index| self.catalog.actions[index].source.clone());
        self.worker
            .requests
            .send(Request::Prepare(self.generation, source, self.size()))?;
        Ok(())
    }

    fn select(&mut self, clip: usize) -> Result<()> {
        if !self.can_play_action() {
            return Ok(());
        }
        if let Some((_, prepared)) = self.pending {
            self.queued = (prepared != Some(clip)).then_some(clip);
        } else {
            self.prepare(Some(clip))?;
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        let now = Instant::now();
        self.reset_desktop_effects(now);
        self.reset_idle(now);
        self.clear_action_request();
        self.interrupt_sleep_action();
        self.cancel_wander();
        self.cancel_drag()?;
        self.settle_throw()?;
        self.visible = false;
        self.sync_recycle();
        self.displayed = None;
        self.dirty = true;
        self.active = None;
        self.pending = None;
        self.queued = None;
        self.bubble = None;
        self.bubble_origin = None;
        self.floating_speech.hide();
        self.media.avatar_showing = false;
        if let Some(load) = &mut self.media.avatar_load {
            load.reload_after_hide = true;
        }
        self.greeting = None;
        self.speech_at = None;
        self.dream_at = None;
        self.press = None;
        self.focus_card.destroy();
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.clipped_out = false;
        self.scene = Scene::default();
        self.controls = pet_controls::Controls::default();
        self.worker.requests.send(Request::Clear)?;
        eprintln!("hidden");
        Ok(())
    }

    fn show(&mut self) -> Result<()> {
        if self.visible {
            return Ok(());
        }
        self.visible = true;
        self.rest.next = None;
        self.sync_recycle();
        self.focus_prompt(Instant::now())?;
        if self.store.settings.speech_always_visible {
            self.greeting = Some(Instant::now());
        }
        if self.media.avatar_load.is_some() {
            return Ok(());
        }
        if let Some(path) = self.store.settings.avatar_path.clone() {
            return self.load_avatar(path, self.store.settings.avatar_import_mode, false, false);
        }
        self.select(self.catalog.idle)
    }

    fn request_next(&mut self, pixels: Vec<u8>) -> Result<()> {
        let canvas = self.size();
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        if self.pending.is_none()
            && self.media.avatar_load.is_none()
            && !active.requested
            && !active.ended
            && active.next.is_none()
        {
            self.worker
                .requests
                .send(Request::Next(active.id, canvas, pixels))?;
            active.requested = true;
        }
        Ok(())
    }

    fn prepared(
        &mut self,
        id: u64,
        clip: Option<usize>,
        result: Result<Frame, String>,
    ) -> Result<()> {
        self.pending = None;
        if let Some(queued) = self.queued.take() {
            return self.prepare(Some(queued));
        }
        let frame = match result {
            Ok(frame) => frame,
            Err(error) => {
                let Some(clip) = clip else {
                    return Err(error.into());
                };
                eprintln!("prepare {}: {error}", self.catalog.actions[clip].id);
                self.action_failed(clip, &error, true);
                self.sleep_clip_failed(clip);
                if self.active.as_ref().is_none_or(|active| active.ended) {
                    self.active = None;
                    return self.prepare((clip != self.catalog.idle).then_some(self.catalog.idle));
                }
                return self.request_next(Vec::new());
            }
        };
        self.present_media(id, clip, frame, clip.is_some())
    }

    fn present_media(
        &mut self,
        id: u64,
        clip: Option<usize>,
        frame: Frame,
        animated: bool,
    ) -> Result<()> {
        let first_display = self.displayed.is_none();
        let geometry_changed = self
            .displayed
            .as_ref()
            .is_some_and(|(old_clip, old_frame)| {
                *old_clip != clip || old_frame.canvas != frame.canvas
            });
        let (first_pts, last_duration) = (frame.pts, frame.duration);
        let total = frame.total;
        let speed_percent =
            clip.map_or(100, |clip| self.catalog.actions[clip].options.speed_percent);
        let recycled = self
            .displayed
            .replace((clip, frame))
            .map_or_else(Vec::new, |(_, frame)| frame.pixels);
        let start = Instant::now();
        if let Some(index) = clip {
            self.press_first_frame(index, start);
            if self.held_clip_active(index) {
                self.walk_frame(index, 0, total)?;
            }
        }
        if first_display || geometry_changed {
            self.reanchor_to_edge()?;
        }
        if geometry_changed {
            self.reset_desktop_effects(start);
        } else {
            self.refresh_peek_frame(start);
        }
        self.dirty = true;
        if let Some(panel) = &self.panel {
            panel.preview_frame_changed();
        }
        self.redraw(start)?;
        if first_display && !self.clipped_out {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            if let Some(started) = self.startup_at.take() {
                diagnostics::startup_completed(started.elapsed());
            }
        }

        if animated {
            self.worker.requests.send(Request::Accept(id))?;
            self.active = Some(Active {
                id,
                clip,
                speed_percent,
                started: start,
                first_pts,
                origin_pts: first_pts,
                last_due: start,
                last_duration,
                next: None,
                requested: false,
                ended: false,
            });
            if let Some(clip) = clip {
                eprintln!("playing {}", self.catalog.actions[clip].id);
                self.action_started(clip);
            }
            self.request_next(recycled)?;
        } else {
            self.active = None;
            self.worker.requests.send(Request::Clear)?;
            if !self.media.avatar_showing {
                eprintln!("showing static fallback");
            }
        }
        Ok(())
    }

    fn consume(&mut self) -> Result<()> {
        while let Ok(response) = self.worker.responses.try_recv() {
            match response {
                Response::Prepared(id, result) => {
                    if let Some((_, clip)) = self.pending.filter(|(expected, _)| id == *expected) {
                        self.prepared(id, clip, result)?;
                    } else {
                        self.store_predecoded(id, result);
                    }
                }
                Response::Avatar(id, result) => self.avatar_prepared(id, result)?,
                Response::Background(id, result) => self.background_prepared(id, result)?,
                Response::ImportedAction(result) => self.action_imported(result),
                Response::Thumbnail(path, result) => {
                    if let Some(panel) = &self.panel {
                        panel.store_library_thumbnail(&path, result);
                        self.refresh_library_selection();
                    }
                }
                Response::ActionPreview(id, result, total) => {
                    self.action_preview_finished(id, result, total)
                }
                Response::Preview(id, result) => {
                    if let Some(panel) = &self.panel {
                        self.dirty |= panel.preview_prepared(id, result);
                    }
                }
                Response::Next(id, result) => {
                    let Some(active) = &mut self.active else {
                        continue;
                    };
                    if id != active.id {
                        continue;
                    }
                    active.requested = false;
                    match result {
                        Ok(Some(frame)) => active.next = Some(frame),
                        Ok(None) => {
                            active.ended = true;
                            if let Some(clip) = active.clip {
                                self.predecode_next_action(clip)?;
                            }
                        }
                        Err(error) => {
                            let clip = active.clip;
                            if let Some(clip) = clip {
                                eprintln!("play {}: {error}", self.catalog.actions[clip].id);
                                self.action_failed(clip, &error, false);
                                self.sleep_clip_failed(clip);
                            } else {
                                self.set_media_status(format!("头像播放失败：{error}"));
                            }
                            self.active = None;
                            self.media.avatar_showing = false;
                            if self.pending.is_none() && self.media.avatar_load.is_none() {
                                self.prepare(
                                    (clip != Some(self.catalog.idle)).then_some(self.catalog.idle),
                                )?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn advance(&mut self, now: Instant) -> Result<()> {
        self.focus_tick(now)?;
        if let Some(panel) = &self.panel {
            panel.refresh_focus(&self.store.settings);
        }
        if self.greeting.is_some_and(|due| now >= due) {
            self.greeting = None;
            let priority = if self.store.settings.speech_always_visible {
                Priority::Click
            } else {
                Priority::Ambient
            };
            self.say("TB 姬已上线。", now, priority)?;
        }
        if !self.store.settings.speech_always_visible
            && !self.floating_speech.dragging()
            && self
                .bubble
                .as_ref()
                .is_some_and(|bubble| now >= bubble.timer)
        {
            if let Some(bubble) = self.bubble.take().filter(|b| b.priority != Priority::Dream) {
                self.last_line = Some(bubble.text);
            }
            self.dirty = true;
        }
        self.press_tick(now);
        self.physics_tick(now)?;
        self.idle_tick(now);
        self.action_tick(now)?;
        self.speech_tick(now)?;
        self.desktop_tick(now);
        self.wander_tick(now)?;
        self.sync_motion_action()?;
        self.follow_tick(now)?;

        let Some(active) = &mut self.active else {
            return Ok(());
        };
        let Some(due) = active.deadline() else {
            return Ok(());
        };
        if now < due {
            return Ok(());
        }
        if let Some(mut frame) = active.next.take() {
            active.record(&frame, now);
            let walk = active
                .clip
                .map(|i| (i, frame.pts.saturating_sub(active.origin_pts), frame.total));
            let (clip, current) = self.displayed.as_mut().unwrap();
            let default_source = clip.is_none() || *clip == Some(self.catalog.idle);
            std::mem::swap(current, &mut frame);
            if let Some((index, pts, total)) = walk {
                if self.held_clip_active(index) {
                    self.walk_frame(index, pts, total)?;
                }
            }
            let default_sleep_frame =
                default_source && self.rest.sleeping() && self.rest.frame.is_some();
            if !default_sleep_frame {
                self.refresh_peek_frame(now);
                self.dirty = true;
            }
            self.request_next(frame.pixels)?;
        } else if self.pending.is_none() && self.media.avatar_load.is_none() {
            if let Some(clip) = active.clip {
                self.finish_clip(clip)?;
            } else if let Some(path) = self.store.settings.avatar_path.clone() {
                self.load_avatar(path, self.store.settings.avatar_import_mode, false, false)?;
            }
        }
        Ok(())
    }

    fn mirrored(&self) -> bool {
        self.store.settings.mirrored ^ (self.store.settings.mirror_on_move && self.moving_left)
    }

    fn clip_mirrored(&self, clip: Option<usize>) -> bool {
        self.mirrored() && !clip.is_some_and(|index| self.catalog.actions[index].options.no_mirror)
    }

    fn changed(&mut self) {
        self.store.dirty = true;
        self.save_at = Some(Instant::now() + Duration::from_millis(350));
    }

    fn save(&mut self) -> Result<()> {
        if self.profile_job.as_ref().is_some_and(|job| job.committing) {
            return Ok(());
        }
        self.save_at = None;
        self.commit_follow_position();
        self.store.save()?;
        if self.media.take_cleanup_needed() {
            if let Err(error) = media::cleanup_imports(&self.store) {
                eprintln!("清理过期素材失败：{error}");
            }
        }
        Ok(())
    }

    fn show_settings(&mut self) -> Result<()> {
        if let Some(panel) = &self.panel {
            panel.bring_to_front();
        } else {
            self.panel = Some(Panel::open(
                self.hwnd,
                &self.store.settings,
                self.fixed_pixels.is_none(),
            )?);
            self.panel
                .as_ref()
                .unwrap()
                .refresh_focus(&self.store.settings);
        }
        self.refresh_media();
        self.refresh_system();
        self.dirty = true;
        Ok(())
    }

    fn save_and_close_settings(&mut self) {
        if self.close_blocked() {
            self.panel.as_ref().unwrap().show_close_blocked();
            return;
        }
        if !self.confirm_action_drafts() {
            return;
        }
        if let Err(error) = self.record_panel_bounds() {
            eprintln!("读取设置窗口位置失败：{error}");
        }
        match self.save() {
            Ok(()) => {
                self.panel = None;
                let _ = self.worker.requests.send(Request::ActionPreviewStop);
            }
            Err(error) => {
                let title = window::wide("无法保存 TB 姬设置");
                let detail = window::wide(&error.to_string());
                let owner = self.panel.as_ref().unwrap().hwnd;
                unsafe {
                    MessageBoxW(owner, detail.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
                }
            }
        }
    }

    fn record_panel_bounds(&mut self) -> io::Result<()> {
        if let Some(panel) = &self.panel {
            if panel.record_bounds(&mut self.store.settings)? {
                self.changed();
            }
        }
        Ok(())
    }

    fn refresh_system(&self) {
        if let Some(panel) = &self.panel {
            let status = self.system_status.as_deref().unwrap_or(if self.production {
                "由当前 Windows 用户的登录启动项管理。"
            } else {
                "此试用配置使用独立设置。登录启动在切换到正式配置后可用。"
            });
            panel.refresh_system(
                self.production && self.store.settings.launch_at_login,
                self.production,
                status,
            );
            panel.refresh_desktop_options(
                &self.store.settings,
                self.modes.quiet(),
                self.hotkey_status.as_deref(),
            );
            panel.set_profile_busy(self.profile_job.is_some());
        }
    }

    fn export_diagnostics(&mut self, path: &std::path::Path) {
        let export = || -> io::Result<()> {
            if path.try_exists()? {
                let output = path.canonicalize()?;
                for protected in [self.store.path().to_owned(), self.store.backup_path()] {
                    if protected.try_exists()? && output == protected.canonicalize()? {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "请选择不同于当前配置及其备份的路径",
                        ));
                    }
                }
            }
            diagnostics::export(path)
        };
        self.system_status = Some(match export() {
            Ok(()) => "已导出诊断报告。".into(),
            Err(error) => {
                diagnostics::note(Code::DiagnosticsExport);
                format!("无法导出诊断：{error}")
            }
        });
        self.refresh_system();
    }

    fn set_startup(&mut self, enabled: bool) {
        if self.production {
            let previous = self.store.settings.launch_at_login;
            let update = (|| -> Result<()> {
                startup::sync(enabled)?;
                self.store.settings.launch_at_login = enabled;
                self.changed();
                if let Err(save) = self.save() {
                    self.store.settings.launch_at_login = previous;
                    self.changed();
                    startup::sync(previous)
                        .map_err(|error| format!("{save}；恢复登录启动项失败：{error}"))?;
                    return Err(save);
                }
                Ok(())
            })();
            self.system_status = update.err().map(|error| {
                let message = format!("登录启动设置失败：{error}");
                eprintln!("{message}");
                message
            });
        }
        self.refresh_system();
    }

    fn set_field(&mut self, field: i32, value: isize) -> Result<()> {
        if self.profile_job.is_some() {
            return Ok(());
        }
        if field == panel::THEME {
            let studio = !self.store.settings.settings_studio;
            self.panel.as_ref().unwrap().set_theme(studio)?;
            self.store.settings.settings_studio = studio;
            self.changed();
            self.dirty = true;
            return Ok(());
        }
        if (panel::bindings::AMBIENT..panel::bindings::END).contains(&field) {
            if self.panel.as_ref().unwrap().binding_field(
                field,
                &mut self.store.settings,
                &self.catalog,
            ) {
                self.changed();
            }
            return Ok(());
        }
        if (panel::AUTO_PICK..=panel::AUTO_COOL).contains(&field)
            || matches!(field, panel::AUTO_PERIOD | panel::AUTO_FESTIVAL)
        {
            self.activity_field(field, value);
            return Ok(());
        }
        if (panel::AUTO_QUIET..=panel::AUTO_LIVELY).contains(&field) {
            self.store.settings.autonomy_enabled = field != panel::AUTO_QUIET;
            if field != panel::AUTO_QUIET {
                self.store.settings.autonomy_interval_seconds =
                    if field == panel::AUTO_NORMAL { 60 } else { 20 };
            }
            self.reset_autonomy();
            self.changed();
            let panel = self.panel.as_ref().unwrap();
            for key in [panel::AUTO_ENABLED, panel::AUTO_INTERVAL] {
                panel.refresh_field(&self.store.settings, self.fixed_pixels.is_none(), key);
            }
            return Ok(());
        }
        if action_ui::is_field(field) {
            return self.action_field(field);
        }
        if field == panel::LAUNCH_AT_LOGIN {
            self.set_startup(value != 0);
            return Ok(());
        }
        let picker = match field {
            panel::BACKUP_EXPORT => Some(file_picker::Operation::Profile { export: true }),
            panel::BACKUP_RESTORE => Some(file_picker::Operation::Profile { export: false }),
            panel::DIAGNOSTICS_EXPORT => Some(file_picker::Operation::Diagnostics),
            _ => None,
        };
        if let Some(operation) = picker {
            self.open_file_picker(operation);
            return Ok(());
        }
        if field == panel::QUIET {
            return self.toggle_quiet();
        }
        if let Some(slot) = panel::HOTKEY_FIELDS.iter().position(|&id| id == field) {
            let key = u8::try_from(value).expect("shortcut selection fits in a byte");
            self.hotkey_status = match self.hotkeys.set(slot, key) {
                Ok(()) => {
                    self.store.settings.hotkeys[slot] = key;
                    self.changed();
                    None
                }
                Err(error) => Some(format!("{}：{error}", hotkeys::LABELS[slot])),
            };
            self.refresh_system();
            return Ok(());
        }
        if matches!(
            field,
            panel::AVATAR_DIRECT
                ..=panel::BACKGROUND_RESET
                    | panel::FONT_OPEN
                    | panel::FONT_RESET
                    | panel::ACTION_IMPORT
        ) {
            self.cancel_wander();
            return self.media_field(field, value);
        }
        if (panel::WANDER_ENABLED..=panel::WANDER_PAUSE).contains(&field) {
            self.wander_field(field, value);
            return Ok(());
        }
        if matches!(field, panel::CUSTOM_LINES | panel::CLICK_LINES) {
            let panel = self.panel.as_mut().unwrap();
            let lines = panel.read_line_edit(field);
            let settings = &mut self.store.settings;
            let click = field == panel::CLICK_LINES;
            let (target, bindings) = if click {
                (
                    &mut settings.press_squash_lines,
                    &mut settings.click_actions,
                )
            } else {
                (&mut settings.custom_lines, &mut settings.ambient_actions)
            };
            if *target != lines {
                speech_lines::reconcile_bindings(
                    &lines,
                    click,
                    bindings,
                    &mut panel.paused_lines[usize::from(click)],
                );
                *target = lines;
                self.changed();
            }
            return Ok(());
        }
        if matches!(field, panel::SPEECH_BACKGROUND | panel::SPEECH_TEXT_COLOR) {
            return self.choose_bubble_color(field);
        }
        let enabled = value != 0;
        if self.physics.flying()
            && (matches!(field, panel::PIN | panel::SCALE)
                || enabled && matches!(field, panel::FOLLOW | panel::THROUGH)
                || field == panel::DRAG_THROW && !enabled)
        {
            self.settle_throw()?;
        }
        let settings = &mut self.store.settings;
        let mut preset_status = None;
        match field {
            panel::SCALE if self.fixed_pixels.is_none() && !settings.pet_size_locked => {
                settings.scale = value.clamp(15, 140) as f64 / 100.
            }
            panel::SQUASH => settings.squash_strength = value.clamp(0, 100) as f64,
            panel::OPACITY => settings.speech_opacity = value.clamp(35, 100) as f64 / 100.,
            panel::SPEECH_INTERVAL => settings.speech_interval_minutes = value.clamp(1, 120) as f64,
            panel::SPEECH_WIDTH if !settings.speech_size_locked => {
                settings.speech_width = value.clamp(40, 414) as f64
            }
            panel::SPEECH_HEIGHT if !settings.speech_size_locked => {
                settings.speech_height = value.clamp(28, 594) as f64
            }
            panel::SPEECH_X => settings.speech_text_x = value.clamp(-80, 160) as f64,
            panel::SPEECH_Y => settings.speech_text_y = value.clamp(-50, 200) as f64,
            panel::SPEECH_SIZE_LOCK => settings.speech_size_locked = enabled,
            panel::SPEECH_FOLLOW => self.set_speech_follow(enabled),
            panel::SPEECH_POSITION_LOCK => settings.speech_position_locked = enabled,
            panel::SPEECH_FONT if settings.speech_font_path.is_none() => {
                settings.speech_font_family = panel::SPEECH_FONTS[value as usize].0.into();
            }
            panel::SIZE_LOCK => settings.pet_size_locked = enabled,
            panel::PRESS_MODE => {
                use press_motion::Mode;
                settings.press_effect_mode = Mode::ALL.get(value as usize).copied();
                settings.press_squash_enabled =
                    matches!(settings.press_effect_mode, Some(Mode::Squash | Mode::Combo));
                settings.press_wobble_enabled =
                    matches!(settings.press_effect_mode, Some(Mode::Wobble | Mode::Combo));
            }
            panel::PRESS_HOLD => settings.press_squash_hold = enabled,
            panel::PRESS_RANDOM => settings.press_random_enabled = enabled,
            panel::PRESS_RANDOM_COUNT => settings.press_random_count_enabled = enabled,
            panel::PRESS_SQUASH_COUNT => {
                settings.press_squash_count =
                    value.clamp(1, config::PRESS_COUNT_MAX as isize) as f64
            }
            panel::PRESS_WOBBLE_COUNT => {
                settings.press_wobble_count =
                    value.clamp(1, config::PRESS_COUNT_MAX as isize) as f64
            }
            panel::PRESS_SQUASH_SPEED => {
                settings.press_squash_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::PRESS_WOBBLE_SPEED => {
                settings.press_wobble_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::PRESS_COMBO_SPEED => {
                settings.press_combo_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::MIRROR => settings.mirrored = enabled,
            panel::TURN => settings.mirror_on_move = enabled,
            panel::HIDE_GEAR => settings.settings_button_hidden = enabled,
            panel::SPEECH => settings.speech_enabled = enabled,
            panel::KEEP_SPEECH => settings.speech_always_visible = enabled,
            panel::SNAP => settings.edge_snap_enabled = enabled,
            panel::DRAG_ELASTIC => settings.drag_elastic = enabled,
            panel::DRAG_THROW => settings.drag_throw = enabled,
            panel::THROW_GRAVITY => settings.throw_gravity = enabled,
            panel::THROW_BOUNCE => settings.throw_bounce = enabled,
            panel::IMPACT_FEEDBACK => settings.impact_feedback = enabled,
            panel::SNAP_DISTANCE => settings.edge_snap_distance = value.clamp(0, 160) as f64,
            panel::RETURN_EDGE => settings.drag_return_to_edge_enabled = enabled,
            panel::PIN if !settings.follow_mouse => settings.bottom_pinned = enabled,
            panel::FOLLOW => {
                if enabled && settings.click_through {
                    window::set_click_through(self.hwnd, false)?;
                }
                settings.follow_mouse = enabled;
                if enabled {
                    settings.click_through = false;
                    settings.bottom_pinned = false;
                }
            }
            panel::FOLLOW_INTERVAL => {
                settings.follow_mouse_interval_ms = value.clamp(1, 100) as f64
            }
            panel::PEEK => settings.auto_peek_enabled = enabled,
            panel::PEEK_VISIBLE => settings.peek_visible_pixels = value.clamp(24, 180) as f64,
            panel::PEEK_TRIGGER => settings.peek_trigger_distance = value.clamp(8, 240) as f64,
            panel::PROXIMITY => settings.proximity_reaction_enabled = enabled,
            panel::PROXIMITY_RADIUS => {
                settings.proximity_reaction_distance = value.clamp(60, 480) as f64
            }
            panel::PROXIMITY_AMPLITUDE => {
                settings.proximity_reaction_amplitude = value.clamp(0, 500) as f64
            }
            panel::PROXIMITY_MODE => {
                settings.proximity_reaction_mode = proximity::Mode::from_index(value as usize)
            }
            panel::CLICK_MODE => {
                use config::ClickMode::*;
                settings.click_mode = [Random, Press, Mixed, Off, Together][value as usize];
            }
            panel::IDLE_INTERVAL => settings.idle_interval_seconds = value.clamp(30, 600) as f64,
            panel::IDLE_ACTIONS => settings.idle_actions_enabled = enabled,
            panel::VIDEO_WALK => settings.video_walk = enabled,
            panel::AUTO_ENABLED => settings.autonomy_enabled = enabled,
            panel::AUTO_INTERVAL => {
                settings.autonomy_interval_seconds = value.clamp(15, 600) as u16
            }
            panel::GROUP_FIRST..=panel::GROUP_LAST => {
                settings.category_weights[(field - panel::GROUP_FIRST) as usize] =
                    value.clamp(0, 100) as u16
            }
            panel::IDLE_ENABLED => settings.idle_state_enabled = enabled,
            panel::IDLE_DELAY => settings.idle_delay_seconds = value.clamp(30, 1800) as f64,
            panel::SLEEP_DELAY => settings.sleep_delay_seconds = value.clamp(60, 3600) as f64,
            panel::IDLE_SNAP => settings.idle_snap_enabled = enabled,
            panel::IDLE_WAKE => settings.idle_wake_on_input = enabled,
            panel::DREAM_TALK => settings.dream_talk = enabled,
            panel::RANDOM_SLEEP => settings.random_sleep = enabled,
            panel::FOCUS_ENABLED => self.set_focus_enabled(enabled)?,
            panel::FOCUS_NOTIFY => settings.focus_notify_windows = enabled,
            panel::FOCUS_MINUTES => settings.focus_duration_minutes = value.clamp(5, 180) as f64,
            panel::BREAK_MINUTES => settings.break_duration_minutes = value.clamp(1, 60) as f64,
            panel::FOCUS_PRESET => {
                let index = value as usize;
                if let Some(preset) = focus_presets::get(&settings.focus_presets, index) {
                    settings.focus_preset = index;
                    settings.focus_duration_minutes = preset.focus_minutes as f64;
                    settings.break_duration_minutes = preset.break_minutes as f64;
                }
            }
            panel::FOCUS_SAVE_PRESET => {
                let outcome = focus_presets::save(
                    &mut settings.focus_presets,
                    settings.focus_preset,
                    settings.focus_duration_minutes.round() as u64,
                    settings.break_duration_minutes.round() as u64,
                );
                settings.focus_preset = outcome.index();
                preset_status = Some(outcome.status());
            }
            panel::FOCUS_REMINDER => settings.focus_ending_reminder_enabled = enabled,
            panel::FOCUS_REMINDER_MINUTES => {
                settings.focus_ending_reminder_minutes = value.clamp(1, 15) as f64;
            }
            panel::RECYCLE_ENABLED => settings.recycle_drop_enabled = enabled,
            panel::RECYCLE_DIRECT => settings.recycle_drop_skip_confirmation = enabled,
            panel::THROUGH if !settings.follow_mouse => {
                window::set_click_through(self.hwnd, enabled)?;
                settings.click_through = enabled;
            }
            _ => return Ok(()),
        }
        if matches!(
            field,
            panel::RECYCLE_ENABLED | panel::THROUGH | panel::FOLLOW
        ) {
            self.sync_recycle();
        }
        if matches!(
            field,
            panel::PEEK
                | panel::SCALE
                | panel::PIN
                | panel::MIRROR
                | panel::TURN
                | panel::THROUGH
                | panel::FOLLOW
        ) {
            self.reset_desktop_effects(Instant::now());
        } else if matches!(
            field,
            panel::PROXIMITY
                | panel::PEEK_VISIBLE
                | panel::PEEK_TRIGGER
                | panel::PROXIMITY_RADIUS
                | panel::PROXIMITY_AMPLITUDE
                | panel::PROXIMITY_MODE
        ) {
            self.desktop.next = None;
        }
        if matches!(
            field,
            panel::IDLE_ENABLED..=panel::IDLE_WAKE | panel::FOLLOW
        ) {
            self.reset_idle(Instant::now());
        } else if matches!(field, panel::THROUGH | panel::IDLE_ACTIONS) {
            self.rest.next = None;
        }
        if enabled && matches!(field, panel::FOLLOW | panel::THROUGH) {
            self.press = None;
            self.cancel_drag()?;
        }
        if matches!(
            field,
            panel::FOLLOW | panel::PIN | panel::SNAP | panel::RETURN_EDGE
        ) && !self.store.settings.keeps_landed_edge()
        {
            self.store.settings.landed_edge = None;
        }
        if matches!(field, panel::SPEECH | panel::SPEECH_INTERVAL) {
            self.speech_at = None;
        }
        if enabled && field == panel::SPEECH_POSITION_LOCK {
            self.floating_speech.cancel_drag();
        }
        match field {
            panel::FOLLOW | panel::FOLLOW_INTERVAL => self.follow.next = None,
            panel::THROUGH | panel::VIDEO_WALK => self.cancel_wander(),
            panel::AUTO_ENABLED => self.reset_autonomy(),
            panel::MIRROR | panel::TURN => {
                self.cancel_wander();
                self.reanchor_to_edge()?;
            }
            panel::SCALE | panel::PIN => {
                self.cancel_wander();
                self.place_in_work_area()?;
                self.record_position();
            }
            panel::PRESS_MODE | panel::CLICK_MODE => self.press = None,
            panel::PRESS_HOLD if !enabled => {
                if let Some(drag) = &mut self.drag {
                    drag.hold_at = None;
                    drag.held = false;
                }
            }
            panel::KEEP_SPEECH if enabled && self.bubble.is_none() => {
                let line = self.last_line.take().unwrap_or(Cow::Borrowed("我在。"));
                self.say(line, Instant::now(), Priority::Click)?;
            }
            panel::OPACITY
            | panel::SPEECH_WIDTH
            | panel::SPEECH_HEIGHT
            | panel::SPEECH_X
            | panel::SPEECH_Y
            | panel::SPEECH_FONT => self.refresh_bubble()?,
            _ => {}
        }
        self.dirty = true;
        self.changed();
        if let Some(panel) = &self.panel {
            if matches!(field, panel::FOCUS_PRESET | panel::FOCUS_SAVE_PRESET) {
                panel.refresh_focus_presets(&self.store.settings, preset_status.unwrap_or(""));
            } else {
                panel.refresh_field(&self.store.settings, self.fixed_pixels.is_none(), field);
            }
        }
        Ok(())
    }

    fn record_position(&mut self) {
        let mut body = self.body(Some(self.catalog.idle), None);
        if let Some(edge) = self.placement_edge() {
            body = desktop::offset_rect(body, edge.offset(body, self.work_area));
        }
        self.store.settings.x = Some(body.left);
        self.store.settings.y = Some(body.top);
    }

    fn size(&self) -> u32 {
        character_size(self.fixed_pixels, self.store.settings.scale)
    }

    fn placement_edge(&self) -> Option<work_edge::Edge> {
        if self.store.settings.bottom_pinned {
            Some(work_edge::Edge::Bottom)
        } else {
            self.store.settings.landed_edge
        }
    }

    fn reanchor_to_edge(&mut self) -> Result<()> {
        if self.drag.is_none() && !self.physics.flying() && self.placement_edge().is_some() {
            self.place_in_work_area()?;
        }
        Ok(())
    }

    fn place_in_work_area(&mut self) -> Result<()> {
        let clip = self
            .displayed
            .as_ref()
            .map_or(Some(self.catalog.idle), |(clip, _)| *clip);
        let body = self.body(clip, None);
        let foot = match self.placement_edge() {
            Some(edge) => {
                let offset = edge.offset(body, self.work_area);
                POINT {
                    x: self.foot.x + offset.x,
                    y: self.foot.y + offset.y,
                }
            }
            None => scene::constrain_foot(self.foot, body, self.work_area),
        };
        self.move_to(foot)
    }

    fn wait_ms(&self) -> u32 {
        let frame = self
            .active
            .as_ref()
            .filter(|active| {
                !(active.ended && (self.pending.is_some() || self.media.avatar_load.is_some()))
            })
            .and_then(Active::deadline);
        let events = [
            frame,
            self.greeting,
            self.speech_at,
            self.dream_at,
            self.bubble
                .as_ref()
                .filter(|_| {
                    !self.store.settings.speech_always_visible && !self.floating_speech.dragging()
                })
                .map(|bubble| bubble.timer),
            self.press.as_ref().map(|press| press.next),
            self.drag.as_ref().and_then(|drag| drag.hold_at),
            self.physics.next,
            self.save_at
                .filter(|_| !self.profile_job.as_ref().is_some_and(|job| job.committing)),
            self.wander.next,
            self.follow.next,
            self.desktop.next,
            self.rest.next,
            self.rest.frame,
            self.recycle.next(),
            self.action_preview_deadline(),
        ];
        let now = Instant::now();
        let next = events
            .into_iter()
            .flatten()
            .map(|deadline| deadline.saturating_duration_since(now));
        let focus_display = self.panel.as_ref().is_some_and(Panel::showing_focus);
        next.chain(self.focus_wait(focus_display))
            .min()
            .map_or(u32::MAX, |remaining| {
                remaining
                    .as_micros()
                    .div_ceil(1000)
                    .min((u32::MAX - 1) as u128) as u32
            })
    }

    fn body(&self, clip: Option<usize>, press: Option<press_motion::Pose>) -> RECT {
        let mut size = self.size();
        let anchor = if let Some(index) = clip {
            let action = &self.catalog.actions[index];
            size = (size * u32::from(action.options.scale) + 50) / 100;
            action.anchor(size)
        } else {
            self.catalog.fallback.anchor(size)
        };
        scene::body_rect(
            self.foot,
            size as i32,
            anchor,
            self.clip_mirrored(clip),
            press,
        )
    }

    fn paint_body(
        &self,
        body: RECT,
        now: Instant,
        press: Option<press_motion::Pose>,
    ) -> (RECT, proximity::Reaction) {
        let offset = if self.desktop.peek.is_hidden() {
            self.desktop.peek.offset()
        } else {
            self.rest.offset(body, self.work_area)
        };
        let mut body = desktop::offset_rect(body, offset);
        let mut reaction = self.desktop.proximity.reaction();
        if let Some(press) = press {
            reaction.angle += press.angle;
            // Shift the rotation pivot up towards the hand during a swing.
            if self.physics.pose().is_some() {
                reaction.dx -= press.angle.sin() * f64::from(body.bottom - body.top) * 0.68;
            }
        } else if let Some(pose) = self.idle_pose(now) {
            body = idle::pose_rect(body, self.dpi, pose);
            reaction.angle += pose.angle;
        }
        (body, reaction)
    }

    fn bubble_rect(&self, body: RECT) -> RECT {
        let settings = &self.store.settings;
        let (width, height) = scene::bubble_size(settings, self.work_area);
        let (x, y) = if settings.speech_follow_pet {
            let Some([dx, dy]) = settings.speech_follow_offset else {
                return scene::bubble_rect(body, self.work_area, width, height, self.dpi);
            };
            (
                self.foot.x.saturating_add(scene::scaled(dx, self.dpi)),
                self.foot.y.saturating_add(scene::scaled(dy, self.dpi)),
            )
        } else {
            (settings.speech_x, settings.speech_y)
        };
        scene::clamp_bubble(x, y, self.work_area, width, height)
    }

    fn set_speech_follow(&mut self, enabled: bool) {
        if self.store.settings.speech_follow_pet == enabled {
            return;
        }
        let (x, y) = self.bubble_origin.unwrap_or_else(|| {
            let clip = self
                .displayed
                .as_ref()
                .map_or(Some(self.catalog.idle), |(clip, _)| *clip);
            let rect = self.bubble_rect(self.body(clip, None));
            (rect.left, rect.top)
        });
        let settings = &mut self.store.settings;
        settings.speech_follow_pet = enabled;
        if enabled {
            let dips = 96. / f64::from(self.dpi);
            settings.speech_follow_offset = Some([
                (f64::from(x) - f64::from(self.foot.x)) * dips,
                (f64::from(y) - f64::from(self.foot.y)) * dips,
            ]);
            self.floating_speech.cancel_drag();
        } else {
            (settings.speech_x, settings.speech_y) = (x, y);
            settings.speech_follow_offset = None;
        }
    }

    fn redraw(&mut self, now: Instant) -> Result<()> {
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        if let Some(panel) = &self.panel {
            panel.render_preview(self, now);
        }
        let Some((clip, frame)) = &self.displayed else {
            return Ok(());
        };
        let press = self.press_pose();
        let body = self.body(*clip, press);
        let mirror = self.clip_mirrored(*clip);
        let (body, reaction) = self.paint_body(body, now, press);
        let pivot = press.map(|_| self.foot);
        let peeking = self.desktop.peek.is_hidden();
        let clipped = peeking || self.rest.snapped();
        let settings = &self.store.settings;
        let bubble = self
            .bubble
            .as_ref()
            .filter(|_| !peeking)
            .map(|bubble| (self.bubble_rect(body), bubble));
        let auto_place = settings.speech_follow_pet && settings.speech_follow_offset.is_none();
        let decision = self.focus_pending();
        let detached = self.focus_card_detached();
        let painted = if decision || self.drop_count != 0 {
            reaction.raster_about(body, pivot).bounds
        } else {
            body
        };
        let controls = self.controls.overlays(
            body,
            painted,
            self.work_area,
            self.dpi,
            self.controls.hovered
                && !clipped
                && !settings.settings_button_hidden
                && !settings.follow_mouse
                && !settings.click_through,
            decision,
            self.drop_count,
        )?;
        let decision_rect = controls[1].map(|(rect, _)| rect);
        let recycle = self
            .recycle
            .overlay(painted, self.work_area, self.dpi, decision_rect)?;
        let card = controls[1];
        let overlays = [
            controls[0],
            controls[2],
            recycle,
            if detached { None } else { card },
        ];
        let composed = self.scene.compose_clipped(
            &frame.pixels,
            frame.canvas,
            body,
            mirror,
            bubble.filter(|_| auto_place),
            reaction,
            pivot,
            &overlays,
            if self.drop_count > 0 {
                scene::BodyTint::Drop
            } else {
                match settings.focus_session.state {
                    focus::Phase::Focusing => scene::BodyTint::Focus,
                    focus::Phase::Breaking => scene::BodyTint::Break,
                    _ => scene::BodyTint::None,
                }
            },
            clipped.then_some(self.work_area),
        )?;
        if let Some((rect, bitmap)) = composed {
            bitmap.present(self.hwnd, rect, POINT::default())?;
            if std::mem::take(&mut self.clipped_out) {
                unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            }
        } else if !std::mem::replace(&mut self.clipped_out, true) {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.focus_card
            .show(self.hwnd, if detached { card } else { None }, self.dpi)?;
        if let Some((rect, bubble)) = bubble.filter(|_| !auto_place) {
            self.floating_speech.show(
                self.hwnd,
                bubble,
                rect,
                settings.click_through || settings.speech_follow_pet,
            )?;
        } else {
            self.floating_speech.hide();
        }
        self.bubble_origin = bubble.map(|(rect, _)| (rect.left, rect.top));
        Ok(())
    }

    fn move_to(&mut self, foot: POINT) -> Result<()> {
        if (self.foot.x, self.foot.y) != (foot.x, foot.y) {
            if foot.x != self.foot.x && self.drag.is_some() {
                self.moving_left = foot.x < self.foot.x;
            }
            self.foot = foot;
            let area = window::work_area(foot)?;
            let resized = area.right - area.left != self.work_area.right - self.work_area.left
                || area.bottom - area.top != self.work_area.bottom - self.work_area.top;
            self.work_area = area;
            if resized {
                self.refresh_bubble()?;
            }
            self.dirty = true;
        }
        Ok(())
    }

    fn move_drag(&mut self, cursor: POINT) -> Result<()> {
        let Some(drag) = &mut self.drag else {
            return Ok(());
        };
        let held = drag.held;
        if let Some(foot) = drag.position(cursor) {
            let now = Instant::now();
            if self.store.settings.drag_throw {
                drag.samples.update(now, foot);
            }
            if self.store.settings.drag_elastic {
                self.physics.swing(foot.x - self.foot.x, self.size(), now);
            }
            self.move_to(foot)?;
            self.dirty |= held;
        }
        Ok(())
    }

    fn display_changed(&mut self) -> Result<()> {
        self.reset_desktop_effects(Instant::now());
        self.cancel_wander();
        self.rest.next = None;
        self.dpi = window_dpi(self.hwnd)?;
        self.work_area = window::work_area(self.foot)?;
        self.settle_throw()?;
        if self.drag.is_some() {
            self.move_drag(cursor_position()?)?;
        } else {
            self.place_in_work_area()?;
        }
        self.refresh_bubble()?;
        self.dirty = true;
        Ok(())
    }

    fn release(&mut self, cursor: POINT) -> Result<()> {
        if self.drag.is_some() && unsafe { GetCapture() } != self.hwnd {
            return self.cancel_drag();
        }
        self.move_drag(cursor)?;
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        window::set_drag_cursor(self.hwnd, false);
        unsafe {
            ReleaseCapture();
        }
        self.dirty |= drag.held;
        let now = Instant::now();
        self.wake_idle(now);
        if drag.moved || drag.caught {
            if drag.moved
                && self.store.settings.drag_throw
                && self
                    .physics
                    .launch(&drag.samples, now, self.foot, self.dpi, drag.origin_edge)
            {
                return Ok(());
            }
            self.finish_drag(drag.origin_edge)?;
            if drag.moved {
                self.say("新位置收到。", now, Priority::Drag)?;
            }
        } else {
            self.click_feedback(now)?;
        }
        Ok(())
    }

    fn click_feedback(&mut self, now: Instant) -> Result<()> {
        let line = speech_lines::choose(&self.store.settings.press_squash_lines, true, sample().0);
        let spoken = self.can_say(now, Priority::Click).then_some(line.as_ref());
        if !self.play_click_action(spoken)? && !self.sleep_video_on_screen() {
            self.start_press(now);
        }
        self.say(line, now, Priority::Click)
    }

    fn finish_drag(&mut self, origin_edge: work_edge::Edge) -> Result<()> {
        let clip = self.displayed.as_ref().unwrap().0;
        let body = self.body(clip, None);
        let settings = &self.store.settings;
        let (offset, edge) = if settings.drag_return_to_edge_enabled {
            (origin_edge.offset(body, self.work_area), Some(origin_edge))
        } else if settings.edge_snap_enabled {
            work_edge::Edge::snap(
                body,
                self.work_area,
                settings.edge_snap_distance.round() as i32,
            )
        } else {
            (POINT::default(), None)
        };
        self.move_to(POINT {
            x: self.foot.x + offset.x,
            y: self.foot.y + offset.y,
        })?;
        self.store.settings.bottom_pinned = false;
        self.store.settings.landed_edge = edge;
        self.record_position();
        self.changed();
        if let Some(panel) = &self.panel {
            panel.refresh(&self.store.settings, self.fixed_pixels.is_none());
        }
        Ok(())
    }

    fn cancel_drag(&mut self) -> Result<()> {
        let control_pressed = self.controls.pressed.take().is_some();
        let drag = self.drag.take();
        if (control_pressed || drag.is_some()) && unsafe { GetCapture() } == self.hwnd {
            unsafe { ReleaseCapture() };
        }
        if let Some(drag) = drag {
            window::set_drag_cursor(self.hwnd, false);
            self.dirty |= drag.held;
            if drag.moved || drag.caught {
                self.finish_drag(drag.origin_edge)?;
            }
        }
        Ok(())
    }

    fn command(&mut self, id: u32) -> Result<()> {
        match id {
            window::TOGGLE if self.visible => self.stop()?,
            window::TOGGLE => self.reveal()?,
            window::QUIET => self.toggle_quiet()?,
            window::RECOVER => self.recover_pet()?,
            window::CLICK_THROUGH => self.set_field(
                panel::THROUGH,
                isize::from(!self.store.settings.click_through),
            )?,
            window::MIRROR => {
                self.set_field(panel::MIRROR, isize::from(!self.store.settings.mirrored))?
            }
            window::SPEECH => self.set_field(
                panel::SPEECH,
                isize::from(!self.store.settings.speech_enabled),
            )?,
            window::SNAP => self.set_field(
                panel::SNAP,
                isize::from(!self.store.settings.edge_snap_enabled),
            )?,
            window::PIN => {
                self.set_field(panel::PIN, isize::from(!self.store.settings.bottom_pinned))?
            }
            window::WANDER => self.wander_field(
                panel::WANDER_ENABLED,
                isize::from(!self.store.settings.wander_enabled),
            ),
            window::FOLLOW => self.set_field(
                panel::FOLLOW,
                isize::from(!self.store.settings.follow_mouse),
            )?,
            window::PEEK => self.set_field(
                panel::PEEK,
                isize::from(!self.store.settings.auto_peek_enabled),
            )?,
            window::PROXIMITY => self.set_field(
                panel::PROXIMITY,
                isize::from(!self.store.settings.proximity_reaction_enabled),
            )?,
            window::NOTIFICATION_TEST => {
                let title = "TB 姬通知测试";
                let message = "如果你看到这条通知，Windows 通知显示正常。";
                // A failed toast must not end the event loop; report it through the
                // same bubble and console feedback the other notifications use.
                let feedback =
                    match self
                        .tray
                        .notify(window::NotificationIcon::Test, title, message)
                    {
                        Ok(()) => {
                            eprintln!("已向 Windows 提交通知：{title}");
                            "已提交测试通知，请查看 Windows 通知中心。"
                        }
                        Err(error) => {
                            eprintln!("测试通知发送失败：{error}");
                            "Windows 通知发送失败，请检查系统通知设置。"
                        }
                    };
                self.say(feedback, Instant::now(), speech::Priority::Notice)?;
            }
            window::SETTINGS => self.show_settings()?,
            window::SLEEP => self.toggle_sleep(Instant::now()),
            focus::START..=focus::STOP => self.focus_command(id)?,
            recycle::CANCEL | recycle::CONFIRM => {
                self.recycle_confirm(id == recycle::CONFIRM)?;
            }
            window::EXIT => unsafe {
                PostQuitMessage(0);
            },
            id if id >= window::ACTION_BASE => {
                let clip = (id - window::ACTION_BASE) as usize;
                if self.can_play_action()
                    && self
                        .catalog
                        .actions
                        .get(clip)
                        .is_some_and(motion::Action::listed)
                {
                    self.wake_idle(Instant::now());
                    self.interrupt_sleep_action();
                    self.request_action(clip)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn show_menu(&mut self, anchor: Option<POINT>) -> Result<()> {
        if self.desktop.peek.is_hidden() {
            self.reset_desktop_effects(Instant::now());
            self.redraw(Instant::now())?;
        }
        self.cancel_wander();
        self.focus_tick(Instant::now())?;
        let actions_enabled = self.can_play_action();
        let listed = self
            .catalog
            .actions
            .iter()
            .enumerate()
            .filter(|(index, action)| *index != self.catalog.idle && action.listed())
            .map(|(index, action)| (index, action.id.as_str(), action.label.as_str()));
        let favorites = &self.store.settings.action_library.favorites;
        let find_listed = |id: &str| listed.clone().find(|&(_, listed_id, _)| id == listed_id);
        let mut common: Vec<_> = favorites
            .iter()
            .map(String::as_str)
            .filter_map(find_listed)
            .take(4)
            .collect();
        if common.is_empty() {
            common.extend(
                ["wave", "eat_in", "blink_smile"]
                    .into_iter()
                    .filter_map(find_listed),
            );
        }
        let choice =
            |(index, _, label)| (window::ACTION_BASE + index as u32, label, actions_enabled);
        let grouped = listed.map(|row| (self.catalog.actions[row.0].options.category, choice(row)));
        let toggles = [
            self.store.settings.click_through,
            self.store.settings.mirrored,
            self.store.settings.speech_enabled,
            self.store.settings.edge_snap_enabled,
            self.store.settings.wander_enabled,
            self.store.settings.follow_mouse,
            self.store.settings.auto_peek_enabled,
            self.store.settings.proximity_reaction_enabled,
            self.store.settings.bottom_pinned,
        ];
        let settings = &self.store.settings;
        let mut focus = settings.focus_session.menu(settings.focus_timer_enabled);
        if self.visible && settings.idle_state_enabled && !settings.follow_mouse {
            let label = if self.rest.sleeping() {
                "叫醒"
            } else {
                "睡觉"
            };
            focus.push((window::SLEEP, label.into(), true));
        }
        let now = Instant::now();
        // The popup's timer must also end it at the one-time pre-end reminder: the
        // nested menu loop does not run `focus_tick`, so a popup left open until the
        // round ends would deliver only the expiry and skip that reminder.
        let focus_deadline = self.focus_wait(false).map(|wait| now + wait);
        let recycle_deadline = self.recycle.next().filter(|_| self.recycle.pending());
        let menu_deadline = focus_deadline.into_iter().chain(recycle_deadline).min();
        let id = window::menu(
            self.hwnd,
            anchor,
            self.visible,
            self.modes.quiet(),
            toggles,
            (common.iter().copied().map(choice), grouped),
            &focus,
            menu_deadline,
        )?;
        self.command(id)
    }

    fn mouse_point(&self, packed: isize) -> io::Result<POINT> {
        let mut point = POINT {
            x: packed as i16 as i32,
            y: (packed >> 16) as i16 as i32,
        };
        if unsafe { ClientToScreen(self.hwnd, &mut point) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(point)
    }

    fn hit_control(&self, packed: isize) -> io::Result<Option<u32>> {
        let point = self.mouse_point(packed)?;
        if let Some(command) = self.recycle.hit(point) {
            return Ok(Some(command));
        }
        Ok(self.controls.hit(point).filter(|&id| {
            if id == window::SETTINGS {
                !self.store.settings.settings_button_hidden
            } else {
                self.focus_pending()
            }
        }))
    }

    fn event(&mut self, message: &MSG) -> Result<()> {
        match message.message {
            video::FRAME_READY => self.consume()?,
            action_ipc::READY => self.receive_action_commands(),
            action_ui::PACK_READY => self.receive_action_pack(),
            file_picker::READY => self.receive_file_picker()?,
            // Wake the loop. Only the drain point below may commit a restore.
            profile_ui::READY => (),
            focus::CARD_ACTION if self.focus_card_detached() => {
                self.focus_command(message.wParam as u32)?;
            }
            window::SHOW_PET => self.reveal()?,
            recycle::CANCEL_REQUESTED => self.recycle_confirm(false)?,
            WM_HOTKEY if recycle::is_cancel_shortcut(message.wParam) => {
                self.recycle_confirm(false)?;
            }
            WM_HOTKEY => self.handle_hotkey(message.wParam)?,
            window::DISPLAY_CHANGED => self.display_changed()?,
            window::TRAY_RESTORE => {
                if let Err(error) = self.tray.restore() {
                    eprintln!("恢复托盘图标失败：{error}");
                }
            }
            panel::FIELD_CHANGED if self.panel.is_some() && self.file_picker.is_none() => {
                let field = message.wParam as i32;
                if !matches!(field, panel::ACTION_TRIGGER | panel::ACTION_NEXT) {
                    self.set_field(field, message.lParam)?;
                }
                if let Some(panel) = &self.panel {
                    if panel.showing_actions() {
                        panel.update_save_hint(&self.catalog);
                    }
                }
            }
            panel::DRAFT_CHANGED => {
                if let Some(panel) = self
                    .panel
                    .as_ref()
                    .filter(|p| p.hwnd as usize == message.wParam && p.showing_actions())
                {
                    panel.update_save_hint(&self.catalog);
                }
            }
            panel::FOCUS_ACTION if self.panel.is_some() => {
                self.focus_command(message.wParam as u32)?;
            }
            panel::BOUNDS_CHANGED
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hwnd as usize == message.wParam) =>
            {
                self.record_panel_bounds()?;
            }
            panel::CLOSE_REQUESTED
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hwnd as usize == message.wParam) =>
            {
                self.save_and_close_settings()
            }
            panel::PAGE_REQUESTED
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hwnd as usize == message.wParam) =>
            {
                let panel = self.panel.as_ref().unwrap();
                let requested = message.lParam as i32;
                let target = if matches!(
                    requested,
                    panel::grid::CHOOSE_CLICK | panel::grid::CHOOSE_IDLE
                ) {
                    panel.reset_grid();
                    panel::grid::PAGE
                } else {
                    requested
                };
                let action_page_changed = panel.select_page(target)?;
                panel.refresh_focus(&self.store.settings);
                if action_page_changed {
                    self.action_field(panel::ACTION_PAGE)?;
                    self.panel.as_ref().unwrap().update_save_hint(&self.catalog);
                } else if matches!(
                    target,
                    panel::grid::INTERACT
                        | panel::grid::PAGE
                        | panel::gallery::PAGE
                        | panel::AUTO_PAGE
                        | panel::bindings::PAGE
                ) {
                    self.refresh_actions(None);
                }
                if target == panel::grid::PAGE {
                    self.panel.as_ref().unwrap().focus_column(requested);
                }
                self.dirty = true;
            }
            panel::LAYOUT_CHANGED
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hwnd as usize == message.wParam) =>
            {
                self.panel.as_ref().unwrap().layout()?;
                self.dirty = true;
            }
            window::TRAY_EVENT if message.wParam as u32 == WM_LBUTTONUP => {
                self.command(window::TOGGLE)?
            }
            window::TRAY_EVENT if message.wParam as u32 == WM_CONTEXTMENU => {
                self.show_menu(Some(window::tray_anchor(message.lParam)))?
            }
            WM_RBUTTONUP => {
                if !self.rest.sleeping() {
                    self.wake_idle(Instant::now());
                }
                self.show_menu(None)?;
            }
            WM_MBUTTONUP => self.command(window::TOGGLE)?,
            WM_KEYDOWN if message.wParam == b'W' as usize => {
                if let Some(clip) = self
                    .catalog
                    .actions
                    .iter()
                    .position(|action| action.id == "wave" && action.enabled())
                {
                    self.wake_idle(Instant::now());
                    if self.can_play_action() {
                        self.interrupt_sleep_action();
                        self.request_action(clip)?;
                    }
                }
            }
            WM_KEYDOWN if message.wParam == b'H' as usize => self.command(window::TOGGLE)?,
            WM_KEYDOWN
                if self.recycle.pending()
                    && matches!(message.wParam as u16, VK_ESCAPE | VK_RETURN) =>
            {
                self.recycle_confirm(false)?;
            }
            WM_LBUTTONDOWN if self.drag.is_none() => {
                if self.desktop.peek.is_hidden() {
                    let now = Instant::now();
                    self.reset_desktop_effects(now);
                    self.wake_idle(now);
                    return Ok(());
                }
                if self.controls.pressed.is_some() {
                    return Ok(());
                }
                if let Some(command) = self.hit_control(message.lParam)? {
                    self.controls.pressed = Some(command);
                    unsafe { SetCapture(self.hwnd) };
                    return Ok(());
                }
                if self.store.settings.follow_mouse || self.store.settings.click_through {
                    return Ok(());
                }
                if let Some(clip) = self.displayed.as_ref().map(|(clip, _)| *clip) {
                    let cursor = self.mouse_point(message.lParam)?;
                    let now = Instant::now();
                    let press = self.press_pose();
                    let (body, reaction) = self.paint_body(self.body(clip, press), now, press);
                    let hit = reaction.raster_about(body, press.map(|_| self.foot)).bounds;
                    if scene::contains(hit, cursor) {
                        self.wake_idle(now);
                        self.cancel_wander();
                        self.interrupt_ambient()?;
                        self.reset_desktop_effects(now);
                        self.press = None;
                        self.dirty = true;
                        let caught = self.physics.catch();
                        let origin =
                            caught.or_else(|| self.placement_edge()).unwrap_or_else(|| {
                                work_edge::Edge::nearest(self.body(clip, None), self.work_area)
                            });
                        let settings = &self.store.settings;
                        let hold_at = (settings.click_mode != config::ClickMode::Off
                            && settings.press_squash_hold
                            && settings.squash_strength > 0.)
                            .then_some(now + press::HOLD_DELAY);
                        self.drag = Some(Drag::start(
                            self.hwnd,
                            cursor,
                            self.foot,
                            self.dpi,
                            origin,
                            hold_at,
                            caught.is_some(),
                        ));
                        window::set_drag_cursor(self.hwnd, true);
                    }
                }
            }
            WM_MOUSEMOVE => {
                if !self.controls.hovered && self.drag.is_none() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut track) } == 0 {
                        return Err(io::Error::last_os_error().into());
                    }
                    self.controls.hovered = true;
                    self.dirty = true;
                }
                if self.drag.is_some() {
                    self.move_drag(self.mouse_point(message.lParam)?)?;
                }
            }
            WM_MOUSELEAVE => {
                self.dirty |= std::mem::take(&mut self.controls.hovered);
            }
            WM_LBUTTONUP => {
                if let Some(command) = self.controls.pressed.take() {
                    if unsafe { GetCapture() } == self.hwnd {
                        unsafe { ReleaseCapture() };
                        if self.hit_control(message.lParam)? == Some(command) {
                            self.wake_idle(Instant::now());
                            self.command(command)?;
                        }
                    }
                    return Ok(());
                }
                if self.store.settings.follow_mouse && !self.focus_pending() {
                    self.click_feedback(Instant::now())?;
                } else {
                    self.release(self.mouse_point(message.lParam)?)?;
                }
            }
            window::CAPTURE_LOST if message.wParam != 0 || unsafe { GetCapture() } != self.hwnd => {
                self.cancel_drag()?
            }
            _ => unsafe {
                TranslateMessage(message);
                DispatchMessageW(message);
            },
        }
        Ok(())
    }

    fn run(&mut self, wake: HANDLE) -> Result<()> {
        self.cancel_disabled_focus()?;
        if let Some(path) = self.store.settings.speech_background_image.clone() {
            self.load_background(path, false)?;
        }
        self.restore_font();
        self.show()?;
        if self.greeting.is_none() {
            self.greeting = Some(Instant::now() + Duration::from_millis(800));
        }
        loop {
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                if message.message == WM_QUIT {
                    if self.profile_job.as_ref().is_some_and(|job| job.committing) {
                        continue;
                    }
                    if self.panel.is_some() && !self.confirm_action_drafts() {
                        continue;
                    }
                    self.cancel_wander();
                    self.settle_throw()?;
                    self.record_panel_bounds()?;
                    return self.save();
                }
                if message.hwnd == self.hwnd {
                    self.event(&message)?;
                } else if self.floating_speech.owns(message.hwnd) {
                    if let Some(bubble) = &self.bubble {
                        if self.floating_speech.input(
                            &message,
                            bubble,
                            &mut self.store.settings,
                            self.work_area,
                        )? {
                            self.dirty = true;
                            self.changed();
                        }
                    }
                } else if !self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.handles_keyboard(&message))
                {
                    unsafe {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
            self.handle_recycle()?;
            self.refresh_drop_feedback();
            // A Win32 menu can dispatch frame notifications in its own message loop.
            self.consume()?;
            self.receive_action_commands();
            self.receive_action_pack();
            self.receive_file_picker()?;
            self.receive_profile_job();
            // The restored file is authoritative. Never flush the previous session again.
            if self.profile_restored {
                return Ok(());
            }
            self.leave_action_preview();
            let now = Instant::now();
            if self.save_at.is_some_and(|due| now >= due) {
                if let Err(error) = self.save() {
                    diagnostics::note(Code::SettingsWrite);
                    eprintln!("保存设置失败：{error}");
                }
            }
            self.advance(now)?;
            if !self.dirty
                && self
                    .action_preview_deadline()
                    .is_some_and(|deadline| now >= deadline)
            {
                if let Some(panel) = &self.panel {
                    panel.render_preview(self, now);
                }
            }
            self.redraw(now)?;
            if let Some(panel) = &self.panel {
                panel.schedule_thumbnails(&self.worker);
            }
            let wait = unsafe {
                MsgWaitForMultipleObjectsEx(
                    1,
                    &wake,
                    self.wait_ms(),
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if wait == WAIT_OBJECT_0 {
                self.reset_desktop_effects(Instant::now());
                self.reveal()?;
                if let Some(panel) = &self.panel {
                    panel.bring_to_front();
                } else {
                    unsafe { SetForegroundWindow(self.hwnd) };
                }
            }
            if wait == WAIT_FAILED {
                return Err(io::Error::last_os_error().into());
            }
        }
    }
}

fn run(options: Options, started: Instant, startup_stage: &mut Option<Code>) -> Result<()> {
    if options.action_command.is_none() && options.rollback.is_none() {
        *startup_stage = Some(Code::SettingsPath);
    }
    let path = config::settings_path(options.settings, options.production)?;
    if let Some(command) = options.action_command {
        let response = action_ipc::call(&path, command)?;
        return action_ipc::write_stdout(&response);
    }
    if startup_stage.is_some() {
        *startup_stage = Some(Code::Instance);
    }
    let Some(instance) = instance::Instance::start(options.production, options.rollback.is_none())?
    else {
        return Ok(());
    };
    if let Some(legacy) = options.rollback {
        let executable = std::path::absolute(legacy)?;
        if !executable.is_file()
            || std::fs::canonicalize(&executable)? == std::fs::canonicalize(env::current_exe()?)?
        {
            return Err("--rollback 需要指定旧版 TB 姬 EXE".into());
        }
        let archive = migration::rollback(
            &path,
            |enabled| startup::sync_legacy(enabled, &executable),
            window::remove_production_notification_shortcut,
        )?;
        show_status(
            &format!("已恢复旧版配置。回退记录：{}", archive.display()),
            MB_ICONINFORMATION,
        );
        return Ok(());
    }
    diagnostics::init(&path);
    *startup_stage = Some(Code::CatalogOpen);
    let mut catalog = Catalog::load(&options.manifest)?;
    let action_profile = options.action_server.then(|| path.clone());
    if options.production {
        *startup_stage = Some(Code::Migration);
        migration::capture(&path)?;
    }
    let notification_settings = path.clone();
    *startup_stage = Some(Code::SettingsOpen);
    let mut store = Store::open(path, options.import_settings)?;
    if let Err(error) = media::cleanup_profile_staging(&mut store) {
        diagnostics::note(Code::MediaCleanup);
        return Err(format!("清理未完成的配置恢复失败：{error}").into());
    }
    if let Err(error) = media::cleanup_imports(&store) {
        diagnostics::note(Code::MediaCleanup);
        eprintln!("清理过期素材失败：{error}");
    }
    let mut action_error = catalog
        .load_builtin_options(&store.settings.builtin_actions)
        .err()
        .map(|error| {
            diagnostics::note(Code::BuiltinActions);
            let status = format!("读取内置动作设置失败：{error}");
            eprintln!("{status}");
            status
        });
    if let Err(error) = catalog.load_imported(&store.action_dir()).and_then(|()| {
        catalog.reconcile_bundled_sleep(&store.settings.builtin_actions)?;
        Ok(())
    }) {
        diagnostics::note(Code::ImportedActions);
        let status = format!("读取已导入动作失败：{error}");
        eprintln!("{status}");
        action_error.get_or_insert(status);
    }
    let mut system_status = store.recovered_from.as_ref().map(|path| {
        diagnostics::note(Code::SettingsRestored);
        let message = format!("已从备份恢复设置：{}", path.display());
        show_status(&message, MB_ICONWARNING);
        message
    });
    if options.production {
        let removed = migration::clear_missing_assets(&mut store.settings)?;
        if !removed.is_empty() {
            store.dirty = true;
            store.save()?;
            let assets = removed
                .iter()
                .map(|(label, path)| format!("{label} {}", path.display()))
                .collect::<Vec<_>>()
                .join("、");
            let message = format!("以下旧版素材已不存在，配置中已清除：{assets}");
            show_status(&message, MB_ICONWARNING);
            system_status = Some(message);
        }
        if let Err(error) = startup::sync(store.settings.launch_at_login) {
            let message = format!("无法同步登录启动项：{error}");
            show_status(&message, MB_ICONWARNING);
            system_status = Some(message);
        }
    }
    *startup_stage = Some(Code::WindowCreate);
    if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let canvas = character_size(options.size, store.settings.scale);
    let hwnd = window::create(canvas)?;
    let dpi = window_dpi(hwnd)?;
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let anchor = catalog.actions[catalog.idle].source.anchor(canvas);
    let center = POINT {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    };
    let foot = POINT {
        x: store.settings.x.unwrap_or(center.x - canvas as i32 / 2)
            + if store.settings.mirrored {
                canvas as i32 - anchor.x
            } else {
                anchor.x
            },
        y: store.settings.y.unwrap_or(center.y - canvas as i32 / 2) + anchor.y,
    };
    *startup_stage = Some(Code::WorkArea);
    let work_area = window::work_area(foot)?;
    *startup_stage = Some(Code::DecoderStart);
    let worker = Worker::start(hwnd as usize, catalog.fallback.clone())?;
    *startup_stage = Some(Code::RecycleRegister);
    let recycle = recycle::Receiver::register(hwnd)?;
    let tray = window::Tray::add(hwnd, options.production, notification_settings);
    let mut pet = Pet {
        hwnd,
        tray,
        recycle,
        worker,
        catalog,
        actions: action_runtime::State::default(),
        action_ui: action_ui::State::default(),
        action_ipc: None,
        fixed_pixels: options.size,
        dpi,
        foot,
        work_area,
        manifest: options.manifest.clone(),
        scene: Scene::default(),
        displayed: None,
        startup_at: Some(started),
        media: media::Assets::default(),
        active: None,
        pending: None,
        queued: None,
        generation: 0,
        visible: false,
        modes: desktop_modes::Modes::default(),
        hotkeys: hotkeys::Hotkeys::new(hwnd),
        hotkey_status: None,
        clipped_out: false,
        dirty: false,
        store,
        panel: None,
        file_picker: None,
        profile_job: None,
        profile_restored: false,
        production: options.production,
        system_status,
        controls: pet_controls::Controls::default(),
        drop_count: 0,
        save_at: None,
        moving_left: false,
        greeting: None,
        speech_at: None,
        dream_at: None,
        last_line: None,
        bubble: None,
        bubble_origin: None,
        floating_speech: floating_speech::FloatingSpeech::default(),
        focus_card: focus::FocusCard::default(),
        press: None,
        drag: None,
        physics: physics::State::default(),
        wander: wander::State::default(),
        follow: follow::State::default(),
        desktop: desktop::State::default(),
        rest: idle::State::default(),
    };
    let mut conflicts = Vec::new();
    for (slot, key) in pet.store.settings.hotkeys.into_iter().enumerate() {
        if let Err(error) = pet.hotkeys.set(slot, key) {
            conflicts.push(format!("{}：{error}", hotkeys::LABELS[slot]));
        }
    }
    if !conflicts.is_empty() {
        pet.hotkey_status = Some(conflicts.join("；"));
    }
    if let Some(profile) = action_profile {
        *startup_stage = Some(Code::ActionIpcStart);
        pet.action_ipc = Some(action_ipc::Server::start(&profile, hwnd)?);
    }
    if let Some(status) = action_error {
        pet.set_media_status(status);
    }
    let settings = &pet.store.settings;
    if settings.keeps_landed_edge()
        && settings.landed_edge.is_none()
        && settings.x.is_some()
        && settings.y.is_some()
    {
        let body = pet.body(Some(pet.catalog.idle), None);
        pet.store.settings.landed_edge = work_edge::Edge::flush(body, pet.work_area);
    }
    *startup_stage = Some(Code::WindowCreate);
    pet.place_in_work_area()?;
    if pet.store.settings.click_through {
        window::set_click_through(hwnd, true)?;
    }
    let result = pet.run(instance.wake());
    let restart = pet.profile_restored.then(|| pet.store.path().to_owned());
    drop(pet);
    unsafe {
        DestroyWindow(hwnd);
    }
    if let Some(path) = restart {
        drop(instance);
        let mut app = std::process::Command::new(env::current_exe()?);
        app.arg("--manifest").arg(options.manifest);
        if options.production {
            app.arg("--production");
        } else {
            app.arg("--settings").arg(path);
        }
        if let Some(size) = options.size {
            app.arg("--size").arg(size.to_string());
        }
        if options.action_server {
            app.arg("--action-server");
        }
        app.spawn()?;
    }
    result
}

fn show_status(message: &str, icon: MESSAGEBOX_STYLE) {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{GetStdHandle, STD_ERROR_HANDLE},
    };
    let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if stderr.is_null() || stderr == INVALID_HANDLE_VALUE {
        let text = window::wide(message);
        let title = window::wide(window::TITLE);
        unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | icon) };
    } else {
        eprintln!("TB Ji native: {message}");
    }
}

fn main() {
    let started = Instant::now();
    let mut startup_stage = None;
    let result = Options::parse(env::args_os().skip(1))
        .and_then(|options| run(options, started, &mut startup_stage));
    if let Err(error) = result {
        if let Some(stage) = startup_stage.filter(|_| diagnostics::startup_pending()) {
            if let Err(write_error) = diagnostics::persist_startup_failure(stage, started.elapsed())
            {
                eprintln!("无法记录启动诊断：{write_error}");
            }
        }
        show_status(&error.to_string(), MB_ICONERROR);
        std::process::exit(1);
    }
}
