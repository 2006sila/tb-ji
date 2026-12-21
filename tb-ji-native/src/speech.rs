use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use crate::{focus, idle, panel, rest_clock::RestClock, scene::Bubble, speech_lines, Pet, Result};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

#[derive(Default)]
pub(super) struct Companion {
    away_at: Option<Instant>,
    clock: RestClock,
    pub next_sample: Option<Instant>,
    pub next_visit: Option<Instant>,
    pub next_occasion: Option<Instant>,
    visits: crate::return_visit::Tracker,
    previous_ambient: Option<Cow<'static, str>>,
}

impl Companion {
    pub(super) fn interact(&mut self, now: Instant) {
        self.away_at = Some(now + Duration::from_secs(30 * 60));
    }

    pub(super) fn reset_greetings(&mut self) {
        self.visits.reset();
        self.next_visit = None;
        self.next_occasion = None;
    }

    fn line(&mut self, now: Instant, custom: &[String]) -> Cow<'static, str> {
        let (context, general, _) = crate::sample();
        if custom.is_empty() {
            let mut local = SYSTEMTIME::default();
            unsafe { GetLocalTime(&mut local) };
            let away = self.away_at.is_some_and(|due| now >= due);
            if let Some(text) = speech_lines::contextual(local.wHour, away, context) {
                if away {
                    self.away_at = None;
                }
                if self.previous_ambient.as_deref() != Some(text) {
                    return Cow::Borrowed(text);
                }
            }
        }
        speech_lines::avoiding(custom, false, self.previous_ambient.as_deref(), general)
    }

    pub(super) fn reset_break(&mut self) {
        self.next_sample = None;
        self.clock = RestClock::default();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Dream,
    Ambient,
    Drag,
    Click,
    Notice,
}

impl Priority {
    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Dream | Self::Ambient => 4200,
            Self::Drag | Self::Click => 1800,
            Self::Notice => 5000,
        })
    }
}

fn interval(minutes: f64) -> Duration {
    Duration::from_secs_f64(minutes * 60.)
}

/// Time from falling asleep to the first dream line.
const DREAM_FIRST: Duration = Duration::from_secs(30);
/// Gap between the following dream lines while the sleep continues.
const DREAM_EVERY: Duration = Duration::from_secs(90);

/// Picks the next dream deadline and says whether a line is due now. A fresh
/// sleep starts with [`DREAM_FIRST`]; once asleep, each spoken line schedules
/// the next one [`DREAM_EVERY`] later.
fn dream_action(now: Instant, due: Option<Instant>) -> (Instant, bool) {
    let due = due.unwrap_or(now + DREAM_FIRST);
    if now < due {
        (due, false)
    } else {
        (now + DREAM_EVERY, true)
    }
}

impl Pet {
    pub(super) fn greet(
        &mut self,
        line: &'static str,
        now: Instant,
        priority: Priority,
    ) -> Result<()> {
        let s = &self.store.settings;
        let text = if s.nickname_enabled && !s.nickname.trim().is_empty() {
            Cow::Owned(format!("{{称呼}}，{line}"))
        } else {
            Cow::Borrowed(line)
        };
        self.companion.interact(now);
        self.speech_at = Some(now + interval(s.speech_interval_minutes));
        self.say(text, now, priority)
    }

    pub(super) fn startup_line(&mut self, now: Instant, priority: Priority) -> Result<()> {
        if self.occasion(now)? {
            return Ok(());
        }
        let s = &self.store.settings;
        if s.speech_enabled && s.richer_lines && s.custom_lines.is_empty() {
            self.greet(
                crate::scene_lines::greeting(crate::action_runtime::local_time().wHour),
                now,
                priority,
            )
        } else if s.nickname_enabled && !s.nickname.trim().is_empty() && s.speech_enabled {
            self.greet("我来啦。", now, priority)
        } else {
            self.say("TB 姬已上线。", now, priority)
        }
    }

    fn greeting_allowed(&self, now: Instant) -> bool {
        let s = &self.store.settings;
        s.speech_enabled
            && !s.tutorial_pending
            && s.focus_session.state == focus::Phase::Idle
            && self.panel.is_none()
            && !self.rest.resting()
            && self.displayed.is_some()
            && (self.media.avatar_showing || self.ready_for_binding(false))
            && self.drag.is_none()
            && !self.recycle.pending()
            && self.drop_count == 0
            && !self.desktop.peek.is_hidden()
            && self.can_say(now, Priority::Ambient)
            && !self.bubble.as_ref().is_some_and(|b| now < b.timer)
            && !crate::fullscreen::foreground_fullscreen()
    }

