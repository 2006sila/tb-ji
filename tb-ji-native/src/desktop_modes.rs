use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND,
};

use windows_sys::Win32::Foundation::POINT;

use crate::{
    focus::{self, Phase},
    panel, Pet, Result,
};

#[derive(Default)]
pub(super) struct Modes {
    quiet: bool,
    manually_hidden: bool,
    fullscreen: bool,
    override_hide: bool,
    suspended: bool,
    restore_sleep: bool,
    welcome: bool,
    battery: crate::battery::Battery,
    pub check_at: Option<Instant>,
}

impl Modes {
    pub(super) fn sample_battery(&mut self) -> Option<crate::battery::Event> {
        let (plugged, percent) = crate::battery_monitor::read()?;
        self.battery.sample(plugged, percent)
    }

    pub(super) fn quiet(&self) -> bool {
        self.quiet
    }

    fn should_show(&self) -> bool {
        !self.manually_hidden
            && !self.quiet()
            && !self.suspended
            && (!self.fullscreen || self.override_hide)
    }
}

#[cfg(test)]
mod tests {
    use super::Modes;

    #[test]
    fn leaving_fullscreen_only_restores_a_requested_pet() {
        let mut m = Modes {
            fullscreen: true,
            ..Modes::default()
        };
        assert!(!m.should_show());
        m.suspended = true;
        m.fullscreen = false;
        assert!(!m.should_show());
        m.suspended = false;
        assert!(m.should_show());
        m.manually_hidden = true;
        m.quiet = true;
        assert!(!m.should_show());
        m.quiet = false;
        assert!(!m.should_show());
    }

    #[test]
    fn explicit_reveal_overrides_fullscreen_but_not_suspend_or_quiet() {
        let mut m = Modes {
            fullscreen: true,
            override_hide: true,
            ..Modes::default()
        };
        assert!(m.should_show());
        m.quiet = true;
        assert!(!m.should_show());
        m.quiet = false;
        m.suspended = true;
        assert!(!m.should_show());
    }
}

impl Pet {
    pub(super) fn refresh_fullscreen(&mut self) -> Result<()> {
        let enabled = self.store.settings.full_screen_hide
            && !self.modes.suspended
            && !self.modes.manually_hidden
            && !self.modes.quiet();
        self.modes.fullscreen = enabled && crate::fullscreen::foreground_fullscreen();
        if !self.modes.fullscreen {
            self.modes.override_hide = false;
        }
        if self.modes.fullscreen && !self.modes.override_hide {
            self.modes.welcome = false;
        }
        self.modes.check_at = enabled.then(|| Instant::now() + Duration::from_millis(500));
        self.apply_visibility()
    }

    fn apply_visibility(&mut self) -> Result<()> {
        if self.modes.should_show() {
            if !self.visible {
                self.show()?;
                let now = Instant::now();
                if std::mem::take(&mut self.modes.restore_sleep) {
                    self.greeting = None;
                    self.toggle_sleep(now);
                } else {
                    self.wake_idle(now);
                }
            }
        } else if self.visible
            && (self.modes.suspended
                || (self.drag.is_none()
                    && !self.floating_speech.dragging()
                    && !self.recycle.pending()
                    && self.drop_count == 0))
        {
            self.modes.restore_sleep = self.rest.manual_sleep();
            self.stop()?;
        }
        Ok(())
    }

    pub(super) fn sync_environment(&mut self, now: Instant) -> Result<()> {
        if self.modes.check_at.is_some_and(|due| now >= due) {
            self.refresh_fullscreen()?;
        }
        Ok(())
    }

