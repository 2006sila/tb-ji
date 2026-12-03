use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use crate::{panel, scene::Bubble, speech_lines, Pet, Result};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Ambient,
    Drag,
    Click,
    Notice,
}

impl Priority {
    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Ambient => 4200,
            Self::Drag | Self::Click => 1800,
            Self::Notice => 5000,
        })
    }
}

fn interval(minutes: f64) -> Duration {
    Duration::from_secs_f64(minutes * 60.)
}

impl Pet {
    pub(super) fn speech_tick(&mut self, now: Instant) -> Result<()> {
        let settings = &self.store.settings;
        if !self.visible || !settings.speech_enabled || self.rest.sleeping() {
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
            self.say(line, now, Priority::Ambient)?;
        }
        Ok(())
    }

    pub(super) fn say(
        &mut self,
        text: impl Into<Cow<'static, str>>,
        now: Instant,
        priority: Priority,
    ) -> Result<()> {
        let settings = &self.store.settings;
        if !self.visible
            || (priority < Priority::Click && !settings.speech_enabled)
            || self.focus_pending()
            || self
                .bubble
                .as_ref()
                .is_some_and(|bubble| priority < bubble.priority && now < bubble.timer)
        {
            return Ok(());
        }
        self.set_bubble(text.into(), now, priority)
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
        self.bubble = Some(bubble);
        self.floating_speech.invalidate();
        self.dirty = true;
        Ok(())
    }
}
