use std::{
    io, ptr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
        WindowsAndMessaging::*,
    },
};

use crate::{
    pet_controls, scene,
    window::{self, Bitmap, NotificationIcon},
    Pet, Result,
};

pub const START: u32 = 20;
pub const PAUSE: u32 = 21;
pub const RESUME: u32 = 22;
pub const BREAK: u32 = 23;
pub const SNOOZE: u32 = 24;
pub const SKIP: u32 = 25;
pub const STOP: u32 = 26;
const STATUS: u32 = 27;
pub(super) const DECISION_ACTIONS: &[(u32, &str)] = &[
    (BREAK, "开始休息"),
    (SNOOZE, "再专注 5 分钟"),
    (SKIP, "跳过休息"),
];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Focusing,
    Paused,
    Decision,
    Breaking,
    #[default]
    #[serde(other)]
    Idle,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedSession {
    state: Phase,
    end_at: Option<f64>,
    remaining_seconds: f64,
    /// Original length of the round in seconds. Records written before this
    /// field existed carry no duration, so their reminder is never skipped.
    round_seconds: Option<f64>,
    reminded: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "SavedSession", rename_all = "camelCase")]
pub struct Session {
    pub state: Phase,
    end_at: Option<u64>,
    #[serde(
        rename = "remainingSeconds",
        serialize_with = "serialize_remaining_seconds"
    )]
    remaining_ms: u64,
    /// Length of the round as scheduled, in seconds. Kept across pause/resume
    /// so a passing reminder threshold is not mistaken for a short round.
    /// `None` for rounds restored from records saved before it was persisted.
    round_seconds: Option<u64>,
    /// Whether this round already showed its one-time pre-end reminder. Kept
    /// across pause/resume so a resumed round never repeats it.
    reminded: bool,
}

fn serialize_remaining_seconds<S: serde::Serializer>(
    ms: &u64,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_f64(*ms as f64 / 1_000.)
}

