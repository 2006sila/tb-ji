use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{POINT, RECT};

#[path = "gait.rs"]
mod gait;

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

    fn gait(&self) -> Option<GaitWalk> {
        match self.walk.map(|walk| walk.kind) {
            Some(WalkKind::Gait(gait)) => Some(gait),
            _ => None,
        }
    }
}

struct Leg {
    start: Instant,
    from: POINT,
    to: POINT,
}

#[derive(Clone, Copy)]
enum WalkKind {
    Legacy { clip: usize },
    Gait(GaitWalk),
}

#[derive(Clone, Copy)]
struct GaitWalk {
    dir: i32,
    clips: [usize; 3],
    phase: gait::Phase,
    cycles: u32,
    cycle: u32,
    /// Window scale from canvas pixels to on-screen pixels for this leg.
    factor: f64,
    from: POINT,
    started: bool,
    wait_since: Instant,
}

impl GaitWalk {
    fn clip(&self) -> usize {
        self.clips[self.phase.index()]
    }

    fn owns(&self, clip: usize) -> bool {
        clip == self.clip()
    }

    fn next_clip(&self, idle: usize) -> usize {
        match self.phase {
            gait::Phase::In if self.cycles == 0 => self.clips[2],
            gait::Phase::In => self.clips[1],
            gait::Phase::Loop if self.cycle + 1 < self.cycles => self.clips[1],
            gait::Phase::Loop => self.clips[2],
            gait::Phase::Out => idle,
        }
    }

    /// Moves to the following phase clip. Returns `false` when the exit clip
    /// finished and the leg is over.
    fn advance(&mut self, now: Instant) -> bool {
        match self.phase {
            gait::Phase::In if self.cycles == 0 => self.phase = gait::Phase::Out,
            gait::Phase::In => {
                self.phase = gait::Phase::Loop;
                self.cycle = 0;
            }
            gait::Phase::Loop if self.cycle + 1 < self.cycles => self.cycle += 1,
            gait::Phase::Loop => self.phase = gait::Phase::Out,
            gait::Phase::Out => return false,
        }
        self.started = false;
        self.wait_since = now;
        true
    }
}

#[derive(Clone, Copy)]
struct Walk {
    kind: WalkKind,
    start: Instant,
    from: POINT,
    to: POINT,
    started: bool,
}

impl Walk {
    fn current_clip(&self) -> usize {
        match self.kind {
            WalkKind::Legacy { clip } => clip,
            WalkKind::Gait(gait) => gait.clip(),
        }
    }

