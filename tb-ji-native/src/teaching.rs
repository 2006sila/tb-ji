use crate::{
    coach::Coach,
    focus::Phase,
    hints::{self, Skill},
    Pet, Priority, Result,
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

const AWAY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(super) struct Teaching {
    coach: Coach,
    step: usize,
    waved: bool,
    pub showing: bool,
    pending: Option<(Skill, Instant)>,
    away: Option<Instant>,
    pub due: Option<Instant>,
}

impl Teaching {
    pub fn pause(&mut self) {
        self.coach.hide();
        self.showing = false;
    }
    pub fn interact(&mut self, now: Instant) {
        self.away = Some(now + AWAY);
    }
}

fn today() -> u32 {
    let mut date = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut date) };
    u32::from(date.wYear) * 10000 + u32::from(date.wMonth) * 100 + u32::from(date.wDay)
}

impl Pet {
    pub(super) fn tutorial_step(&mut self, step: usize) {
        if self.teaching.showing && self.teaching.step == step {
            self.advance_tutorial(false);
        }
    }

    pub(super) fn advance_tutorial(&mut self, skip: bool) {
        if !self.teaching.showing {
            return;
        }
        if skip || self.teaching.step == 4 {
            self.teaching.pause();
            self.store.settings.tutorial_pending = false;
            self.teaching.interact(Instant::now());
            self.changed();
        } else {
            self.teaching.step += 1;
        }
        self.dirty = true;
    }

    pub(super) fn replay_tutorial(&mut self) -> Result<()> {
        self.save_and_close_settings();
        if self.panel.is_some() {
            return Ok(());
        }
        self.teaching = Teaching::default();
        self.store.settings.tutorial_pending = true;
        self.changed();
        self.refresh_fullscreen()?;
        self.dirty = true;
        Ok(())
    }

    pub(super) fn mastered(&mut self, skill: Skill) {
        if hints::learn(&mut self.store.settings, skill) {
            self.changed();
        }
    }

    pub(super) fn offer_hint(&mut self, skill: Skill) {
        if self.store.settings.daily_tips && !self.store.settings.tutorial_pending {
            let now = Instant::now();
            self.teaching.pending = Some((skill, now + Duration::from_secs(60)));
            self.teaching.due = Some(now + Duration::from_secs(6));
        }
    }

    fn teaching_allowed(&self) -> bool {
        self.visible
            && !self.rest.resting()
            && !self.desktop.peek.is_hidden()
            && self.store.settings.focus_session.state == Phase::Idle
            && !self.recycle.pending()
            && self.drop_count == 0
            && self.panel.is_none()
            && !self.floating_speech.dragging()
            && !self.sleep_video_on_screen()
    }

    pub(super) fn teaching_tick(&mut self, now: Instant) -> Result<()> {
        if self.store.settings.tutorial_pending {
            self.greeting = None;
            if let Some((clip, _)) = self.displayed.as_ref().filter(|_| self.teaching_allowed()) {
                let body = self.body(*clip, None);
                self.teaching.coach.show(
                    self.hwnd,
                    body,
                    self.work_area,
                    self.dpi,
                    self.store.settings.settings_studio,
                    self.teaching.step,
                )?;
                let visible = self.teaching.coach.visible();
                self.dirty |= self.teaching.showing != visible;
                self.teaching.showing = visible;
                if !visible {
                    return Ok(());
                }
                if self.teaching.step == 0 && !self.teaching.waved {
                    self.teaching.waved = true;
                    self.tutorial_wave()?;
                }
            } else if self.teaching.showing {
                self.teaching.pause();
                self.dirty = true;
            }
            return Ok(());
        }
        if self.teaching.due.is_some_and(|due| now < due) {
            return Ok(());
        }
        if self.teaching.due.take().is_none() && self.teaching.pending.is_none() {
            if !self.teaching.away.is_some_and(|due| now >= due) {
                return Ok(());
            }
            self.teaching.away = Some(now + AWAY);
        }
        if !self.store.settings.daily_tips
            || !self.visible
            || self.rest.sleeping()
            || self
                .teaching
                .pending
                .is_some_and(|(_, expires)| now >= expires)
        {
            self.teaching.pending = None;
            return Ok(());
        }
        if !self.teaching_allowed()
            || !self.ready_for_binding(false)
            || !self.can_say(now, Priority::Ambient)
            || self.bubble.as_ref().is_some_and(|b| now < b.timer)
        {
            return Ok(());
        }
        let event = self.teaching.pending.take().map(|(skill, _)| skill);
        let day = today();
        if let Some((skill, text)) = hints::pick(&self.store.settings, day, event) {
            self.say(text, now, Priority::Ambient)?;
            hints::learn(&mut self.store.settings, skill);
            self.store.settings.last_tip_day = day;
            self.changed();
        }
        Ok(())
    }
}
