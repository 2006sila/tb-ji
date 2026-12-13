use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use crate::{panel, scene::Bubble, speech_lines, Pet, Result};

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
    pub(super) fn speech_tick(&mut self, now: Instant) -> Result<()> {
        if !self.visible {
            self.speech_at = None;
            self.dream_at = None;
            return Ok(());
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
            let line = speech_lines::choose(&settings.custom_lines, false, crate::sample().0);
            if self.can_say(now, Priority::Ambient) {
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
