use std::time::{Duration, Instant};

use crate::{
    press_motion::{Mode, Pose, Sequence},
    Pet,
};

pub(super) const HOLD_DELAY: Duration = Duration::from_millis(140);
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// The archived renderer rolled `Math.floor(Math.random() * 10) + 1`, so random
/// counts keep the 1–10 bound while manual counts reach
/// [`crate::config::PRESS_COUNT_MAX`].
const RANDOM_COUNT_MAX: u32 = 10;

pub(super) struct Animation {
    sequence: Sequence,
    started: Instant,
    pose: Pose,
    pub next: Instant,
}

impl Pet {
    pub(super) fn start_press(&mut self, now: Instant) {
        let settings = &self.store.settings;
        let Some(mut mode) = settings.press_mode() else {
            return;
        };
        let mut squash_count = settings.press_squash_count as u32;
        let mut wobble_count = settings.press_wobble_count as u32;
        if settings.press_random_enabled || settings.press_random_count_enabled {
            let (mode_roll, squash_roll, wobble_roll) = crate::sample();
            let roll =
                |fraction: f64, sides: u32| ((fraction * f64::from(sides)) as u32).min(sides - 1);
            if settings.press_random_enabled {
                mode = Mode::ALL[roll(mode_roll, 3) as usize];
            }
            if settings.press_random_count_enabled {
                squash_count = 1 + roll(squash_roll, RANDOM_COUNT_MAX);
                wobble_count = 1 + roll(wobble_roll, RANDOM_COUNT_MAX);
            }
        }
        let sequence = Sequence::new(
            mode,
            settings.squash_strength / 100.,
            squash_count,
            wobble_count,
            settings.press_squash_speed,
            settings.press_wobble_speed,
            settings.press_combo_speed,
        );
        if let Some(pose) = sequence.pose(Duration::ZERO) {
            self.press = Some(Animation {
                sequence,
                started: now,
                pose,
                next: now,
            });
        }
    }

    pub(super) fn press_pose(&self) -> Option<Pose> {
        if self.drag.as_ref().is_some_and(|drag| drag.held) {
            return Some(Pose::held(self.store.settings.squash_strength / 100.));
        }
        self.physics
            .pose()
            .or_else(|| self.press.as_ref().map(|press| press.pose))
    }

    pub(super) fn press_tick(&mut self, now: Instant) {
        if let Some(drag) = &mut self.drag {
            if drag.hold_at.is_some_and(|due| now >= due) {
                drag.hold_at = None;
                drag.held = true;
                self.dirty = true;
            }
        }
        if let Some(press) = &mut self.press {
            if now >= press.next {
                if let Some(pose) = press
                    .sequence
                    .pose(now.saturating_duration_since(press.started))
                {
                    press.pose = pose;
                    press.next = now + FRAME_INTERVAL;
                } else {
                    self.press = None;
                }
                self.dirty = true;
            }
        }
    }
}