    fn occasion(&mut self, now: Instant) -> Result<bool> {
        let s = &self.store.settings;
        if !s.speech_enabled
            || !(s.birthday_enabled
                || s.holiday_greetings
                || s.anniversary_enabled
                || (s.richer_lines && s.stats_enabled))
        {
            self.companion.next_occasion = None;
            return Ok(false);
        }
        self.companion.next_occasion = Some(now + Duration::from_secs(60));
        let local = crate::action_runtime::local_time();
        let date = crate::calendar::greeting(s, local);
        let milestone = if s.richer_lines && date.is_none() {
            crate::scene_lines::milestone(s)
        } else {
            None
        };
        let Some(line) = date.or_else(|| milestone.map(|(_, line)| line)) else {
            return Ok(false);
        };
        if !self.greeting_allowed(now) {
            self.companion.next_occasion = Some(now + Duration::from_secs(10));
            return Ok(false);
        }
        self.greet(line, now, Priority::Ambient)?;
        if let Some((bit, _)) = milestone {
            self.store.settings.milestones |= bit;
        } else {
            self.store.settings.greeted_day = crate::companion::day_key(local);
        }
        self.changed();
        Ok(true)
    }

    fn visit_tick(&mut self, now: Instant) -> Result<()> {
        if !self.store.settings.return_greeting || !self.store.settings.speech_enabled {
            return Ok(());
        }
        if self.companion.next_visit.is_some_and(|due| now < due) {
            return Ok(());
        }
        self.companion.next_visit = Some(now + Duration::from_secs(1));
        if self.rest.sleeping() || self.sleep_video_on_screen() {
            self.companion.visits.reset();
            return Ok(());
        }
        match idle::input_elapsed() {
            Ok(elapsed) => {
                if let Some(line) = self
                    .companion
                    .visits
                    .sample(now, elapsed, crate::sample().0)
                {
                    if self.greeting_allowed(now) {
                        self.greet(line, now, Priority::Ambient)?;
                    }
                }
            }
            Err(error) => {
                eprintln!("回归问候无法读取系统空闲时间：{error}");
                self.companion.visits.reset();
                self.companion.next_visit = Some(now + Duration::from_secs(30));
            }
        }
        Ok(())
    }

    fn break_tick(&mut self, now: Instant) -> Result<()> {
        if self.store.settings.reminders.rest_enabled
            || !self.store.settings.break_nudge
            || self.rest.sleeping()
            || self.store.settings.focus_session.state != focus::Phase::Idle
        {
            if self.companion.next_sample.is_some() {
                self.companion.reset_break();
            }
            return Ok(());
        }
        if self.companion.next_sample.is_some_and(|due| now < due) {
            return Ok(());
        }
        let elapsed = match idle::input_elapsed() {
            Ok(elapsed) => elapsed,
            Err(error) => {
                eprintln!("休息提醒无法读取系统空闲时间：{error}");
                self.companion.next_sample = Some(now + Duration::from_secs(30));
                return Ok(());
            }
        };
        self.companion.next_sample = Some(now + crate::rest_clock::next_delay(elapsed));
        let can_display = self.drag.is_none()
            && !self.physics.flying()
            && !self.recycle.pending()
            && self.drop_count == 0
            && !self.desktop.peek.is_hidden()
            && !self.floating_speech.dragging()
            && self.displayed.is_some()
            && !self.bubble.as_ref().is_some_and(|b| now < b.timer);
        if self.companion.clock.sample(now, elapsed, can_display) {
            self.set_bubble(
                Cow::Borrowed("已经忙了 50 分钟啦，起来走走，看看远处吧。"),
                now,
                Priority::Notice,
            )?;
        }
        Ok(())
    }

    pub(super) fn speech_tick(&mut self, now: Instant) -> Result<()> {
        if !self.visible {
            self.speech_at = None;
            self.dream_at = None;
            return Ok(());
        }
        self.break_tick(now)?;
        self.visit_tick(now)?;
        if self.greeting.is_none() && self.companion.next_occasion.is_none_or(|due| now >= due) {
            self.occasion(now)?;
        }
        if self.rest.sleeping()
            && self.store.settings.speech_enabled
            && self.store.settings.dream_talk
        {
            self.speech_at = None;
            let (next, speak) = dream_action(now, self.dream_at);
            self.dream_at = Some(next);
            if speak {
                return self.say(speech_lines::dream(crate::sample().0), now, Priority::Dream);
            }
            return Ok(());
        }
        if self.dream_at.take().is_some()
            && self
                .bubble
                .as_ref()
                .is_some_and(|b| b.priority == Priority::Dream)
        {
            self.bubble = None;
            self.dirty = true;
            if self.store.settings.speech_always_visible {
                let line = self.last_line.take().unwrap_or(Cow::Borrowed("我在。"));
                self.set_bubble(line, now, Priority::Ambient)?;
            }
        }
        let settings = &self.store.settings;
        if self.rest.sleeping() || !settings.speech_enabled {
            self.speech_at = None;
            return Ok(());
        }
        if self.speech_at.is_some_and(|due| now < due) {
            return Ok(());
        }
        let due = self
            .speech_at
            .replace(now + interval(settings.speech_interval_minutes));
        if due.is_some() && self.drag.is_none() && self.displayed.is_some() && !self.focus_pending()
        {
            if self.can_say(now, Priority::Ambient) {
                if self.bubble.as_ref().is_some_and(|b| now < b.timer) {
                    return Ok(());
                }
                let line = if settings.richer_lines && settings.custom_lines.is_empty() {
                    let mood = if settings.emotion_enabled && settings.emotion_lines {
                        self.feelings.state.mood(now)
                    } else {
                        crate::emotion::Mood::Normal
                    };
                    Cow::Borrowed(crate::scene_lines::ambient(
                        settings,
                        crate::action_runtime::local_time().wHour,
                        mood,
                        crate::sample().0,
                        self.companion.previous_ambient.as_deref(),
                    ))
                } else {
                    if settings.return_greeting {
                        self.companion.away_at = None;
                    }
                    self.companion.line(now, &settings.custom_lines)
                };
                self.companion.previous_ambient = Some(line.clone());
                if let Err(error) = self.play_ambient_line(&line) {
                    eprintln!("随机台词动作播放失败：{error}");
                }
                self.set_bubble(line, now, Priority::Ambient)?;
            }
        }
        Ok(())
    }

