use std::time::Instant;

use windows_sys::Win32::Foundation::POINT;

use crate::{
    focus::{self, Phase},
    panel, Pet, Result,
};

#[derive(Default)]
pub(super) struct Modes {
    quiet_was_visible: Option<bool>,
}

impl Modes {
    pub(super) fn quiet(&self) -> bool {
        self.quiet_was_visible.is_some()
    }
}

impl Pet {
    pub(super) fn toggle_quiet(&mut self) -> Result<()> {
        if let Some(was_visible) = self.modes.quiet_was_visible.take() {
            if was_visible {
                self.show()?;
            }
        } else {
            let was_visible = self.visible;
            if was_visible {
                self.stop()?;
            }
            self.modes.quiet_was_visible = Some(was_visible);
        }
        self.refresh_system();
        Ok(())
    }

    pub(super) fn reveal(&mut self) -> Result<()> {
        self.modes.quiet_was_visible = None;
        self.refresh_system();
        self.show()
    }

    pub(super) fn recover_pet(&mut self) -> Result<()> {
        let now = Instant::now();
        self.cancel_drag()?;
        self.settle_throw()?;
        self.cancel_wander();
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
            Some(0) if self.visible => self.stop(),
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