impl From<SavedSession> for Session {
    fn from(saved: SavedSession) -> Self {
        let remaining_ms = (saved.remaining_seconds.clamp(0., 10_800.) * 1_000.).round() as u64;
        let round_seconds = saved
            .round_seconds
            .map(|seconds| seconds.clamp(0., 10_800.).round() as u64);
        match saved.state {
            Phase::Focusing | Phase::Breaking => {
                let Some(end_at) = saved.end_at.filter(|end| *end > 0.) else {
                    return Self::default();
                };
                let end_at = end_at.round() as u64;
                let end_at = if end_at < 100_000_000_000 {
                    end_at * 1_000
                } else {
                    end_at
                };
                Self {
                    state: saved.state,
                    end_at: Some(end_at),
                    remaining_ms,
                    round_seconds,
                    reminded: saved.state == Phase::Focusing && saved.reminded,
                }
            }
            Phase::Paused => Self {
                state: Phase::Paused,
                end_at: None,
                remaining_ms,
                round_seconds,
                reminded: saved.reminded,
            },
            Phase::Decision => Self {
                state: Phase::Decision,
                ..Self::default()
            },
            Phase::Idle => Self::default(),
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("Windows clock predates Unix epoch")
        .as_millis() as u64
}

/// Seconds before the focus deadline the one-time lightweight reminder appears.
fn reminder_lead(settings: &crate::config::Settings) -> u64 {
    let minutes = settings.focus_ending_reminder_minutes.round().max(0.) as u64;
    minutes * 60
}

impl Session {
    fn timed(state: Phase, now: u64, seconds: u64) -> Self {
        Self {
            state,
            end_at: Some(now + seconds * 1_000),
            remaining_ms: seconds * 1_000,
            round_seconds: Some(seconds),
            reminded: false,
        }
    }

    fn wait_at(&self, now: u64, update_display: bool) -> Option<Duration> {
        self.end_at.map(|end| {
            let remaining = end.saturating_sub(now);
            if update_display && remaining > 0 {
                Duration::from_millis((remaining - 1) % 1_000 + 1)
            } else {
                Duration::from_millis(remaining)
            }
        })
    }

    fn remaining_ms(&self, now: u64) -> u64 {
        self.end_at
            .map_or(self.remaining_ms, |end| end.saturating_sub(now))
    }

    pub(super) fn remaining(&self, now: u64) -> u64 {
        self.remaining_ms(now).div_ceil(1_000)
    }

    /// When the one-time pre-end reminder is due, or `None` while the setting
    /// is off, the round is paused, the reminder already fired this round, or
    /// the configured lead does not fit inside the round as originally
    /// scheduled. The original length is used rather than the time left so a
    /// reminder threshold crossed by a pause/resume is still delivered.
    fn reminder_at(&self, enabled: bool, lead_seconds: u64) -> Option<u64> {
        let end = self.end_at?;
        let fits_round = match self.round_seconds {
            Some(round) => lead_seconds < round,
            None => true,
        };
        let due = self.state == Phase::Focusing
            && enabled
            && !self.reminded
            && lead_seconds > 0
            && fits_round;
        due.then(|| end.saturating_sub(lead_seconds * 1_000))
    }

    fn reminder_due(&self, now: u64, enabled: bool, lead_seconds: u64) -> Option<Self> {
        let end = self.end_at?;
        let at = self.reminder_at(enabled, lead_seconds)?;
        (now < end && now >= at).then(|| Self {
            reminded: true,
            ..*self
        })
    }

    fn reminder_wait(&self, now: u64, enabled: bool, lead_seconds: u64) -> Option<Duration> {
        let end = self.end_at?;
        let at = self.reminder_at(enabled, lead_seconds)?;
        (now < end).then(|| Duration::from_millis(at.saturating_sub(now)))
    }

    /// The earlier of the round end and its one-time pre-end reminder. The event
    /// loop and the popup menu share this so neither can schedule only the end.
    fn next_wait(
        &self,
        now: u64,
        update_display: bool,
        enabled: bool,
        lead_seconds: u64,
    ) -> Option<Duration> {
        self.wait_at(now, update_display)
            .into_iter()
            .chain(self.reminder_wait(now, enabled, lead_seconds))
            .min()
    }

    fn expired(&self, now: u64) -> Option<Self> {
        if self.end_at.is_some_and(|end| now >= end) {
            let state = if self.state == Phase::Focusing {
                Phase::Decision
            } else {
                Phase::Idle
            };
            Some(Self {
                state,
                ..Self::default()
            })
        } else {
            None
        }
    }

    fn cancel(self) -> Option<Self> {
        (self.state != Phase::Idle).then(Self::default)
    }

    fn apply(
        self,
        command: u32,
        now: u64,
        enabled: bool,
        focus_minutes: u64,
        break_minutes: u64,
    ) -> Option<Self> {
        Some(match (self.state, command) {
            (Phase::Idle, START) if enabled => {
                Self::timed(Phase::Focusing, now, focus_minutes * 60)
            }
            (Phase::Focusing, PAUSE) => Self {
                state: Phase::Paused,
                end_at: None,
                remaining_ms: self.remaining_ms(now),
                round_seconds: self.round_seconds,
                reminded: self.reminded,
            },
            (Phase::Paused, RESUME) => Self {
                state: Phase::Focusing,
                end_at: Some(now + self.remaining_ms),
                remaining_ms: self.remaining_ms,
                round_seconds: self.round_seconds,
                reminded: self.reminded,
            },
            (Phase::Decision, BREAK) => Self::timed(Phase::Breaking, now, break_minutes * 60),
            (Phase::Decision, SNOOZE) => Self::timed(Phase::Focusing, now, 300),
            (Phase::Decision, SKIP) | (Phase::Focusing | Phase::Paused | Phase::Breaking, STOP) => {
                Self::default()
            }
            _ => return None,
        })
    }

    pub fn menu(self, enabled: bool) -> Vec<(u32, String, bool)> {
        let (status, actions) = self.display(enabled, now_ms());
        let status = (self.state != Phase::Idle).then_some((STATUS, status, false));
        status
            .into_iter()
            .chain(actions.iter().map(|&(id, label)| (id, label.into(), true)))
            .collect()
    }

    pub(super) fn display(
        self,
        enabled: bool,
        now: u64,
    ) -> (String, &'static [(u32, &'static str)]) {
        let remaining = self.remaining(now);
        let time = format!("{:02}:{:02}", remaining / 60, remaining % 60);
        match self.state {
            Phase::Idle if enabled => ("未开始".into(), &[(START, "开始专注")]),
            Phase::Idle => ("专注计时已关闭".into(), &[]),
            Phase::Focusing => (
                format!("专注剩余 {time}"),
                &[(PAUSE, "暂停专注"), (STOP, "结束专注")],
            ),
            Phase::Paused => (
                format!("专注已暂停 {time}"),
                &[(RESUME, "继续专注"), (STOP, "结束专注")],
            ),
            Phase::Decision => ("专注已结束".into(), DECISION_ACTIONS),
            Phase::Breaking => (format!("休息剩余 {time}"), &[(STOP, "结束休息")]),
        }
    }
}