    pub(super) fn say(
        &mut self,
        text: impl Into<Cow<'static, str>>,
        now: Instant,
        priority: Priority,
    ) -> Result<()> {
        if !self.can_say(now, priority) {
            return Ok(());
        }
        self.set_bubble(text.into(), now, priority)
    }

    pub(super) fn can_say(&self, now: Instant, priority: Priority) -> bool {
        self.visible
            && (priority >= Priority::Click || self.store.settings.speech_enabled)
            && (priority > Priority::Ambient || !self.floating_speech.dragging())
            && !self.focus_pending()
            && !self
                .bubble
                .as_ref()
                .is_some_and(|bubble| priority < bubble.priority && now < bubble.timer)
    }

    pub(super) fn choose_bubble_color(&mut self, field: i32) -> Result<()> {
        let settings = &mut self.store.settings;
        let color = if field == panel::SPEECH_BACKGROUND {
            &mut settings.speech_background
        } else {
            &mut settings.speech_text_color
        };
        match self
            .panel
            .as_ref()
            .unwrap()
            .pick_color(speech_lines::rgb(color).unwrap())
        {
            Ok(Some(value)) => *color = value,
            Ok(None) => return Ok(()),
            Err(error) => {
                eprintln!("{error}");
                self.set_media_status(error.to_string());
                return Ok(());
            }
        }
        self.changed();
        self.refresh_bubble()?;
        self.dirty = true;
        if let Some(panel) = &self.panel {
            panel.refresh(&self.store.settings, self.fixed_pixels.is_none());
        }
        Ok(())
    }

    fn set_bubble(
        &mut self,
        text: Cow<'static, str>,
        now: Instant,
        priority: Priority,
    ) -> Result<()> {
        if self.desktop.peek.is_hidden() {
            self.dirty |= self.desktop.peek.reset(now);
        }
        let bubble = Bubble::new(
            text,
            now + priority.duration(),
            priority,
            self.dpi,
            &self.store.settings,
            self.media.background.as_ref(),
            self.bubble_font(),
            self.work_area,
        )?;
        if priority == Priority::Dream && self.store.settings.speech_always_visible {
            if let Some(previous) = self.bubble.take().filter(|b| b.priority != Priority::Dream) {
                self.last_line = Some(previous.text);
            }
        }
        self.bubble = Some(bubble);
        self.floating_speech.invalidate();
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_lines_keep_priority_and_a_new_interaction_rearms_the_away_line() {
        let mut companion = Companion::default();
        let now = Instant::now();
        companion.interact(now);
        let due = now + Duration::from_secs(1800);
        let away = speech_lines::contextual(12, true, 0.).unwrap();
        assert_ne!(companion.line(due - Duration::from_secs(1), &[]), away);
        assert_eq!(companion.line(due, &["自己的台词".into()]), "自己的台词");
        assert_eq!(companion.line(due, &[]), away);
        assert_ne!(companion.line(due + Duration::from_secs(600), &[]), away);
        companion.interact(due);
        assert_eq!(companion.line(due + Duration::from_secs(1800), &[]), away);
    }

    #[test]
    fn dream_schedule_starts_after_thirty_seconds_and_repeats_every_ninety() {
        let now = Instant::now();
        assert_eq!(
            dream_action(now, None),
            (now + Duration::from_secs(30), false)
        );
        let pending = now + Duration::from_secs(5);
        assert_eq!(dream_action(now, Some(pending)), (pending, false));
        assert_eq!(
            dream_action(now, Some(now)),
            (now + Duration::from_secs(90), true)
        );
        assert_eq!(
            dream_action(now, Some(now - Duration::from_secs(1))),
            (now + Duration::from_secs(90), true)
        );
    }
}
