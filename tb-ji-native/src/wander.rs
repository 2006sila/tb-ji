use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{POINT, RECT};

use crate::{config::Settings, panel, sample, Pet, Result};

pub(super) const MODES: [(&str, &str); 7] = [
    ("quiet", "安静"),
    ("occasional", "偶尔走动"),
    ("active", "活跃"),
    ("custom1", "自定义 1"),
    ("custom2", "自定义 2"),
    ("custom3", "自定义 3"),
    ("custom", "自定义（旧配置）"),
];
pub(super) const DURATIONS: [u64; 5] = [5, 10, 30, 60, 0];
const FIRST_DELAY: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(30);
const MARCH_CLIP: &str = "march";
const MARCH_DURATION: Duration = Duration::from_millis(6_500);
const WALK_LEAD: Duration = Duration::from_millis(800);
const WALK_TAIL: Duration = Duration::from_millis(1_700);
// A walk clip that never presents its first frame (missing media, a rejected
// import or a disabled action) must not keep the pet busy forever.
const WALK_START_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub min: u64,
    pub max: u64,
    pub distance: i32,
    pub edge: bool,
    pub continuous: bool,
    pub duration: u64,
    pub movement: u64,
    pub pause: u64,
}

fn legacy_key(key: &str) -> String {
    let (first, rest) = key.split_at(1);
    format!("wander{}{rest}", first.to_ascii_uppercase())
}

fn number(value: Option<&Value>, default: u64, min: u64, max: u64) -> u64 {
    value.and_then(Value::as_f64).map_or(default, |value| {
        value.round().clamp(min as f64, max as f64) as u64
    })
}

impl Settings {
    pub(super) fn wander_mode(&self) -> usize {
        self.other
            .get("wanderMode")
            .and_then(Value::as_str)
            .and_then(|mode| MODES.iter().position(|(id, _)| *id == mode))
            .unwrap_or(1)
    }

    pub(super) fn wander_profile(&self) -> Profile {
        let mode = self.wander_mode();
        let custom = if (3..6).contains(&mode) {
            self.other
                .get("wanderCustomProfiles")
                .and_then(|profiles| profiles.get(MODES[mode].0))
        } else {
            None
        };
        let value = |key: &str, legacy: &str| {
            let inherited = if mode <= 3 || mode == 6 {
                self.other.get(legacy)
            } else {
                None
            };
            custom.and_then(|profile| profile.get(key)).or(inherited)
        };
        let (min, max, distance) = match mode {
            0 => (300, 720, 110),
            1 => (120, 360, 190),
            2 => (45, 150, 280),
            _ => (
                number(
                    value("minDelaySeconds", "wanderMinDelaySeconds"),
                    120,
                    30,
                    3600,
                ),
                number(
                    value("maxDelaySeconds", "wanderMaxDelaySeconds"),
                    360,
                    60,
                    7200,
                ),
                number(value("distancePx", "wanderDistancePx"), 190, 40, 500) as i32,
            ),
        };
        let duration = value(
            "continuousDurationSeconds",
            "wanderContinuousDurationSeconds",
        )
        .and_then(Value::as_f64)
        .map(f64::round)
        .and_then(|value| {
            DURATIONS
                .into_iter()
                .find(|seconds| *seconds as f64 == value)
        })
        .unwrap_or(10);
        Profile {
            min,
            max: max.max(min),
            distance,
            edge: value("edgeMode", "wanderEdgeMode").and_then(Value::as_str)
                == Some("stay-on-edge"),
            continuous: value("continuousEnabled", "wanderContinuousEnabled")
                .and_then(Value::as_bool)
                == Some(true),
            duration,
            movement: number(
                value("moveDurationSeconds", "wanderMoveDurationSeconds"),
                1,
                1,
                30,
            ),
            pause: number(value("pauseSeconds", "wanderPauseSeconds"), 0, 0, 10),
        }
    }