/// Posted by the standalone decision card to the pet window; `wParam` is the
/// focus command of the button that was released.
pub(super) const CARD_ACTION: u32 = WM_APP + 40;

/// The focus decision card hosted by its own window while click-through keeps
/// the pet window from receiving mouse input.
#[derive(Default)]
pub(super) struct FocusCard {
    hwnd: HWND,
    shown: Option<(i32, i32, i32, i32, i32, i32, u32)>,
}

struct CardState {
    owner: HWND,
    buttons: [(u32, RECT); 3],
    pressed: Option<u32>,
}

fn card_state(hwnd: HWND) -> *mut CardState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut CardState }
}

fn card_buttons(width: i32, height: i32, dpi: u32) -> [(u32, RECT); 3] {
    std::array::from_fn(|index| {
        (
            DECISION_ACTIONS[index].0,
            pet_controls::decision_button(width, height, dpi, index),
        )
    })
}

fn card_hit(state: &CardState, x: i32, y: i32) -> Option<u32> {
    let point = POINT { x, y };
    state
        .buttons
        .iter()
        .find_map(|&(command, bounds)| scene::contains(bounds, point).then_some(command))
}

unsafe extern "system" fn card_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = card_state(hwnd);
    match message {
        WM_CLOSE => return 0,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR if (lparam as u32) & 0xFFFF == HTCLIENT => {
            let mut point = POINT::default();
            let over = !state.is_null()
                && unsafe { GetCursorPos(&mut point) } != 0
                && unsafe { ScreenToClient(hwnd, &mut point) } != 0
                && card_hit(unsafe { &*state }, point.x, point.y).is_some();
            let cursor = if over { IDC_HAND } else { IDC_ARROW };
            unsafe { SetCursor(LoadCursorW(ptr::null_mut(), cursor)) };
            return 1;
        }
        WM_LBUTTONDOWN if !state.is_null() => {
            let pressed = {
                let state = unsafe { &mut *state };
                let pressed = card_hit(state, lparam as i16 as i32, (lparam >> 16) as i16 as i32);
                state.pressed = pressed;
                pressed
            };
            if pressed.is_some() {
                unsafe { SetCapture(hwnd) };
            }
            return 0;
        }
        WM_LBUTTONUP if !state.is_null() => {
            // Release the borrow before ReleaseCapture, which synchronously
            // sends WM_CAPTURECHANGED back into this procedure.
            let (owner, pressed, released) = unsafe {
                let state = &mut *state;
                let released = card_hit(state, lparam as i16 as i32, (lparam >> 16) as i16 as i32);
                (state.owner, state.pressed.take(), released)
            };
            if unsafe { GetCapture() } == hwnd {
                unsafe { ReleaseCapture() };
            }
            if let Some(command) = pressed {
                if Some(command) == released {
                    unsafe { PostMessageW(owner, CARD_ACTION, command as usize, 0) };
                }
            }
            return 0;
        }
        WM_CAPTURECHANGED if !state.is_null() => unsafe {
            (&mut *state).pressed = None;
        },
        WM_NCDESTROY if !state.is_null() => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state));
        },
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl FocusCard {
    /// Presents the card bitmap built by `Controls` in a separate layered
    /// window that never activates, or hides the window when `card` is `None`.
    pub(super) fn show(
        &mut self,
        owner: HWND,
        card: Option<(RECT, &Bitmap)>,
        dpi: u32,
    ) -> io::Result<()> {
        let Some((bounds, image)) = card else {
            self.hide();
            return Ok(());
        };
        if self.hwnd.is_null() {
            self.create(owner, bounds)?;
        }
        let key = (
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            image.width,
            image.height,
            dpi,
        );
        if self.shown == Some(key) {
            return Ok(());
        }
        if let Some(state) = unsafe { card_state(self.hwnd).as_mut() } {
            state.buttons = card_buttons(image.width, image.height, dpi);
        }
        image.present(self.hwnd, bounds, POINT::default())?;
        if self.shown.is_none()
            && unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.shown = Some(key);
        Ok(())
    }

    fn create(&mut self, owner: HWND, bounds: RECT) -> io::Result<()> {
        let name = window::wide("TBJiFocusCard");
        let title = window::wide("TB 姬专注");
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(card_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                return Err(error);
            }
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                owner,
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let state = Box::into_raw(Box::new(CardState {
            owner,
            buttons: [(0, RECT::default()); 3],
            pressed: None,
        }));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize) };
        self.hwnd = hwnd;
        self.shown = None;
        Ok(())
    }

    fn hide(&mut self) {
        if self.shown.take().is_some() {
            // Release the state borrow before ReleaseCapture, which synchronously
            // sends WM_CAPTURECHANGED back into the card procedure.
            if let Some(state) = unsafe { card_state(self.hwnd).as_mut() } {
                state.pressed = None;
            }
            if unsafe { GetCapture() } == self.hwnd {
                unsafe { ReleaseCapture() };
            }
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }

    pub(super) fn destroy(&mut self) {
        self.shown = None;
        if !self.hwnd.is_null() {
            let hwnd = std::mem::replace(&mut self.hwnd, ptr::null_mut());
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl Drop for FocusCard {
    fn drop(&mut self) {
        self.destroy();
    }
}

impl Pet {
    pub(super) fn focus_tick(&mut self, now: Instant) -> Result<()> {
        self.focus_tick_at(now, now_ms())
    }

    fn focus_tick_at(&mut self, now: Instant, timestamp: u64) -> Result<()> {
        let session = self.store.settings.focus_session;
        if session.end_at.is_none() {
            return Ok(());
        }
        if let Some(next) = session.expired(timestamp) {
            // Entering the decision phase forbids automatic actions, so the end
            // of a round has to play while that round still owns the pet.
            let event = if next.state == Phase::Decision {
                "focus_end"
            } else {
                "break_end"
            };
            if event == "focus_end" {
                self.focus_event_line = None;
                self.controls.invalidate_decision();
                match self.interaction_event(crate::interaction_events::Trigger::FocusEnd, now) {
                    Ok(outcome) if outcome.handled() => {}
                    Ok(_) => self.play_event_logged(event),
                    Err(error) => eprintln!("自定义专注事件失败：{error}"),
                }
            } else {
                self.play_event_logged(event);
            }
            self.update_focus(next);
            if self.store.settings.focus_notify_windows {
                let (icon, title, body) = if next.state == Phase::Decision {
                    (
                        NotificationIcon::FocusEnd,
                        "TB 姬专注提醒",
                        self.focus_event_line
                            .as_deref()
                            .unwrap_or("专注时间结束，休息一下吧。"),
                    )
                } else {
                    (
                        NotificationIcon::BreakEnd,
                        "TB 姬休息结束",
                        "休息结束，可以开始下一轮专注了。",
                    )
                };
                match self.tray.notify(icon, title, body) {
                    Ok(()) => eprintln!("已向 Windows 提交通知：{title}"),
                    Err(error) => eprintln!("专注通知发送失败：{error}"),
                }
            }
            if next.state == Phase::Decision {
                self.focus_prompt(now)?;
            } else {
                self.say(
                    "休息结束，可以开始下一轮专注了。",
                    now,
                    crate::speech::Priority::Notice,
                )?;
            }
            return Ok(());
        }
        let settings = &self.store.settings;
        let enabled = settings.focus_ending_reminder_enabled;
        let lead = reminder_lead(settings);
        let Some(next) = session.reminder_due(timestamp, enabled, lead) else {
            return Ok(());
        };
        let minutes = next.remaining(timestamp).div_ceil(60).max(1);
        self.play_event_logged("focus_reminder");
        self.update_focus(next);
        self.say(
            format!("专注还剩约 {minutes} 分钟，准备收尾吧。"),
            now,
            crate::speech::Priority::Notice,
        )
    }

    /// The next event-loop wake-up for the focus round: the earlier of its end
    /// and its one-time pre-end reminder, plus the next displayed second while
    /// the settings page shows the countdown.
    pub(super) fn focus_wait(&self, update_display: bool) -> Option<Duration> {
        let settings = &self.store.settings;
        settings.focus_session.next_wait(
            now_ms(),
            update_display,
            settings.focus_ending_reminder_enabled,
            reminder_lead(settings),
        )
    }

    pub(super) fn focus_command(&mut self, id: u32) -> Result<()> {
        let now = Instant::now();
        let timestamp = now_ms();
        self.focus_tick_at(now, timestamp)?;
        let settings = &self.store.settings;
        let previous = settings.focus_session;
        if let Some(next) = previous.apply(
            id,
            timestamp,
            settings.focus_timer_enabled,
            settings.focus_duration_minutes.round() as u64,
            settings.break_duration_minutes.round() as u64,
        ) {
            self.transition_focus(previous, next);
            match id {
                START => {
                    self.play_event_logged("focus_start");
                    self.say("专注开始，加油。", now, crate::speech::Priority::Notice)?;
                }
                RESUME => self.say("专注开始，加油。", now, crate::speech::Priority::Notice)?,
                BREAK => {
                    self.play_event_logged("break_start");
                    let line =
                        if self.store.settings.richer_lines && self.store.settings.speech_enabled {
                            crate::scene_lines::focus_done(crate::sample().0)
                        } else {
                            "休息开始，放松一下吧。"
                        };
                    self.say(line, now, crate::speech::Priority::Notice)?;
                }
                SNOOZE => self.say("再专注 5 分钟。", now, crate::speech::Priority::Notice)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn transition_focus(&mut self, previous: Session, next: Session) {
        self.update_focus(next);
        if previous.state != Phase::Idle && next.state == Phase::Idle {
            self.offer_hint(crate::hints::Skill::Focus);
        }
        if previous.state == Phase::Decision {
            self.focus_event_line = None;
            self.controls.invalidate_decision();
            self.dirty = true;
            self.focus_card.destroy();
            // A recycle result card only stands in for the speech bubble while
            // the decision owns it; leaving the decision lets the ordinary
            // bubble show again. A confirmation question and a confirmed batch
            // still being recycled stay untouched.
            self.recycle.dismiss_result();
        }
    }

    /// Clears any saved focus session while the timer is disabled. Called when
    /// the setting changes and at startup, so a session saved while the timer
    /// was off cannot resume.
    pub(super) fn cancel_disabled_focus(&mut self) -> Result<()> {
        if self.store.settings.focus_timer_enabled {
            return Ok(());
        }
        let previous = self.store.settings.focus_session;
        if let Some(next) = previous.cancel() {
            self.transition_focus(previous, next);
        }
        Ok(())
    }

    pub(super) fn set_focus_enabled(&mut self, enabled: bool) -> Result<()> {
        self.store.settings.focus_timer_enabled = enabled;
        self.cancel_disabled_focus()
    }

    fn update_focus(&mut self, session: Session) {
        if self.store.settings.focus_session.state == Phase::Idle && session.state != Phase::Idle {
            self.companion.reset_break();
        }
        self.store.settings.focus_session = session;
        self.dirty = true;
        self.changed();
    }

    /// Timer and recycle-result actions are side effects of another flow: a
    /// playback failure is logged and that flow carries on unchanged.
    pub(super) fn play_event_logged(&mut self, event: &str) {
        if let Err(error) = self.play_bound_event(event) {
            eprintln!("动作事件「{event}」播放失败：{error}");
        }
    }

    pub(super) fn focus_pending(&self) -> bool {
        self.store.settings.focus_session.state == Phase::Decision
    }

    pub(super) fn focus_prompt(&mut self, now: Instant) -> Result<()> {
        if self.visible && self.focus_pending() {
            self.desktop.peek.reset(now);
            self.bubble = None;
            self.dirty = true;
        }
        Ok(())
    }

    /// The decision card is hosted by its own window whenever click-through
    /// would otherwise make its buttons unclickable. The in-window card stays
    /// in use for every other mode.
    pub(super) fn focus_card_detached(&self) -> bool {
        self.visible && self.store.settings.click_through && self.focus_pending()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn detached_card_maps_each_button_and_ignores_the_title() {
        let (width, height) = (290, 82);
        let state = CardState {
            owner: std::ptr::null_mut(),
            buttons: card_buttons(width, height, 96),
            pressed: None,
        };
        let hits = state
            .buttons
            .iter()
            .map(|&(_, button)| {
                card_hit(
                    &state,
                    (button.left + button.right) / 2,
                    (button.top + button.bottom) / 2,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(hits, vec![Some(BREAK), Some(SNOOZE), Some(SKIP)]);
        assert_eq!(card_hit(&state, width / 2, 1), None);
        assert_eq!(card_hit(&state, -1, 0), None);
    }

    #[test]
    fn pause_resume_then_expire_and_rest() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let paused = started.apply(PAUSE, NOW + 16_100, true, 25, 5).unwrap();
        assert_eq!(paused.remaining(NOW), 1_484);
        let stored = serde_json::to_string(&paused).unwrap();
        let restored: Session = serde_json::from_str(&stored).unwrap();
        let resumed = restored.apply(RESUME, NOW + 100_000, true, 25, 5).unwrap();
        assert_eq!(resumed.expired(NOW + 1_583_899), None);
        let decision = resumed.expired(NOW + 1_583_900).unwrap();
        assert_eq!(decision.state, Phase::Decision);
        let rest = decision.apply(BREAK, NOW, true, 25, 5).unwrap();
        assert_eq!(rest.expired(NOW + 300_000), Some(Session::default()));
    }

    #[test]
    fn expired_legacy_deadline_and_decision_options() {
        let old: Session = serde_json::from_str(
            r#"{"state":"focusing","endAt":1800000000.0,"remainingSeconds":90.0}"#,
        )
        .unwrap();
        assert_eq!(old.end_at, Some(NOW));
        let decision = old.expired(NOW).unwrap();
        assert_eq!(
            decision
                .apply(SNOOZE, NOW, true, 25, 5)
                .unwrap()
                .remaining(NOW),
            300
        );
        assert_eq!(
            decision.apply(SKIP, NOW, true, 25, 5),
            Some(Session::default())
        );
        assert_eq!(Session::default().apply(START, NOW, false, 25, 5), None);
    }

    #[test]
    fn every_way_out_of_the_decision_phase_changes_it() {
        let decision = Session {
            state: Phase::Decision,
            ..Session::default()
        };
        for command in [BREAK, SNOOZE, SKIP] {
            let next = decision.apply(command, NOW, true, 25, 5).unwrap();
            assert_ne!(
                next.state,
                Phase::Decision,
                "command {command} must exit the decision"
            );
        }
        // Disabling the timer cancels a pending decision as well.
        assert_eq!(decision.cancel(), Some(Session::default()));
    }

    #[test]
    fn cancel_clears_every_live_phase() {
        let live = [
            Session::timed(Phase::Focusing, NOW, 1_500),
            Session {
                state: Phase::Paused,
                end_at: None,
                remaining_ms: 1_420_000,
                round_seconds: Some(1_500),
                reminded: false,
            },
            Session::timed(Phase::Breaking, NOW, 300),
            Session {
                state: Phase::Decision,
                ..Session::default()
            },
        ];
        for session in live {
            assert_eq!(
                session.cancel(),
                Some(Session::default()),
                "{:?} should cancel to idle",
                session.state
            );
        }
        assert_eq!(Session::default().cancel(), None);
    }

    #[test]
    fn reminder_fires_once_and_survives_pause_resume() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        assert_eq!(started.reminder_due(NOW + 1_319_999, true, 180), None);
        let reminded = started.reminder_due(NOW + 1_320_000, true, 180).unwrap();
        assert!(reminded.reminded);
        assert_eq!(reminded.reminder_due(NOW + 1_320_001, true, 180), None);

        let paused = reminded.apply(PAUSE, NOW + 1_330_000, true, 25, 5).unwrap();
        assert_eq!(paused.reminder_due(NOW + 2_000_000, true, 180), None);
        let resumed = paused.apply(RESUME, NOW + 2_000_000, true, 25, 5).unwrap();
        // Still before the resumed deadline, but the round already reminded.
        assert_eq!(resumed.reminder_due(NOW + 2_100_000, true, 180), None);
    }

    #[test]
    fn resumed_round_still_reminds_when_not_yet_shown() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let paused = started.apply(PAUSE, NOW + 60_000, true, 25, 5).unwrap();
        let resumed = paused.apply(RESUME, NOW + 600_000, true, 25, 5).unwrap();
        // 24 minutes left after the pause; the 3-minute lead lands 21 minutes in.
        let due = NOW + 600_000 + 21 * 60_000;
        assert_eq!(resumed.reminder_due(due - 1, true, 180), None);
        assert!(resumed.reminder_due(due, true, 180).unwrap().reminded);
    }

    #[test]
    fn reminder_waits_for_its_lead_and_ignores_paused_or_disabled_rounds() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        assert_eq!(
            started.reminder_wait(NOW, true, 180),
            Some(Duration::from_secs(1_320))
        );
        assert_eq!(
            started.reminder_wait(NOW + 1_320_000, true, 180),
            Some(Duration::ZERO)
        );
        assert_eq!(started.reminder_wait(NOW, false, 180), None);
        assert_eq!(started.reminder_wait(NOW, true, 0), None);
        let reminded = started.reminder_due(NOW + 1_320_000, true, 180).unwrap();
        assert_eq!(reminded.reminder_wait(NOW + 1_330_000, true, 180), None);
        let paused = started.apply(PAUSE, NOW + 60_000, true, 25, 5).unwrap();
        assert_eq!(paused.reminder_wait(NOW + 60_000, true, 180), None);
        assert_eq!(paused.reminder_due(NOW + 60_000, true, 180), None);
    }

    #[test]
    fn next_wake_includes_the_pre_end_reminder() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        assert_eq!(
            started.next_wait(NOW, false, true, 180),
            Some(Duration::from_millis(1_320_000))
        );
        assert_eq!(
            started.next_wait(NOW, false, false, 180),
            Some(Duration::from_millis(1_500_000))
        );
        let reminded = started.reminder_due(NOW + 1_320_000, true, 180).unwrap();
        assert_eq!(
            reminded.next_wait(NOW + 1_320_000, false, true, 180),
            Some(Duration::from_millis(180_000))
        );
    }

    #[test]
    fn a_new_round_resets_the_reminder() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let reminded = started.reminder_due(NOW + 1_320_000, true, 180).unwrap();
        let stopped = reminded.apply(STOP, NOW + 1_320_000, true, 25, 5).unwrap();
        let next = stopped.apply(START, NOW + 1_400_000, true, 25, 5).unwrap();
        assert!(!next.reminded);
        let at_deadline = next.reminder_due(NOW + 1_400_000 + 1_500_000, true, 180);
        assert_eq!(at_deadline, None);
        let before_deadline = next.reminder_due(NOW + 1_400_000 + 1_320_000, true, 180);
        assert!(before_deadline.is_some());
    }

    #[test]
    fn lead_covering_the_round_skips_its_reminder() {
        let short = Session::timed(Phase::Focusing, NOW, 60);
        assert_eq!(short.reminder_due(NOW + 1, true, 180), None);
        assert_eq!(short.reminder_wait(NOW + 1, true, 180), None);
        assert_eq!(short.reminder_due(NOW + 1, true, 60), None);
        // A lead that fits still lands on its threshold and never after the end.
        let fits = Session::timed(Phase::Focusing, NOW, 60);
        assert_eq!(fits.reminder_due(NOW + 999, true, 59), None);
        assert!(fits.reminder_due(NOW + 1_000, true, 59).unwrap().reminded);
        assert_eq!(fits.reminder_due(NOW + 60_000, true, 59), None);
    }

    #[test]
    fn reminder_lead_converts_settings_minutes_to_seconds() {
        let mut settings = crate::config::Settings::default();
        settings.focus_ending_reminder_minutes = 15.;
        assert_eq!(reminder_lead(&settings), 900);
        settings.focus_ending_reminder_minutes = 2.;
        assert_eq!(reminder_lead(&settings), 120);
        settings.focus_ending_reminder_minutes = 3.;
        assert_eq!(reminder_lead(&settings), 180);
    }

    #[test]
    fn snooze_round_reminds_only_when_the_lead_fits_five_minutes() {
        let decision = Session {
            state: Phase::Decision,
            ..Session::default()
        };
        let snoozed = decision.apply(SNOOZE, NOW, true, 25, 5).unwrap();
        assert_eq!(snoozed.reminder_due(NOW + 119_999, true, 180), None);
        let due = snoozed.reminder_due(NOW + 120_000, true, 180).unwrap();
        assert!(due.reminded);
        assert_eq!(snoozed.reminder_due(NOW + 1, true, 300), None);
    }

    #[test]
    fn resumed_round_keeps_a_reminder_whose_threshold_already_passed() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let paused = started.apply(PAUSE, NOW + 1_490_000, true, 25, 5).unwrap();
        let resumed = paused.apply(RESUME, NOW + 1_590_000, true, 25, 5).unwrap();
        assert_eq!(resumed.remaining(NOW + 1_590_000), 10);
        let due = resumed.reminder_due(NOW + 1_590_000, true, 180).unwrap();
        assert!(due.reminded);
    }

    #[test]
    fn legacy_round_without_a_duration_still_reminds() {
        let legacy: Session = serde_json::from_str(
            r#"{"state":"focusing","endAt":1800000001.0,"remainingSeconds":90.0}"#,
        )
        .unwrap();
        assert_eq!(legacy.round_seconds, None);
        let due = legacy.reminder_due(NOW + 1, true, 180).unwrap();
        assert!(due.reminded);
    }

    #[test]
    fn saved_round_keeps_its_reminder_state() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let reminded = started.reminder_due(NOW + 1_320_000, true, 180).unwrap();
        let stored = serde_json::to_string(&reminded).unwrap();
        let restored: Session = serde_json::from_str(&stored).unwrap();
        assert_eq!(restored, reminded);
        assert_eq!(restored.reminder_due(NOW + 1_330_000, true, 180), None);
    }
}