    fn legacy_clip(&self) -> Option<usize> {
        match self.kind {
            WalkKind::Legacy { clip } => Some(clip),
            WalkKind::Gait(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Run {
    profile: Profile,
    end: Option<Instant>,
    /// Direction of the latest leg, used to alternate sides in a continuous run.
    last_dir: Option<i32>,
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

    /// Clip the coordinated video walk wants on screen right now. During the
    /// three-phase gait this is the current phase clip even while the next one
    /// is being prepared, so the held clip and the hand-off target stay in sync.
    pub(super) fn desired_wander_clip(&self) -> Option<usize> {
        if let Some(walk) = self.wander.walk {
            if matches!(walk.kind, WalkKind::Gait(_)) {
                return Some(walk.current_clip());
            }
        }
        self.wander_clip()
    }

    pub(super) fn gait_active(&self) -> bool {
        self.wander.gait().is_some()
    }

    fn clip_in_flight(&self, clip: usize) -> bool {
        self.displayed
            .as_ref()
            .is_some_and(|(shown, _)| *shown == Some(clip))
            || self
                .pending
                .is_some_and(|(_, pending)| pending == Some(clip))
            || self.queued == Some(clip)
            || self
                .active
                .as_ref()
                .is_some_and(|active| active.clip == Some(clip))
    }

    /// Whether `clip` is one of the six internal bundled walk segments.
    pub(super) fn is_builtin_walk_clip(&self, clip: usize) -> bool {
        self.catalog
            .actions
            .get(clip)
            .is_some_and(|action| action.internal())
    }

    /// Whether `clip` is a video-walk clip that the wander state machine owns.
    /// A manually played `march` is deliberately not a walk unless the video
    /// walk itself holds it; the six internal gait segments always count.
    pub(super) fn is_walk_clip(&self, clip: usize) -> bool {
        self.is_builtin_walk_clip(clip)
            || (self.store.settings.video_walk
                && self.wander_clip() == Some(clip)
                && (self.held_clip_active(clip) || self.catalog.bindings.wander == Some(clip)))
    }

    /// Resolves all six built-in segments once per leg. A missing manifest
    /// entry, disabled clip or missing media file falls back to the historical
    /// single-clip march path; nothing here runs per frame.
    fn gait_clips(&self) -> Option<[[usize; 3]; 2]> {
        let mut clips = [[0usize; 3]; 2];
        for (side, dir) in [1i32, -1].into_iter().enumerate() {
            for phase in gait::Phase::ALL {
                let index = self.catalog.index_by_id(gait::id(dir, phase))?;
                let action = &self.catalog.actions[index];
                if !action.enabled() || !action.source.path.is_file() {
                    return None;
                }
                clips[side][phase.index()] = index;
            }
        }
        Some(clips)
    }

    fn gait_factor(&self, clip: usize) -> f64 {
        let action = &self.catalog.actions[clip];
        let size = (self.size() * u32::from(action.options.scale) + 50) / 100;
        f64::from(size) / gait::CANVAS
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
        if let WalkKind::Gait(gait) = walk.kind {
            if !gait.owns(clip) {
                return Ok(());
            }
            if !gait.started {
                let now = Instant::now();
                let mut updated = gait;
                updated.started = true;
                walk.kind = WalkKind::Gait(updated);
                walk.started = true;
                self.wander.walk = Some(walk);
                // The first frame clears the startup grace period; the next
                // wakeup only guards the continuous-run deadline.
                self.wander.next = self
                    .wander
                    .run
                    .as_ref()
                    .and_then(|run| run.end)
                    .filter(|&end| end > now);
            }
            // Travel is measured from the leg origin, so rounding never
            // accumulates across phases or repeated loop clips.
            let travel = gait::travel(gait.dir, gait.phase, gait.cycle, gait.cycles, pts, total);
            let offset = (travel * gait.factor * f64::from(gait.dir)).round() as i32;
            let mut foot = POINT {
                x: gait.from.x.saturating_add(offset),
                y: gait.from.y,
            };
            // Shrinking, DPI changes or a monitor edge change can move the
            // usable work area mid-leg: clamp against the live geometry.
            let body = self.body(Some(clip), None);
            let rel_left = body.left - self.foot.x;
            let rel_right = body.right - self.foot.x;
            let min_x = self.work_area.left - rel_left;
            let max_x = (self.work_area.right - rel_right).max(min_x);
            foot.x = foot.x.clamp(min_x, max_x);
            if foot.x != self.foot.x || foot.y != self.foot.y {
                self.wander.moved = true;
                self.move_to(foot)?;
                self.dirty = true;
            }
            return Ok(());
        }
        let WalkKind::Legacy { clip: legacy } = walk.kind else {
            return Ok(());
        };
        if legacy != clip {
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
        if !self
            .wander
            .walk
            .is_some_and(|walk| walk.legacy_clip() == Some(clip))
        {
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

    /// Clip that follows `clip` in the active three-phase gait. During playback
    /// this also predicts what `predecode_next_action` should prepare, so the
    /// successor is ready before the current clip ends.
    pub(super) fn next_gait_action(&self, clip: usize, idle: usize) -> Option<usize> {
        let walk = self.wander.walk?;
        let WalkKind::Gait(gait) = walk.kind else {
            return None;
        };
        gait.owns(clip).then(|| gait.next_clip(idle))
    }

    /// Advances the gait state after the current phase clip finished playing.
    /// Returns the next phase clip, or `None` once the exit clip finished and
    /// the pet is pausing or done with this leg.
    pub(super) fn gait_clip_finished(&mut self, clip: usize, now: Instant) -> Option<usize> {
        let mut walk = self.wander.walk?;
        let WalkKind::Gait(mut gait) = walk.kind else {
            return None;
        };
        if !gait.owns(clip) {
            return None;
        }
        let next = gait.next_clip(self.catalog.idle);
        if !gait.advance(now) {
            let Some(run) = self.wander.run else {
                self.cancel_wander();
                return None;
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
            return None;
        }
        walk.kind = WalkKind::Gait(gait);
        self.wander.walk = Some(walk);
        // Wake at the hand-off grace deadline even if no decoder event arrives.
        self.wander.next = Some(now + WALK_START_TIMEOUT);
        Some(next)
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
                clip.is_none_or(|id| {
                    id == self.catalog.idle
                        || Some(id) == wander_clip
                        || self.is_builtin_walk_clip(id)
                })
            })
        {
            self.cancel_wander();
            return Ok(());
        }
        if let Some(walk) = self.wander.walk {
            match walk.kind {
                WalkKind::Legacy { clip: clip_index } => {
                    // Disabling video walk, removing or disabling the clip, or
                    // switching the bound clip all cancel the synchronized walk.
                    // A clip that never delivers a frame is cancelled after the
                    // startup grace period.
                    let alive = self.store.settings.video_walk
                        && wander_clip == Some(clip_index)
                        && self.catalog.actions[clip_index].enabled();
                    let showing = self.clip_in_flight(clip_index);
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
                        self.end_video_walk(clip_index);
                    }
                    return Ok(());
                }
                WalkKind::Gait(gait) => {
                    let alive = self.store.settings.video_walk
                        && self.catalog.bindings.wander.is_none()
                        && self.can_play_action()
                        && self.catalog.actions[gait.clip()].enabled();
                    if !alive {
                        self.cancel_wander();
                        return Ok(());
                    }
                    let expected = gait.clip();
                    let in_flight = self.clip_in_flight(expected);
                    if !gait.started {
                        // A segment selected for hand-off must deliver its first
                        // frame within the same grace period as the leg opener.
                        if now >= gait.wait_since + WALK_START_TIMEOUT {
                            self.cancel_wander();
                            return Ok(());
                        }
                    } else if !in_flight {
                        // The displayed clip vanished without a natural finish
                        // (for example an external request replaced it).
                        self.cancel_wander();
                        return Ok(());
                    }
                    // Keep scheduled wakeups from spinning between frames. The
                    // continuous-run deadline is evaluated after the exit clip.
                    if self.wander.next.is_some_and(|deadline| deadline <= now) {
                        self.wander.next = if gait.started {
                            self.wander
                                .run
                                .as_ref()
                                .and_then(|run| run.end)
                                .filter(|&end| end > now)
                        } else {
                            Some(gait.wait_since + WALK_START_TIMEOUT)
                        };
                    }
                    return Ok(());
                }
            }
        }
        if wander_clip.is_some_and(|id| clip == Some(Some(id))) && self.wander.leg.is_none() {
            // Wait for the action handoff instead of waking in a tight loop on
            // a pause deadline that has already passed.
            self.wander.next = self.wander.next.filter(|&deadline| now < deadline);
            return Ok(());
        }
        if clip
            .flatten()
            .is_some_and(|id| self.is_builtin_walk_clip(id))
            && self.wander.leg.is_none()
        {
            // The exit clip ended and its idle frame is on the way; preserve a
            // future pause delay but never spin on one that already passed.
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
                last_dir: None,
            }
        });
        let profile = run.profile;
        let next_step = run.wake_by(now + STEP);
        let walk_start_deadline = run.wake_by(now + WALK_START_TIMEOUT);
        // The bundled three-phase gait takes over when video walking is on,
        // unless the user explicitly bound a wander clip. Any missing segment
        // keeps the historical single-clip path (march or the bound clip).
        let gait_clips = (self.store.settings.video_walk && self.catalog.bindings.wander.is_none())
            .then(|| self.gait_clips())
            .flatten();
        // Keep the edge and bottom pins until the synchronized walk can play.
        if self.store.settings.video_walk
            && gait_clips.is_none()
            && (wander_clip.is_none() || !self.can_play_action())
        {
            self.finish_wander(now);
            return Ok(());
        }
        if gait_clips.is_some() && !self.can_play_action() {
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
        if self.store.settings.video_walk {
            if let Some(clips) = gait_clips {
                return self.start_gait_leg(now, clips, profile, dx, dy);
            }
            // Explicit bindings.wander, or the bundled march fallback when the
            // six gait segments are unavailable, keep the single-clip walk.
            let Some(clip) = wander_clip else {
                self.finish_wander(now);
                return Ok(());
            };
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
                kind: WalkKind::Legacy { clip },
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

    /// Starts one bidirectional video leg: entry clip, whole loop cycles, exit
    /// clip. Fails over to an in-place march when neither side has room for a
    /// complete leg so a cramped work area never slides the pet in place.
    fn start_gait_leg(
        &mut self,
        now: Instant,
        clips: [[usize; 3]; 2],
        profile: Profile,
        dx: i32,
        dy: i32,
    ) -> Result<()> {
        let probe = clips[0][0];
        let factor = self.gait_factor(probe);
        let body = self.body(Some(probe), None);
        let room_right = f64::from((self.work_area.right - body.right).max(0));
        let room_left = f64::from((body.left - self.work_area.left).max(0));
        let sampled = if dx < 0 {
            -1
        } else if dx > 0 {
            1
        } else if dy >= 0 {
            1
        } else {
            -1
        };
        let alternate = self
            .wander
            .run
            .as_ref()
            .and_then(|run| run.last_dir)
            .map(|dir| -dir);
        let preferred = alternate.unwrap_or(sampled);
        let Some(plan) = gait::plan_leg(
            preferred,
            room_right,
            room_left,
            f64::from(profile.distance),
            factor,
        ) else {
            return self.start_stationary_march(now);
        };
        let dir = plan.dir;
        let chosen = clips[if dir > 0 { 0 } else { 1 }];
        let from = self.foot;
        let to = POINT {
            x: from
                .x
                .saturating_add((f64::from(dir) * plan.total_px).round() as i32),
            y: from.y,
        };
        if let Some(run) = self.wander.run.as_mut() {
            run.last_dir = Some(dir);
        }
        self.wander.walk = Some(Walk {
            kind: WalkKind::Gait(GaitWalk {
                dir,
                clips: chosen,
                phase: gait::Phase::In,
                cycles: plan.cycles,
                cycle: 0,
                factor,
                from,
                started: false,
                wait_since: now,
            }),
            start: now,
            from,
            to,
            started: false,
        });
        self.wander.next = Some(now + WALK_START_TIMEOUT);
        self.dirty = true;
        Ok(())
    }

    fn start_stationary_march(&mut self, now: Instant) -> Result<()> {
        let Some(clip) = self
            .catalog
            .index_by_id(MARCH_CLIP)
            .filter(|&clip| self.catalog.actions[clip].enabled())
        else {
            self.finish_wander(now);
            return Ok(());
        };
        let foot = self.foot;
        self.wander.walk = Some(Walk {
            kind: WalkKind::Legacy { clip },
            start: now,
            from: foot,
            to: foot,
            started: false,
        });
        self.wander.next = self
            .wander
            .run
            .as_ref()
            .map(|run| run.wake_by(now + WALK_START_TIMEOUT));
        self.dirty = true;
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
            last_dir: None,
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

    #[test]
    fn gait_runs_full_cycles_then_exits_and_repeats_for_longer_legs() {
        let now = Instant::now();
        let clips = [10, 11, 12];
        let mut gait = GaitWalk {
            dir: 1,
            clips,
            phase: gait::Phase::In,
            cycles: 3,
            cycle: 0,
            factor: 1.0,
            from: POINT { x: 100, y: 300 },
            started: true,
            wait_since: now,
        };
        assert_eq!(gait.next_clip(0), 11);
        assert!(gait.advance(now));
        assert_eq!(gait.phase, gait::Phase::Loop);
        // Three complete loop clips play before the exit clip: the current
        // clip stays 11 for all three cycles, while the prefetched successor
        // is [loop, loop, exit] = [11, 11, 12].
        let mut prefetched = Vec::new();
        for expected_cycle in 0..3 {
            assert_eq!((gait.cycle, gait.clip()), (expected_cycle, 11));
            prefetched.push(gait.next_clip(0));
            assert!(gait.advance(now));
        }
        assert_eq!(prefetched, vec![11, 11, 12]);
        assert_eq!(
            (gait.phase, gait.cycle, gait.clip()),
            (gait::Phase::Out, 2, 12)
        );
        assert_eq!(gait.next_clip(0), 0);
        assert!(!gait.advance(now));
    }

    #[test]
    fn gait_rejects_foreign_clips_and_one_cycle_enters_exit_immediately() {
        let now = Instant::now();
        let mut gait = GaitWalk {
            dir: -1,
            clips: [20, 21, 22],
            phase: gait::Phase::In,
            cycles: 1,
            cycle: 0,
            factor: 0.7,
            from: POINT { x: 500, y: 300 },
            started: false,
            wait_since: now,
        };
        assert!(!gait.owns(21));
        assert!(gait.owns(20));
        assert_eq!(gait.next_clip(2), 21);
        gait.advance(now);
        assert_eq!(gait.next_clip(2), 22);
        assert!(gait.advance(now));
        assert_eq!((gait.phase, gait.next_clip(2)), (gait::Phase::Out, 2));
    }

    #[test]
    fn zero_loop_legs_feed_entry_directly_into_exit() {
        let now = Instant::now();
        let mut gait = GaitWalk {
            dir: 1,
            clips: [30, 31, 32],
            phase: gait::Phase::In,
            cycles: 0,
            cycle: 0,
            factor: 1.0,
            from: POINT { x: 200, y: 300 },
            started: true,
            wait_since: now,
        };
        assert_eq!(gait.next_clip(0), 32);
        assert!(gait.advance(now));
        assert_eq!((gait.phase, gait.cycle), (gait::Phase::Out, 0));
        assert_eq!(gait.next_clip(0), 0);
        assert!(!gait.advance(now));
    }
}
