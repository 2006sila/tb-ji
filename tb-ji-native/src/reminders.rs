use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::SYSTEMTIME;

use crate::{
    dialog::{self, Form},
    focus, idle,
    speech::Priority,
    Pet, Result,
};

const MAX_MINUTES: u32 = 24 * 60;
/// A user idle for this long is treated as already taking a break, so the
/// sedentary reminder is skipped and the next interval starts from now.
const REST_AWAY: Duration = Duration::from_secs(5 * 60);

const WATER_DEFAULT_MINUTES: u32 = 45;
const REST_DEFAULT_MINUTES: u32 = 50;
const OFF_WORK_DEFAULT: &str = "18:00";
const CUSTOM_DEFAULT_TIME: &str = "09:00";
const MAX_CUSTOM_TEXT_CHARS: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Settings {
    pub water_enabled: bool,
    pub water_minutes: u32,
    pub rest_enabled: bool,
    pub rest_minutes: u32,
    pub off_work_enabled: bool,
    pub off_work_time: String,
    pub custom_enabled: bool,
    pub custom_time: String,
    pub custom_text: String,
    pub paused: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            water_enabled: false,
            water_minutes: WATER_DEFAULT_MINUTES,
            rest_enabled: false,
            rest_minutes: REST_DEFAULT_MINUTES,
            off_work_enabled: false,
            off_work_time: OFF_WORK_DEFAULT.to_string(),
            custom_enabled: false,
            custom_time: CUSTOM_DEFAULT_TIME.to_string(),
            custom_text: String::new(),
            paused: false,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Resolved {
    paused: bool,
    water: Option<u32>,
    rest: Option<u32>,
    off_work: Option<u16>,
    custom: Option<u16>,
}

/// Runtime deadlines for the optional reminders. Nothing is persisted here;
/// the schedule is rebuilt from `Settings` and the current local time whenever
/// the pet becomes available again or the configuration changes.
#[derive(Default)]
pub(super) struct State {
    armed: bool,
    resolved: Option<Resolved>,
    water: Option<Instant>,
    rest: Option<Instant>,
    off_work: Option<Instant>,
    custom: Option<Instant>,
}

impl State {
    /// Next wake-up for the event loop. While paused, hidden or focused the
    /// state is disarmed and returns `None`, so reminders never poll.
    pub(super) fn next(&self) -> Option<Instant> {
        if !self.armed {
            return None;
        }
        [self.water, self.rest, self.off_work, self.custom]
            .into_iter()
            .flatten()
            .min()
    }

    fn clear(&mut self) {
        self.armed = false;
        self.resolved = None;
        self.water = None;
        self.rest = None;
        self.off_work = None;
        self.custom = None;
    }

    /// True while the schedule is armed and no reminder is due yet, so the
    /// caller can skip all configuration parsing and wall-clock reads.
    fn settled(&self, now: Instant) -> bool {
        self.armed && self.next().is_none_or(|due| due > now)
    }

    fn rest_due(&self, now: Instant) -> bool {
        self.armed && self.rest.is_some_and(|due| due <= now)
    }

    fn arm(&mut self, resolved: &Resolved, now: Instant, local: SYSTEMTIME) {
        self.armed = true;
        self.resolved = Some(resolved.clone());
        self.water = resolved.water.map(|minutes| now + interval(minutes));
        self.rest = resolved.rest.map(|minutes| now + interval(minutes));
        self.off_work = resolved.off_work.map(|at| next_daily(now, local, at));
        self.custom = resolved.custom.map(|at| next_daily(now, local, at));
    }

    /// Advances the reminders. Returns one combined bubble text when anything
    /// is due, so simultaneous reminders never overwrite each other.
    fn tick(
        &mut self,
        settings: &Settings,
        now: Instant,
        local: SYSTEMTIME,
        idle: Option<Duration>,
        busy_until: Option<Instant>,
    ) -> Option<String> {
        let resolved = resolve(settings);
        if resolved.paused {
            self.clear();
            return None;
        }
        if self.resolved.as_ref() != Some(&resolved) {
            if settings.off_work_enabled && resolved.off_work.is_none() {
                eprintln!("下班提醒时间无效（应为 HH:MM）：{}", settings.off_work_time);
            }
            if settings.custom_enabled && resolved.custom.is_none() {
                eprintln!(
                    "自定义提醒的时间或内容无效：{} / {}",
                    settings.custom_time, settings.custom_text
                );
            }
            self.arm(&resolved, now, local);
            return None;
        }
        if !self.armed {
            return None;
        }
        let due = |deadline: Option<Instant>| deadline.is_some_and(|deadline| deadline <= now);
        let water = due(self.water);
        let rest = due(self.rest);
        let off_work = due(self.off_work);
        let custom = due(self.custom);
        if !(water || rest || off_work || custom) {
            return None;
        }
        if let Some(until) = busy_until.filter(|&until| until > now) {
            if water {
                self.water = Some(until);
            }
            if rest {
                self.rest = Some(until);
            }
            if off_work {
                self.off_work = Some(until);
            }
            if custom {
                self.custom = Some(until);
            }
            return None;
        }

        let mut message = String::new();
        let mut push = |line: &str| {
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(line);
        };
        if water {
            push("该喝水啦，补充一点水分吧。");
            self.water = Some(now + interval(resolved.water.unwrap_or(WATER_DEFAULT_MINUTES)));
        }
        if rest {
            if !idle.is_some_and(|elapsed| elapsed >= REST_AWAY) {
                push("已经久坐一段时间了，起来活动一下吧。");
            }
            self.rest = Some(now + interval(resolved.rest.unwrap_or(REST_DEFAULT_MINUTES)));
        }
        if off_work {
            push("下班时间到啦，记得收拾一下东西。");
            if let Some(at) = resolved.off_work {
                self.off_work = Some(next_daily(now, local, at));
            }
        }
        if custom {
            let text = settings.custom_text.trim();
            if !text.is_empty() {
                push(text);
            }
            if let Some(at) = resolved.custom {
                self.custom = Some(next_daily(now, local, at));
            }
        }
        (!message.is_empty()).then_some(message)
    }
}

impl Settings {
    fn any_enabled(&self) -> bool {
        self.water_enabled || self.rest_enabled || self.off_work_enabled || self.custom_enabled
    }
}

fn resolve(settings: &Settings) -> Resolved {
    Resolved {
        paused: settings.paused,
        water: settings
            .water_enabled
            .then(|| settings.water_minutes.clamp(1, MAX_MINUTES)),
        rest: settings
            .rest_enabled
            .then(|| settings.rest_minutes.clamp(1, MAX_MINUTES)),
        off_work: settings
            .off_work_enabled
            .then(|| parse_time(&settings.off_work_time))
            .flatten(),
        custom: (settings.custom_enabled && !settings.custom_text.trim().is_empty())
            .then(|| parse_time(&settings.custom_time))
            .flatten(),
    }
}

fn interval(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

fn seconds_of_day(local: SYSTEMTIME) -> u32 {
    u32::from(local.wHour) * 3_600 + u32::from(local.wMinute) * 60 + u32::from(local.wSecond)
}

fn next_daily(now: Instant, local: SYSTEMTIME, at_minutes: u16) -> Instant {
    let current = seconds_of_day(local);
    let target = u32::from(at_minutes) * 60;
    let delta = if target > current {
        target - current
    } else {
        86_400 - current + target
    };
    now + Duration::from_secs(u64::from(delta))
}

/// Accepts a strict 24-hour `HH:MM` and returns minutes since midnight.
fn parse_time(text: &str) -> Option<u16> {
    let bytes = text.trim().as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || !bytes[..2].iter().all(u8::is_ascii_digit)
        || !bytes[3..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let hour = u16::from(bytes[0] - b'0') * 10 + u16::from(bytes[1] - b'0');
    let minute = u16::from(bytes[3] - b'0') * 10 + u16::from(bytes[4] - b'0');
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

fn parse_minutes(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|minutes| (1..=MAX_MINUTES).contains(minutes))
}

fn custom_text_invalid(text: &str) -> bool {
    text.chars().count() > MAX_CUSTOM_TEXT_CHARS
}

const ID_WATER_ON: u16 = 101;
const ID_WATER_MIN: u16 = 102;
const ID_REST_ON: u16 = 103;
const ID_REST_MIN: u16 = 104;
const ID_OFF_WORK_ON: u16 = 105;
const ID_OFF_WORK_TIME: u16 = 106;
const ID_CUSTOM_ON: u16 = 107;
const ID_CUSTOM_TIME: u16 = 108;
const ID_CUSTOM_TEXT: u16 = 109;
const ID_PAUSE: u16 = 110;

fn pause_label(paused: bool) -> &'static str {
    if paused {
        "恢复全部提醒"
    } else {
        "暂停全部提醒"
    }
}

impl Pet {
    pub(super) fn edit_reminders(&mut self) -> Result<()> {
        let current = self.store.settings.reminders.clone();
        let mut paused = current.paused;
        let (initial_water, initial_rest) = (current.water_enabled, current.rest_enabled);
        let (initial_off_work, initial_custom) = (current.off_work_enabled, current.custom_enabled);

        let dark = self.store.settings.settings_studio;
        let mut form = Form::styled("自定义提醒", 328, 218, dark);
        form.heading("间隔提醒", 16, 13, 296, 16);
        form.check(ID_WATER_ON, "喝水提醒", 16, 34, 128, 16);
        form.caption("间隔（分钟）", 167, 35, 82, 14);
        form.edit(
            ID_WATER_MIN,
            &current.water_minutes.to_string(),
            252,
            32,
            60,
            17,
        );
        form.check(ID_REST_ON, "久坐休息提醒", 16, 58, 128, 16);
        form.caption("间隔（分钟）", 167, 59, 82, 14);
        form.edit(
            ID_REST_MIN,
            &current.rest_minutes.to_string(),
            252,
            56,
            60,
            17,
        );
        form.heading("每日提醒", 16, 83, 296, 16);
        form.check(ID_OFF_WORK_ON, "下班提醒", 16, 104, 128, 16);
        form.caption("时间（HH:MM）", 167, 105, 82, 14);
        form.edit(ID_OFF_WORK_TIME, &current.off_work_time, 252, 102, 60, 17);
        form.check(ID_CUSTOM_ON, "自定义提醒", 16, 128, 128, 16);
        form.caption("时间（HH:MM）", 167, 129, 82, 14);
        form.edit(ID_CUSTOM_TIME, &current.custom_time, 252, 126, 60, 17);
        form.caption("提醒内容", 28, 154, 60, 14);
        form.edit(ID_CUSTOM_TEXT, &current.custom_text, 92, 151, 220, 17);
        form.caption("隐藏、静默、睡眠或专注时暂停提醒。", 16, 175, 296, 14);
        form.button(ID_PAUSE, pause_label(paused), 16, 189, 86, 19);
        form.primary(1, "保存", 194, 189, 56, 19);
        form.button(2, "取消", 256, 189, 56, 19);

        let owner = self.tool_owner();
        if let Err(error) = form.run(owner, |hwnd, id| {
            if id == 0 {
                dialog::set_checked(hwnd, ID_WATER_ON, initial_water);
                dialog::set_checked(hwnd, ID_REST_ON, initial_rest);
                dialog::set_checked(hwnd, ID_OFF_WORK_ON, initial_off_work);
                dialog::set_checked(hwnd, ID_CUSTOM_ON, initial_custom);
                return false;
            }
            if id == ID_PAUSE {
                paused = !paused;
                dialog::set_text(hwnd, ID_PAUSE, pause_label(paused));
                return false;
            }
            if id != 1 {
                return false;
            }
            let water_minutes = match parse_minutes(&dialog::text(hwnd, ID_WATER_MIN)) {
                Some(value) => value,
                None => {
                    dialog::error(hwnd, "喝水间隔请填写 1 到 1440 之间的整数分钟。");
                    return false;
                }
            };
            let rest_minutes = match parse_minutes(&dialog::text(hwnd, ID_REST_MIN)) {
                Some(value) => value,
                None => {
                    dialog::error(hwnd, "久坐休息间隔请填写 1 到 1440 之间的整数分钟。");
                    return false;
                }
            };
            let off_work_time = dialog::text(hwnd, ID_OFF_WORK_TIME).trim().to_string();
            if parse_time(&off_work_time).is_none() {
                dialog::error(hwnd, "下班时间请按 24 小时制 HH:MM 填写，例如 18:00。");
                return false;
            }
            let custom_time = dialog::text(hwnd, ID_CUSTOM_TIME).trim().to_string();
            if parse_time(&custom_time).is_none() {
                dialog::error(
                    hwnd,
                    "自定义提醒时间请按 24 小时制 HH:MM 填写，例如 09:30。",
                );
                return false;
            }
            let custom_enabled = dialog::checked(hwnd, ID_CUSTOM_ON);
            let custom_text = dialog::text(hwnd, ID_CUSTOM_TEXT).trim().to_string();
            if custom_enabled && custom_text.is_empty() {
                dialog::error(hwnd, "开启自定义每日提醒时，请填写提醒内容。");
                return false;
            }
            if custom_text_invalid(&custom_text) {
                dialog::error(hwnd, "自定义提醒内容请控制在 200 个字以内。");
                return false;
            }
            let reminders = Settings {
                water_enabled: dialog::checked(hwnd, ID_WATER_ON),
                water_minutes,
                rest_enabled: dialog::checked(hwnd, ID_REST_ON),
                rest_minutes,
                off_work_enabled: dialog::checked(hwnd, ID_OFF_WORK_ON),
                off_work_time,
                custom_enabled,
                custom_time,
                custom_text,
                paused,
            };
            let was_dirty = self.store.dirty;
            let old = std::mem::replace(&mut self.store.settings.reminders, reminders);
            self.store.dirty = true;
            if let Err(error) = self.store.save() {
                self.store.settings.reminders = old;
                self.store.dirty = was_dirty;
                dialog::error(hwnd, &format!("无法保存提醒设置：{error}"));
                return false;
            }
            self.reminder_state.clear();
            true
        }) {
            dialog::error(owner, &format!("无法打开提醒设置：{error}"));
        }
        Ok(())
    }

    pub(super) fn reminder_tick(&mut self, now: Instant) -> Result<()> {
        let settings = &self.store.settings;
        if settings.reminders.paused || !settings.reminders.any_enabled() {
            self.reminder_state.clear();
            return Ok(());
        }
        if self.reminder_state.settled(now) {
            return Ok(());
        }
        let unavailable = settings.focus_session.state != focus::Phase::Idle
            || !self.visible
            || self.modes.quiet()
            || self.rest.sleeping()
            || self.desktop.peek.is_hidden();
        if unavailable {
            self.reminder_state.clear();
            return Ok(());
        }
        let idle = if self.reminder_state.rest_due(now) {
            match idle::input_elapsed() {
                Ok(elapsed) => Some(elapsed),
                Err(error) => {
                    eprintln!("提醒无法读取系统空闲时间：{error}");
                    None
                }
            }
        } else {
            None
        };
        let local = crate::action_runtime::local_time();
        let bubble_until = self
            .bubble
            .as_ref()
            .filter(|bubble| now < bubble.timer)
            .map(|bubble| bubble.timer);
        let transient = self.drag.is_some()
            || self.physics.flying()
            || self.recycle.pending()
            || self.drop_count != 0
            || self.floating_speech.dragging()
            || self.displayed.is_none();
        let busy_until = if transient {
            let retry = now + Duration::from_secs(1);
            Some(bubble_until.map_or(retry, |until| until.max(retry)))
        } else {
            bubble_until
        };
        let text =
            self.reminder_state
                .tick(&self.store.settings.reminders, now, local, idle, busy_until);
        if let Some(text) = text {
            self.say(text, now, Priority::Notice)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_secs(60);

    fn local(hour: u16, minute: u16, second: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 20,
            wDayOfWeek: 0,
            wHour: hour,
            wMinute: minute,
            wSecond: second,
            wMilliseconds: 0,
        }
    }

    fn run(
        state: &mut State,
        settings: &Settings,
        now: Instant,
        at: SYSTEMTIME,
        idle: Option<Duration>,
        busy: Option<Instant>,
    ) -> Option<String> {
        state.tick(settings, now, at, idle, busy)
    }

    #[test]
    fn defaults_are_all_off() {
        let settings = Settings::default();
        assert!(!settings.water_enabled);
        assert!(!settings.rest_enabled);
        assert!(!settings.off_work_enabled);
        assert!(!settings.custom_enabled);
        assert!(!settings.paused);
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(
            run(&mut state, &settings, now, local(9, 0, 0), None, None),
            None
        );
        assert_eq!(state.next(), None);
    }

    #[test]
    fn water_fires_once_at_the_boundary_and_repeats_after_the_interval() {
        let settings = Settings {
            water_enabled: true,
            water_minutes: 45,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(
            run(&mut state, &settings, now, local(9, 0, 0), None, None),
            None
        );
        let due = now + 45 * STEP;
        assert_eq!(state.next(), Some(due));
        assert_eq!(
            run(
                &mut state,
                &settings,
                due - Duration::from_nanos(1),
                local(9, 44, 59),
                None,
                None
            ),
            None
        );
        assert_eq!(state.next(), Some(due));
        assert_eq!(
            run(&mut state, &settings, due, local(9, 45, 0), None, None).as_deref(),
            Some("该喝水啦，补充一点水分吧。")
        );
        assert_eq!(state.next(), Some(due + 45 * STEP));
        assert_eq!(
            run(&mut state, &settings, due, local(9, 45, 0), None, None),
            None
        );
    }

    #[test]
    fn busy_bubble_defers_a_due_reminder_without_losing_it() {
        let settings = Settings {
            water_enabled: true,
            water_minutes: 10,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(9, 0, 0), None, None);
        let due = now + 10 * STEP;
        let until = due + Duration::from_secs(4);
        assert_eq!(
            run(
                &mut state,
                &settings,
                due,
                local(9, 10, 0),
                None,
                Some(until)
            ),
            None
        );
        assert_eq!(state.next(), Some(until));
        assert!(run(&mut state, &settings, until, local(9, 10, 4), None, None).is_some());
    }

    #[test]
    fn sedentary_reminder_skips_when_the_user_already_stepped_away() {
        let settings = Settings {
            rest_enabled: true,
            rest_minutes: 50,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(9, 0, 0), None, None);
        let due = now + 50 * STEP;
        assert_eq!(
            run(
                &mut state,
                &settings,
                due,
                local(9, 50, 0),
                Some(Duration::from_secs(5 * 60)),
                None
            ),
            None
        );
        assert_eq!(state.next(), Some(due + 50 * STEP));
        assert_eq!(
            run(
                &mut state,
                &settings,
                due + 50 * STEP,
                local(10, 40, 0),
                Some(Duration::from_secs(1)),
                None
            )
            .as_deref(),
            Some("已经久坐一段时间了，起来活动一下吧。")
        );
    }

    #[test]
    fn daily_reminders_fire_once_per_day_at_the_local_boundary() {
        let settings = Settings {
            off_work_enabled: true,
            off_work_time: "18:00".into(),
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(17, 0, 0), None, None);
        let due = now + 60 * STEP;
        assert_eq!(state.next(), Some(due));
        assert_eq!(
            run(
                &mut state,
                &settings,
                due - Duration::from_nanos(1),
                local(17, 59, 59),
                None,
                None
            ),
            None
        );
        assert_eq!(
            run(&mut state, &settings, due, local(18, 0, 0), None, None).as_deref(),
            Some("下班时间到啦，记得收拾一下东西。")
        );
        assert_eq!(state.next(), Some(due + Duration::from_secs(86_400)));
        assert_eq!(
            run(
                &mut state,
                &settings,
                due + Duration::from_secs(30),
                local(18, 0, 30),
                None,
                None
            ),
            None
        );
    }

    #[test]
    fn midnight_daily_reminder_wraps_to_the_next_day() {
        let settings = Settings {
            custom_enabled: true,
            custom_time: "00:00".into(),
            custom_text: "新的一天，记得备份。".into(),
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(23, 59, 0), None, None);
        let due = now + STEP;
        assert_eq!(state.next(), Some(due));
        assert_eq!(
            run(&mut state, &settings, due, local(0, 0, 0), None, None).as_deref(),
            Some("新的一天，记得备份。")
        );
        assert_eq!(state.next(), Some(due + Duration::from_secs(86_400)));
    }

    #[test]
    fn simultaneous_reminders_are_coalesced_into_one_bubble() {
        let settings = Settings {
            water_enabled: true,
            water_minutes: 1,
            rest_enabled: true,
            rest_minutes: 1,
            off_work_enabled: true,
            off_work_time: "18:00".into(),
            custom_enabled: true,
            custom_time: "18:00".into(),
            custom_text: "记得关窗。".into(),
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(17, 59, 0), None, None);
        let due = now + STEP;
        let message = run(
            &mut state,
            &settings,
            due,
            local(18, 0, 0),
            Some(Duration::from_secs(1)),
            None,
        )
        .expect("all four due together");
        let lines: Vec<&str> = message.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("喝水"));
        assert!(lines[1].contains("久坐"));
        assert!(lines[2].contains("下班"));
        assert_eq!(lines[3], "记得关窗。");
        assert_eq!(
            run(
                &mut state,
                &settings,
                due,
                local(18, 0, 0),
                Some(Duration::from_secs(1)),
                None
            ),
            None
        );
        assert_eq!(state.next(), Some(due + STEP));
    }

    #[test]
    fn pause_and_resume_restart_the_intervals_from_now() {
        let mut settings = Settings {
            water_enabled: true,
            water_minutes: 30,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(9, 0, 0), None, None);
        assert_eq!(state.next(), Some(now + 30 * STEP));

        settings.paused = true;
        assert_eq!(
            run(
                &mut state,
                &settings,
                now + 29 * STEP,
                local(9, 29, 0),
                None,
                None
            ),
            None
        );
        assert_eq!(state.next(), None);

        settings.paused = false;
        let resumed = now + 60 * STEP;
        assert_eq!(
            run(&mut state, &settings, resumed, local(10, 0, 0), None, None),
            None
        );
        assert_eq!(state.next(), Some(resumed + 30 * STEP));
    }

    #[test]
    fn changing_the_interval_rearms_instead_of_using_the_stale_deadline() {
        let mut settings = Settings {
            water_enabled: true,
            water_minutes: 30,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        run(&mut state, &settings, now, local(9, 0, 0), None, None);
        settings.water_minutes = 60;
        let changed = now + 10 * STEP;
        assert_eq!(
            run(&mut state, &settings, changed, local(9, 10, 0), None, None),
            None
        );
        assert_eq!(state.next(), Some(changed + 60 * STEP));
    }

    #[test]
    fn custom_text_has_a_length_boundary() {
        assert!(!custom_text_invalid(&"字".repeat(MAX_CUSTOM_TEXT_CHARS)));
        assert!(custom_text_invalid(&"字".repeat(MAX_CUSTOM_TEXT_CHARS + 1)));
    }

    #[test]
    fn a_settled_schedule_is_not_ticked_again_before_its_deadline() {
        let settings = Settings {
            water_enabled: true,
            water_minutes: 10,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(
            run(&mut state, &settings, now, local(9, 0, 0), None, None),
            None
        );
        assert!(state.settled(now));
        assert!(!state.settled(now + 10 * STEP));
        assert_eq!(
            run(
                &mut state,
                &settings,
                now + 10 * STEP,
                local(9, 10, 0),
                None,
                None
            )
            .as_deref(),
            Some("该喝水啦，补充一点水分吧。")
        );
    }

    #[test]
    fn invalid_or_empty_config_never_schedules_or_panics() {
        let settings = Settings {
            off_work_enabled: true,
            off_work_time: "24:00".into(),
            custom_enabled: true,
            custom_time: "09:00".into(),
            custom_text: "   ".into(),
            water_enabled: true,
            water_minutes: 0,
            ..Settings::default()
        };
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(
            run(&mut state, &settings, now, local(9, 0, 0), None, None),
            None
        );
        assert_eq!(state.off_work, None);
        assert_eq!(state.custom, None);
        assert_eq!(state.next(), Some(now + STEP));
    }

    #[test]
    fn time_and_minute_parsers_enforce_their_boundaries() {
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("18:00"), Some(18 * 60));
        assert_eq!(parse_time("23:59"), Some(23 * 60 + 59));
        assert_eq!(parse_time(" 07:05 "), Some(7 * 60 + 5));
        for bad in [
            "", "24:00", "23:60", "9:00", "09:5", "09-00", "ab:cd", "09:00:00",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(parse_minutes("1"), Some(1));
        assert_eq!(parse_minutes("1440"), Some(1440));
        for bad in ["", "0", "1441", "-5", "1.5", "abc"] {
            assert_eq!(parse_minutes(bad), None, "{bad}");
        }
    }
}