    pub(super) fn power_changed(&mut self, event: u32) -> Result<()> {
        if event == PBT_APMPOWERSTATUSCHANGE {
            // Consume changes even when muted so a later notification cannot replay them.
            if let Some(change) = self.modes.sample_battery() {
                if self.store.settings.battery_reactions
                    && self.visible
                    && self.modes.should_show()
                    && !self.modes.fullscreen
                    && !self.rest.resting()
                    && !self.desktop.peek.is_hidden()
                    && self.drag.is_none()
                    && !self.physics.flying()
                    && !self.recycle.pending()
                    && self.drop_count == 0
                    && !self.focus_pending()
                    && !self.floating_speech.dragging()
                    && !crate::fullscreen::foreground_fullscreen()
                {
                    self.battery_feedback(change, Instant::now())?;
                }
            }
            return Ok(());
        }
        if event == PBT_APMSUSPEND {
            self.modes.suspended = true;
            self.modes.welcome = false;
            self.modes.check_at = None;
            return self.apply_visibility();
        }
        let suspended = std::mem::take(&mut self.modes.suspended);
        if suspended || event == PBT_APMRESUMEAUTOMATIC {
            self.modes.sample_battery();
            self.display_changed()?;
            self.refresh_fullscreen()?;
            self.greeting = None;
            if self.visible && !self.rest.manual_sleep() {
                self.wake_idle(Instant::now());
            }
        }
        // Automatic maintenance wakes are not a user returning to the computer.
        if event != PBT_APMRESUMEAUTOMATIC {
            self.modes.welcome = true;
        }
        Ok(())
    }

    pub(super) fn resume_feedback(&mut self, now: Instant) -> Result<()> {
        if std::mem::take(&mut self.modes.welcome)
            && self.store.settings.resume_greeting
            && self.visible
            && !self.rest.sleeping()
            && !self.recycle.pending()
            && !self.desktop.peek.is_hidden()
            && self.can_say(now, crate::Priority::Ambient)
        {
            self.greeting = None;
            self.companion.reset_greetings();
            self.greet("欢迎回来，休息得怎么样？", now, crate::Priority::Ambient)?;
        }
        Ok(())
    }

    pub(super) fn hide_manually(&mut self) -> Result<()> {
        self.modes.manually_hidden = true;
        self.modes.check_at = None;
        self.modes.restore_sleep = false;
        self.stop()
    }

    pub(super) fn toggle_quiet(&mut self) -> Result<()> {
        if self.modes.quiet() {
            self.modes.quiet = false;
            self.refresh_fullscreen()?;
        } else {
            self.modes.quiet = true;
            self.modes.check_at = None;
            if self.visible {
                self.stop()?;
            }
        }
        self.refresh_system();
        Ok(())
    }

    pub(super) fn reveal(&mut self) -> Result<()> {
        self.modes.quiet = false;
        self.modes.manually_hidden = false;
        self.modes.override_hide = true;
        self.refresh_system();
        self.refresh_fullscreen()
    }

    pub(super) fn recover_pet(&mut self) -> Result<()> {
        let now = Instant::now();
        self.cancel_drag()?;
        self.settle_throw()?;
        self.stop_walk_playback()?;
        self.wake_idle(now);
        self.reset_desktop_effects(now);
        if self.store.settings.follow_mouse {
            self.set_field(panel::FOLLOW, 0)?;
        }
        self.store.settings.landed_edge = None;
        let region = self.work_area;
        let body = self.body(Some(self.catalog.idle), None);
        self.move_to(POINT {
            x: self.foot.x + (region.left + region.right - body.left - body.right) / 2,
            y: self.foot.y + (region.top + region.bottom - body.top - body.bottom) / 2,
        })?;
        self.place_in_work_area()?;
        self.record_position();
        self.changed();
        self.reveal()
    }

    pub(super) fn handle_hotkey(&mut self, id: usize) -> Result<()> {
        match self.hotkeys.slot(id) {
            Some(0) if self.visible => self.hide_manually(),
            Some(0) => self.reveal(),
            Some(1) => self.set_field(panel::THROUGH, 0),
            Some(2) => self.recover_pet(),
            Some(3) => {
                self.focus_tick(Instant::now())?;
                let action = match self.store.settings.focus_session.state {
                    Phase::Idle => focus::START,
                    Phase::Focusing => focus::PAUSE,
                    Phase::Paused => focus::RESUME,
                    Phase::Decision | Phase::Breaking => return Ok(()),
                };
                self.focus_command(action)
            }
            _ => Ok(()),
        }
    }
}