    fn change_wander_profile(&mut self, key: &str, value: Value) {
        let mode = self.wander_mode();
        if (3..6).contains(&mode) {
            let profiles = self
                .other
                .entry("wanderCustomProfiles".into())
                .or_insert_with(|| json!({}));
            if !profiles.is_object() {
                *profiles = json!({});
            }
            let profile = &mut profiles[MODES[mode].0];
            if !profile.is_object() {
                *profile = json!({});
            }
            profile[key] = value;
        } else {
            self.other.insert(legacy_key(key), value);
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub next: Option<Instant>,
    leg: Option<Leg>,
    walk: Option<Walk>,
    run: Option<Run>,
    moved: bool,
}

impl State {
    pub(super) fn motion_start(&self) -> Option<Instant> {
        // A video walk is active as soon as its target is planned: the clip must
        // be selected and held while the decoder prepares its first frame.
        if let Some(walk) = &self.walk {
            return Some(walk.start);
        }
        self.leg
            .as_ref()
            .and_then(|leg| (leg.from.x != leg.to.x || leg.from.y != leg.to.y).then_some(leg.start))
    }
}

struct Leg {
    start: Instant,
    from: POINT,
    to: POINT,
}

#[derive(Clone, Copy)]
struct Walk {
    clip: usize,
    start: Instant,
    from: POINT,
    to: POINT,
    started: bool,
}

#[derive(Clone, Copy)]
struct Run {
    profile: Profile,
    end: Option<Instant>,
}

impl Run {
    fn continues(&self, next: Instant) -> bool {
        self.profile.continuous && self.end.is_none_or(|end| next < end)
    }

    fn wake_by(&self, deadline: Instant) -> Instant {
        self.end.map_or(deadline, |end| deadline.min(end))
    }
}

fn target(from: POINT, body: RECT, area: RECT, dx: i32, dy: i32, edge: bool) -> POINT {
    let left = area.left - body.left;
    let top = area.top - body.top;
    let right = (area.right - body.right).max(left);
    let bottom = (area.bottom - body.bottom).max(top);
    let (mut x, mut y) = (dx.clamp(left, right), dy.clamp(top, bottom));
    if edge {
        let limits = [left, right, top, bottom];
        let side = limits
            .into_iter()
            .enumerate()
            .min_by_key(|(_, gap)| gap.abs())
            .unwrap()
            .0;
        if side < 2 {
            x = limits[side];
        } else {
            y = limits[side];
        }
        if (x, y) == (0, 0) {
            if side < 2 {
                y = (-dy).clamp(top, bottom);
            } else {
                x = (-dx).clamp(left, right);
            }
        }
    } else if (x, y) == (0, 0) {
        x = (-dx).clamp(left, right);
        y = (-dy).clamp(top, bottom);
    }
    POINT {
        x: from.x + x,
        y: from.y + y,
    }
}

impl Pet {
    /// The clip used to animate the current wander leg. A user-bound wander
    /// clip always wins; otherwise enabling the video-walk setting borrows the
    /// bundled marching clip. With the setting off this is exactly the old
    /// `bindings.wander` look-up.
    pub(super) fn wander_clip(&self) -> Option<usize> {
        if !self.store.settings.video_walk {
            return self.catalog.bindings.wander;
        }
        if let Some(clip) = self.catalog.bindings.wander {
            return self.catalog.actions[clip].enabled().then_some(clip);
        }
        self.catalog
            .index_by_id(MARCH_CLIP)
            .filter(|&clip| self.catalog.actions[clip].enabled())
    }

    pub(super) fn cancel_wander(&mut self) {
        if self.wander.moved {
            self.record_position();
            self.changed();
        }
        self.dirty |= self.wander.leg.is_some() || self.wander.walk.is_some();
        self.wander = State::default();
    }

    /// Moves the pet from the planned walk origin to its target strictly by the
    /// clip's own timestamps: the first `WALK_LEAD` is spent standing, the last
    /// `WALK_TAIL` holds the target, and the middle is a linear horizontal
    /// interpolation. Because `pts` is media time, a faster playback rate moves
    /// the pet proportionally faster without changing this function.
    pub(super) fn walk_frame(
        &mut self,
        clip: usize,
        pts: i64,
        total: Option<Duration>,
    ) -> Result<()> {
        let Some(mut walk) = self.wander.walk else {
            return Ok(());
        };
        if walk.clip != clip {
            return Ok(());
        }
        if !walk.started {
            walk.started = true;
            self.wander.walk = Some(walk);
            // The first frame clears the startup timeout. A continuous run
            // still needs its own wakeup, even when the decoder has no frame due.
            self.wander.next = self.wander.run.as_ref().unwrap().end;
        }
        // Every decoded clip declares its duration. The bundled marching clip is
        // the fallback for a custom clip whose container omits one.
        let total = total.unwrap_or(MARCH_DURATION);
        // The authored march clip leaves 0.8 s to set off and 1.7 s to settle.
        // Shorter bound clips keep the same proportions instead of waiting in
        // place for margins longer than the clip itself.
        let ratio = (total.as_secs_f64() / MARCH_DURATION.as_secs_f64()).min(1.);
        let lead = WALK_LEAD.mul_f64(ratio);
        let tail = WALK_TAIL.mul_f64(ratio);
        let pts = Duration::from_micros(pts.max(0) as u64);
        let progress = if pts <= lead || walk.from.x == walk.to.x {
            0.
        } else if pts >= total - tail {
            1.
        } else {
            let travel = total - lead - tail;
            (pts - lead).as_secs_f64() / travel.as_secs_f64()
        };
        let x = walk.from.x + ((f64::from(walk.to.x - walk.from.x) * progress).round() as i32);
        let foot = POINT { x, y: walk.from.y };
        if foot.x != self.foot.x || foot.y != self.foot.y {
            self.wander.moved = true;
            self.move_to(foot)?;
            self.dirty = true;
        }
        Ok(())
    }

    /// Finishes a normally completed walk clip. Interrupted walks have already
    /// cleared their state, so a late `finish_clip` cannot schedule a second
    /// pause or move the pet again.
    pub(super) fn end_video_walk(&mut self, clip: usize) {
        if !self.wander.walk.is_some_and(|walk| walk.clip == clip) {
            return;
        }
        let now = Instant::now();
        let Some(run) = self.wander.run else {
            self.cancel_wander();
            return;
        };
        let pause_end = now + Duration::from_secs(run.profile.pause);
        let deadline_reached = run.end.is_some_and(|end| now >= end);
        if !deadline_reached && run.continues(pause_end) {
            self.cancel_wander();
            self.wander.run = Some(run);
            self.wander.next = Some(pause_end);
        } else {
            self.finish_wander(now);
        }
    }

    pub(super) fn wander_tick(&mut self, now: Instant) -> Result<()> {
        let clip = self.displayed.as_ref().map(|(clip, _)| *clip);
        let wander_clip = self.wander_clip();
        // Peek hiding is deliberately not a reason to cancel: cancelling resets
        // `next`, which starves the schedule while the pet stays half-hidden, and
        // it would truncate a leg that is already walking. The due time keeps
        // counting down and the next leg starts at it, waking the projection.
        if !self.store.settings.wander_enabled
            || !self.visible
            || self.store.settings.click_through
            || self.store.settings.follow_mouse
            || self.drag.is_some()
            || self.physics.flying()
            || self.rest.resting()
            || self.focus_pending()
            || self.recycle.pending()
            || self.drop_count != 0
            || self.press.is_some()
            || !clip.is_some_and(|clip| {
                clip.is_none_or(|id| id == self.catalog.idle || Some(id) == wander_clip)
            })
        {
            self.cancel_wander();
            return Ok(());
        }
        if let Some(walk) = self.wander.walk {
            // Disabling video walk, removing or disabling the clip, or switching
            // the bound clip all cancel the synchronized walk. A clip that never
            // delivers a frame is cancelled after the startup grace period.
            let alive = self.store.settings.video_walk
                && wander_clip == Some(walk.clip)
                && self.catalog.actions[walk.clip].enabled();
            let showing = self
                .displayed
                .as_ref()
                .is_some_and(|(shown, _)| *shown == Some(walk.clip))
                || self
                    .pending
                    .is_some_and(|(_, clip)| clip == Some(walk.clip))
                || self.queued == Some(walk.clip)
                || self
                    .active
                    .as_ref()
                    .is_some_and(|active| active.clip == Some(walk.clip));
            let run_ended = self
                .wander
                .run
                .as_ref()
                .unwrap()
                .end
                .is_some_and(|end| now >= end);
            if !alive
                || (walk.started && !showing)
                || (!walk.started && now >= walk.start + WALK_START_TIMEOUT)
                || run_ended
            {
                self.end_video_walk(walk.clip);
            }
            return Ok(());
        }
        if wander_clip.is_some_and(|id| clip == Some(Some(id))) && self.wander.leg.is_none() {
            // Wait for the action handoff instead of waking in a tight loop on
            // a pause deadline that has already passed.
            self.wander.next = self.wander.next.filter(|&deadline| now < deadline);
            return Ok(());
        }
        let first_step = if self.wander.run.is_some() {
            now
        } else {
            now + FIRST_DELAY
        };
        if now < *self.wander.next.get_or_insert(first_step) {
            return Ok(());
        }

        let clip = clip.flatten();
        if let Some(leg) = &self.wander.leg {
            let run = self.wander.run.as_ref().unwrap();
            let sampled_at = run.end.map_or(now, |end| now.min(end));
            let progress = (sampled_at.duration_since(leg.start).as_secs_f64()
                / run.profile.movement as f64)
                .min(1.);
            let eased = 1. - (1. - progress).powi(3);
            let interpolate = |from, to| from + (f64::from(to - from) * eased).round() as i32;
            let foot = POINT {
                x: interpolate(leg.from.x, leg.to.x),
                y: interpolate(leg.from.y, leg.to.y),
            };
            let pause_end = now + Duration::from_secs(run.profile.pause);
            let continues = run.continues(pause_end);
            let deadline_reached = run.end.is_some_and(|end| now >= end);
            let next_step = run.wake_by(now + STEP);
            self.wander.moved |= foot.x != self.foot.x || foot.y != self.foot.y;
            self.move_to(foot)?;
            self.dirty = true;
            if deadline_reached {
                self.finish_wander(now);
            } else if progress < 1. {
                self.wander.next = Some(next_step);
            } else if continues {
                self.wander.leg = None;
                self.wander.next = Some(pause_end);
            } else {
                self.finish_wander(now);
            }
            return Ok(());
        }

        if self
            .wander
            .run
            .as_ref()
            .and_then(|run| run.end)
            .is_some_and(|end| now >= end)
        {
            self.finish_wander(now);
            return Ok(());
        }
        let run = self.wander.run.get_or_insert_with(|| {
            let profile = self.store.settings.wander_profile();
            Run {
                profile,
                end: (profile.continuous && profile.duration != 0)
                    .then(|| now + Duration::from_secs(profile.duration)),
            }
        });
        let profile = run.profile;
        let next_step = run.wake_by(now + STEP);
        let walk_start_deadline = run.wake_by(now + WALK_START_TIMEOUT);
        // Keep the edge and bottom pins until the synchronized walk can play.
        if self.store.settings.video_walk && (wander_clip.is_none() || !self.can_play_action()) {
            self.finish_wander(now);
            return Ok(());
        }
        if self.store.settings.landed_edge.take().is_some() {
            self.changed();
        }
        if std::mem::take(&mut self.store.settings.bottom_pinned) {
            self.changed();
            if let Some(panel) = &self.panel {
                panel.refresh(&self.store.settings, self.fixed_pixels.is_none());
            }
        }

        let (x, y, _) = sample();
        let displacement =
            |unit: f64| ((2. * unit - 1.) * f64::from(profile.distance)).round() as i32;
        let (dx, dy) = (displacement(x), displacement(y));
        if let Some(clip) = wander_clip.filter(|_| self.store.settings.video_walk) {
            let mut to = target(
                self.foot,
                self.body(Some(clip), None),
                self.work_area,
                dx,
                0,
                false,
            );
            to.y = self.foot.y;
            if self.store.settings.mirror_on_move && to.x != self.foot.x {
                self.moving_left = to.x < self.foot.x;
                self.place_in_work_area()?;
                to = target(
                    self.foot,
                    self.body(Some(clip), None),
                    self.work_area,
                    dx,
                    0,
                    false,
                );
                to.y = self.foot.y;
                self.dirty = true;
                self.wander.moved = true;
            }
            self.wander.walk = Some(Walk {
                clip,
                start: now,
                from: self.foot,
                to,
                started: false,
            });
            self.wander.next = Some(walk_start_deadline);
            self.dirty = true;
            return Ok(());
        }
        let mut to = target(
            self.foot,
            self.body(clip, None),
            self.work_area,
            dx,
            dy,
            profile.edge,
        );
        if self.store.settings.mirror_on_move && to.x != self.foot.x {
            self.moving_left = to.x < self.foot.x;
            // Mirroring can change the body offset around the same feet.
            self.place_in_work_area()?;
            to = target(
                self.foot,
                self.body(clip, None),
                self.work_area,
                dx,
                dy,
                profile.edge,
            );
            self.dirty = true;
            self.wander.moved = true;
        }
        self.wander.leg = Some(Leg {
            start: now,
            from: self.foot,
            to,
        });
        self.dirty = true;
        self.wander.next = Some(next_step);
        Ok(())
    }

    fn finish_wander(&mut self, now: Instant) {
        let profile = self.wander.run.as_ref().unwrap().profile;
        let (_, _, delay) = sample();
        let delay = profile.min + ((profile.max - profile.min) as f64 * delay).round() as u64;
        self.cancel_wander();
        self.wander.next = Some(now + Duration::from_secs(delay));
    }

    pub(super) fn wander_field(&mut self, field: i32, value: isize) {
        let settings = &mut self.store.settings;
        let profile = settings.wander_profile();
        let (key, value) = match field {
            panel::WANDER_ENABLED => {
                settings.wander_enabled = value != 0;
                return self.wander_changed();
            }
            panel::WANDER_MODE => {
                if let Some((id, _)) = MODES.get(value as usize) {
                    settings.other.insert("wanderMode".into(), json!(id));
                    self.wander_changed();
                }
                return;
            }
            panel::WANDER_EDGE => (
                "edgeMode",
                json!(if value == 1 { "stay-on-edge" } else { "free" }),
            ),
            panel::WANDER_CONTINUOUS => ("continuousEnabled", json!(value != 0)),
            panel::WANDER_DURATION => {
                let Some(duration) = DURATIONS.get(value as usize) else {
                    return;
                };
                ("continuousDurationSeconds", json!(duration))
            }
            panel::WANDER_MIN => ("minDelaySeconds", json!(value.clamp(30, 3600))),
            panel::WANDER_MAX => (
                "maxDelaySeconds",
                json!(value.clamp(profile.min.max(60) as isize, 7200)),
            ),
            panel::WANDER_DISTANCE => ("distancePx", json!(value.clamp(40, 500))),
            panel::WANDER_MOVEMENT => ("moveDurationSeconds", json!(value.clamp(1, 30))),
            panel::WANDER_PAUSE => ("pauseSeconds", json!(value.clamp(0, 10))),
            _ => unreachable!("unexpected wander control"),
        };
        settings.change_wander_profile(key, value);
        if field == panel::WANDER_MIN {
            let minimum = settings.wander_profile().min;
            if minimum > profile.max {
                settings.change_wander_profile("maxDelaySeconds", json!(minimum));
            }
        }
        self.wander_changed();
    }

    fn wander_changed(&mut self) {
        self.cancel_wander();
        self.changed();
        if let Some(panel) = &self.panel {
            panel.refresh_wander(&self.store.settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_presets_and_distinct_legacy_profiles() {
        let mut settings: Settings = serde_json::from_value(json!({
            "wanderMode":"custom", "wanderMinDelaySeconds":310, "wanderMaxDelaySeconds":180,
            "wanderEdgeMode":"stay-on-edge", "wanderCustomProfiles":{"custom2":{"distancePx":410}}
        }))
        .unwrap();
        let legacy = settings.wander_profile();
        assert_eq!((legacy.min, legacy.max, legacy.edge), (310, 310, true));
        settings.other.insert("wanderMode".into(), json!("custom1"));
        assert_eq!(settings.wander_profile().min, 310);
        settings.other.insert("wanderMode".into(), json!("custom2"));
        assert_eq!(
            (
                settings.wander_profile().distance,
                settings.wander_profile().min
            ),
            (410, 120)
        );
        settings.change_wander_profile("distancePx", json!(360));
        settings.other.insert("wanderMode".into(), json!("quiet"));
        let quiet = settings.wander_profile();
        assert_eq!(
            (quiet.min, quiet.max, quiet.distance, quiet.edge),
            (300, 720, 110, true)
        );
        settings.other.insert("wanderMode".into(), json!("custom2"));
        assert_eq!(settings.wander_profile().distance, 360);
    }

    #[test]
    fn constrains_negative_monitor_coordinates_and_edge_motion() {
        let from = POINT { x: -110, y: 140 };
        let body = RECT {
            left: -160,
            right: -60,
            top: 40,
            bottom: 140,
        };
        let area = RECT {
            left: -200,
            right: 0,
            top: 20,
            bottom: 180,
        };
        let free = target(from, body, area, 190, -190, false);
        assert_eq!((free.x, free.y), (-50, 120));
        let edge = target(from, body, area, -190, 190, true);
        assert_eq!((edge.x, edge.y), (-150, 120));
    }

    #[test]
    fn continuous_deadline_includes_the_pause() {
        let now = Instant::now();
        let mut run = Run {
            profile: Settings::default().wander_profile(),
            end: None,
        };
        assert!(!run.continues(now));
        run.profile.continuous = true;
        assert!(run.continues(now + Duration::from_secs(600)));
        run.end = Some(now + Duration::from_secs(5));
        assert!(run.continues(now + Duration::from_secs(4)));
        assert!(!run.continues(now + Duration::from_secs(5)));
        let last_second = now + Duration::from_secs(4);
        assert_eq!(run.wake_by(last_second + STEP), last_second + STEP);
        assert_eq!(
            run.wake_by(last_second + WALK_START_TIMEOUT),
            now + Duration::from_secs(5)
        );
    }
}
