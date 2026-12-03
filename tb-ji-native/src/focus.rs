use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{cursor_position, scene, window, Pet, Result};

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
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "SavedSession", rename_all = "camelCase")]
pub struct Session {
    pub state: Phase,
    end_at: Option<u64>,
    remaining_seconds: u64,
}

impl From<SavedSession> for Session {
    fn from(saved: SavedSession) -> Self {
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
                    remaining_seconds: saved.remaining_seconds.clamp(0., 10_800.).round() as u64,
                }
            }
            Phase::Paused => Self {
                state: Phase::Paused,
                end_at: None,
                remaining_seconds: saved.remaining_seconds.clamp(0., 10_800.).round() as u64,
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

impl Session {
    fn timed(state: Phase, now: u64, seconds: u64) -> Self {
        Self {
            state,
            end_at: Some(now + seconds * 1_000),
            remaining_seconds: seconds,
        }
    }

    pub fn wait(&self, update_display: bool) -> Option<Duration> {
        self.end_at.map(|end| {
            let remaining = end.saturating_sub(now_ms());
            if update_display && remaining > 0 {
                Duration::from_millis((remaining - 1) % 1_000 + 1)
            } else {
                Duration::from_millis(remaining)
            }
        })
    }

    pub(super) fn remaining(&self, now: u64) -> u64 {
        self.end_at.map_or(self.remaining_seconds, |end| {
            end.saturating_sub(now).div_ceil(1_000)
        })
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
                remaining_seconds: self.remaining(now),
            },
            (Phase::Paused, RESUME) => Self::timed(Phase::Focusing, now, self.remaining_seconds),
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

impl Pet {
    pub(super) fn focus_tick(&mut self, now: Instant) -> Result<()> {
        let session = self.store.settings.focus_session;
        if session.end_at.is_none() {
            return Ok(());
        }
        if let Some(next) = session.expired(now_ms()) {
            self.update_focus(next);
            if self.store.settings.focus_notify_windows {
                let (title, body) = if next.state == Phase::Decision {
                    ("TB 姬专注提醒", "专注时间结束，休息一下吧。")
                } else {
                    ("TB 姬休息结束", "休息结束，可以开始下一轮专注了。")
                };
                match self.tray.notify(title, body) {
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
        }
        Ok(())
    }

    pub(super) fn focus_command(&mut self, id: u32) -> Result<()> {
        let now = Instant::now();
        self.focus_tick(now)?;
        let settings = &self.store.settings;
        let previous = settings.focus_session;
        if let Some(next) = previous.apply(
            id,
            now_ms(),
            settings.focus_timer_enabled,
            settings.focus_duration_minutes.round() as u64,
            settings.break_duration_minutes.round() as u64,
        ) {
            self.transition_focus(previous, next)?;
            match id {
                START | RESUME => {
                    self.say("专注开始，加油。", now, crate::speech::Priority::Notice)?
                }
                BREAK => self.say(
                    "休息开始，放松一下吧。",
                    now,
                    crate::speech::Priority::Notice,
                )?,
                SNOOZE => self.say("再专注 5 分钟。", now, crate::speech::Priority::Notice)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn transition_focus(&mut self, previous: Session, next: Session) -> Result<()> {
        self.update_focus(next);
        if previous.state == Phase::Decision {
            self.dirty = true;
            self.apply_click_through()?;
        }
        Ok(())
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
            self.transition_focus(previous, next)?;
        }
        Ok(())
    }

    pub(super) fn set_focus_enabled(&mut self, enabled: bool) -> Result<()> {
        self.store.settings.focus_timer_enabled = enabled;
        self.cancel_disabled_focus()
    }

    fn update_focus(&mut self, session: Session) {
        self.store.settings.focus_session = session;
        self.dirty = true;
        self.changed();
    }

    pub(super) fn focus_pending(&self) -> bool {
        self.store.settings.focus_session.state == Phase::Decision
    }

    pub(super) fn focus_prompt(&mut self, now: Instant) -> Result<()> {
        if self.visible && self.focus_pending() {
            self.focus_input()?;
            self.desktop.peek.reset(now);
            self.bubble = None;
            self.dirty = true;
        }
        Ok(())
    }

    fn apply_click_through(&mut self) -> Result<()> {
        window::set_click_through(self.hwnd, self.store.settings.click_through)?;
        Ok(())
    }

    /// The decision card lives in the pet window, so in click-through mode the
    /// window can only stop passing clicks through while the pointer is on the
    /// card; everywhere else the configured pass-through stays in effect. The
    /// UI loop calls this for as long as a decision is pending, which is what
    /// lets the buttons be clicked without giving the pet body a dead zone.
    pub(super) fn focus_input(&mut self) -> Result<()> {
        if !self.focus_pending() || !self.store.settings.click_through {
            return self.apply_click_through();
        }
        // If the pointer cannot be read, keep the configured pass-through
        // rather than intercepting desktop clicks blind.
        let over_card = self
            .controls
            .decision_bounds()
            .is_some_and(|card| cursor_position().is_ok_and(|point| scene::contains(card, point)));
        window::set_click_through(self.hwnd, !over_card)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn pause_resume_then_expire_and_rest() {
        let started = Session::default().apply(START, NOW, true, 25, 5).unwrap();
        let paused = started.apply(PAUSE, NOW + 16_100, true, 25, 5).unwrap();
        assert_eq!(paused.remaining(NOW), 1_484);
        let resumed = paused.apply(RESUME, NOW + 100_000, true, 25, 5).unwrap();
        assert_eq!(resumed.expired(NOW + 1_583_999), None);
        let decision = resumed.expired(NOW + 1_584_000).unwrap();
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
    fn cancel_clears_every_live_phase() {
        let live = [
            Session::timed(Phase::Focusing, NOW, 1_500),
            Session {
                state: Phase::Paused,
                end_at: None,
                remaining_seconds: 1_420,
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
}
