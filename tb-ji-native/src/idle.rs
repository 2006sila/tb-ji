use std::{
    io, mem,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

use crate::{
    idle_motion::{self, Motion, Pose},
    idle_phase::Phase,
    work_edge::Edge,
    Pet,
};

const INPUT_POLL: Duration = Duration::from_millis(100);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const SLEEP_FRAME_INTERVAL: Duration = Duration::from_millis(66);

#[derive(Default)]
pub(super) struct State {
    pub next: Option<Instant>,
    pub frame: Option<Instant>,
    phase: Phase,
    started: Option<Instant>,
    last_activity: Option<Instant>,
    edge: Option<Edge>,
    manual_sleep: bool,
    input_unavailable: bool,
}

impl State {
    pub(super) fn resting(&self) -> bool {
        self.phase != Phase::Awake
    }

    pub(super) fn sleeping(&self) -> bool {
        self.phase == Phase::Sleeping
    }

    pub(super) fn snapped(&self) -> bool {
        self.edge.is_some()
    }

    // Sleep only projects the painted window. The foot used for saving and dragging stays put.
    pub(super) fn offset(&self, body: RECT, area: RECT) -> POINT {
        self.edge
            .map_or(POINT::default(), |edge| edge.offset(body, area))
    }
}

fn input_elapsed() -> io::Result<Duration> {
    let mut input = LASTINPUTINFO {
        cbSize: mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut input) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let elapsed = unsafe { GetTickCount() }.wrapping_sub(input.dwTime);
    Ok(Duration::from_millis(u64::from(elapsed)))
}

impl Pet {
    fn set_idle_phase(&mut self, phase: Phase, now: Instant) {
        if self.rest.phase == phase {
            return;
        }
        if phase != Phase::Awake {
            self.cancel_wander();
        }
        self.rest.phase = phase;
        self.rest.started = (phase != Phase::Awake).then_some(now);
        self.rest.edge = None;
        self.rest.frame = None;
        self.dirty = true;
    }

    pub(super) fn reset_idle(&mut self, now: Instant) {
        self.rest.manual_sleep = false;
        self.set_idle_phase(Phase::Awake, now);
        self.rest.next = None;
    }

    pub(super) fn wake_idle(&mut self, now: Instant) {
        if self.store.settings.idle_state_enabled {
            self.rest.last_activity = Some(now);
            self.reset_idle(now);
        }
    }

    pub(super) fn toggle_sleep(&mut self, now: Instant) {
        if self.rest.sleeping() {
            self.wake_idle(now);
        } else if self.visible
            && self.store.settings.idle_state_enabled
            && !self.store.settings.follow_mouse
        {
            self.rest.manual_sleep = true;
            self.set_idle_phase(Phase::Sleeping, now);
        }
    }

    pub(super) fn idle_tick(&mut self, now: Instant) {
        if !self.visible
            || !self.store.settings.idle_state_enabled
            || self.store.settings.follow_mouse
        {
            self.reset_idle(now);
            return;
        }
        if self.recycle.pending() || self.drop_count != 0 {
            self.wake_idle(now);
            return;
        }
        let Some((clip, _)) = self.displayed.as_ref() else {
            return;
        };
        if self.drag.is_some() || self.press.is_some() {
            self.rest.next = None;
            self.rest.frame = None;
            return;
        }
        let clip = *clip;
        if self.rest.next.is_none_or(|due| now >= due) {
            self.rest.next = Some(now + INPUT_POLL);
            let sample = (!self.rest.manual_sleep).then(input_elapsed);
            match sample {
                Some(Ok(elapsed)) => {
                    self.rest.input_unavailable = false;
                    let elapsed = self
                        .rest
                        .last_activity
                        .map_or(elapsed, |at| elapsed.min(now.saturating_duration_since(at)));
                    let settings = &self.store.settings;
                    let phase = self.rest.phase.sample(
                        elapsed,
                        Duration::from_secs_f64(settings.idle_delay_seconds),
                        Duration::from_secs_f64(settings.sleep_delay_seconds),
                        settings.idle_wake_on_input,
                    );
                    self.set_idle_phase(phase, now);
                }
                Some(Err(error)) if !self.rest.input_unavailable => {
                    self.rest.input_unavailable = true;
                    eprintln!("无法读取系统空闲时间：{error}");
                }
                Some(Err(_)) | None => {}
            }
            let settings = &self.store.settings;
            if self.rest.sleeping() && settings.idle_snap_enabled && !settings.click_through {
                if self.rest.edge.is_none() {
                    self.rest.edge = Some(Edge::nearest(self.body(clip, None), self.work_area));
                    self.dirty = true;
                }
            } else if self.rest.edge.take().is_some() {
                self.dirty = true;
            }
        }
        let sleeping_pose = self.rest.sleeping() && !self.sleep_video_on_screen();
        let animated = sleeping_pose
            || (self.rest.resting() && self.media.avatar_showing && !self.desktop.peek.is_hidden());
        if animated {
            if self.rest.frame.is_none_or(|due| now >= due) {
                let interval = if sleeping_pose {
                    SLEEP_FRAME_INTERVAL
                } else {
                    FRAME_INTERVAL
                };
                self.rest.frame = Some(now + interval);
                self.dirty = true;
            }
        } else {
            self.rest.frame = None;
        }
    }

    pub(super) fn idle_pose(&self, now: Instant) -> Option<Pose> {
        if self.drag.is_some()
            || self.desktop.peek.is_hidden()
            || self.catalog.bindings.wander.is_some_and(|clip| {
                self.held_clip_active(clip)
                    && self
                        .displayed
                        .as_ref()
                        .is_some_and(|(shown, _)| *shown == Some(clip))
            })
        {
            return None;
        }
        if self.sleep_video_on_screen() {
            return None;
        }
        let (motion, start) = match self.rest.phase {
            Phase::Sleeping => (Motion::Sleep, self.rest.started?),
            Phase::Idle if self.media.avatar_showing => (Motion::Idle, self.rest.started?),
            Phase::Awake => (Motion::Wander, self.wander.motion_start()?),
            Phase::Idle => return None,
        };
        Some(idle_motion::pose(
            motion,
            now.saturating_duration_since(start),
        ))
    }
}

pub(super) fn pose_rect(body: RECT, dpi: u32, pose: Pose) -> RECT {
    let width = body.right - body.left;
    let height = body.bottom - body.top;
    let new_width = (f64::from(width) * pose.scale_x).round() as i32;
    let new_height = (f64::from(height) * pose.scale_y).round() as i32;
    let left = body.left + (width - new_width) / 2;
    let bottom = body.bottom + (pose.down * f64::from(dpi) / 96.).round() as i32;
    RECT {
        left,
        top: bottom - new_height,
        right: left + new_width,
        bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_projects_to_one_nearest_work_area_edge() {
        let area = RECT {
            left: -900,
            top: -100,
            right: -100,
            bottom: 600,
        };
        for (x, y, expected) in [
            (-880, 200, (-20, 0)),
            (-270, 200, (20, 0)),
            (-600, -85, (0, -15)),
            (-600, 440, (0, 10)),
        ] {
            let body = RECT {
                left: x,
                top: y,
                right: x + 150,
                bottom: y + 150,
            };
            let state = State {
                edge: Some(Edge::nearest(body, area)),
                ..Default::default()
            };
            let offset = state.offset(body, area);
            assert_eq!((offset.x, offset.y), expected);
            let awake = State::default().offset(body, area);
            assert_eq!((awake.x, awake.y), (0, 0));
        }
    }
}
