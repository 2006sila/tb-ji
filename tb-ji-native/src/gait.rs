//! Timing and foot travel of the bundled bidirectional walk segments.
//!
//! Every segment keeps the character in the middle of a 640 px canvas, so the
//! window has to travel by however far her planted foot slides backwards in
//! the clip. Measurements are stored in canvas pixels for the bundled 640 px
//! clips and scaled to the on-screen character size at playback time.

use std::time::Duration;

pub(super) const CANVAS: f64 = 640.0;
pub(super) const FPS: u32 = 24;

/// Segment ID for one direction and phase, reusing the catalog's single list
/// of built-in internal walk clips.
pub(super) fn id(dir: i32, phase: Phase) -> &'static str {
    let side = if dir > 0 { 0 } else { 3 };
    crate::motion::BUILTIN_WALK_IDS[side + phase.index()]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    In,
    Loop,
    Out,
}

impl Phase {
    pub(super) const ALL: [Phase; 3] = [Phase::In, Phase::Loop, Phase::Out];

    pub(super) fn index(self) -> usize {
        match self {
            Phase::In => 0,
            Phase::Loop => 1,
            Phase::Out => 2,
        }
    }
}

/// Forward travel of one segment as `(frame, canvas_px)` keyframes. Linear
/// interpolation between keys follows the planted-foot speed measured from the
/// source clip; a flat prefix or suffix represents frames spent standing,
/// turning or settling without covering ground.
#[derive(Clone, Copy)]
pub(super) struct Segment {
    pub frames: f64,
    pub keys: &'static [(f64, f64)],
}

impl Segment {
    pub(super) fn duration(self) -> Duration {
        Duration::from_secs_f64(self.frames / f64::from(FPS))
    }

    pub(super) fn total(self) -> f64 {
        self.keys.last().map_or(0.0, |&(_, px)| px)
    }

    /// Forward travel in canvas pixels at a frame timestamp. `pts` is media
    /// time inside this segment; frame `i` is shown at `i / 24` seconds, so the
    /// curve is sampled on the clip's original frame grid. Switching to the next
    /// clip presents frame `N` of the curve together with the next pose, which
    /// keeps the window speed continuous across segment hand-offs.
    pub(super) fn displacement(self, pts: i64, total: Option<Duration>) -> f64 {
        let total = total.unwrap_or_else(|| self.duration());
        let span = total.as_micros() as f64;
        let progress = if span <= 0.0 {
            1.0
        } else {
            (pts.max(0) as f64 / span).clamp(0.0, 1.0)
        };
        self.at(progress * self.frames)
    }

    fn at(self, frame: f64) -> f64 {
        let keys = self.keys;
        let Some((&(first_frame, first_px), rest)) = keys.split_first() else {
            return 0.0;
        };
        if frame <= first_frame {
            return first_px;
        }
        let mut previous = (first_frame, first_px);
        for &next in rest {
            if frame <= next.0 {
                let (from_frame, from_px) = previous;
                let span = next.0 - from_frame;
                if span <= 0.0 {
                    return next.1;
                }
                return from_px + (next.1 - from_px) * ((frame - from_frame) / span);
            }
            previous = next;
        }
        previous.1
    }
}

// Measured from the bundled right/left clips (24 fps frames, support-foot
// back-slide converted to 640-canvas pixels). Kept in one place so re-trimming
// a clip only touches these tables.
//
// Right: entry 50 frames starts in idle pose A, holds/turns in place for
// frames 0..36, then walks from frame 37 with a slower first step, reaching
// 83.0 px by frame 50. Loop 32 frames, one full cycle (two steps) = 281.6 px.
// Exit 50 frames; walks 11 frames = 96.8 px, then settles in place for 39 frames.
//
// Left: entry 60 frames starts in pose A, holds/turns in place for frames
// 0..39, pivots 27.6 px over frames 40..49, holds while swinging the next foot
// over frames 49..57, then takes a steady step to 55.1 px by frame 60. Loop 33
// frames, one full cycle = 316.8 px. Exit 50 frames; walks 9 frames = 86.4 px,
// then settles in place for 41 frames.
//
// The flat entry prefixes keep the window still while she stands and turns in
// place, so the walk never starts by cutting straight into a side-facing pose.
pub(super) const RIGHT: [Segment; 3] = [
    Segment {
        frames: 50.0,
        keys: &[
            (0.0, 0.0),
            (37.0, 0.0),
            (38.0, 8.9),
            (39.0, 10.7),
            (40.0, 16.0),
            (41.0, 19.6),
            (42.0, 26.7),
            (43.0, 31.1),
            (44.0, 37.3),
            (45.0, 42.7),
            (46.0, 53.3),
            (47.0, 60.7),
            (48.0, 68.1),
            (49.0, 75.6),
            (50.0, 83.0),
        ],
    },
    Segment {
        frames: 32.0,
        keys: &[(0.0, 0.0), (32.0, 281.6)],
    },
    Segment {
        frames: 50.0,
        keys: &[(0.0, 0.0), (11.0, 96.8)],
    },
];
pub(super) const LEFT: [Segment; 3] = [
    Segment {
        frames: 60.0,
        keys: &[
            (0.0, 0.0),
            (39.0, 0.0),
            (40.0, 0.9),
            (41.0, 2.7),
            (42.0, 5.3),
            (43.0, 8.0),
            (44.0, 12.4),
            (45.0, 16.0),
            (46.0, 23.1),
            (47.0, 25.8),
            (48.0, 27.6),
            (57.0, 27.6),
            (58.0, 36.4),
            (59.0, 44.4),
            (60.0, 55.1),
        ],
    },
    Segment {
        frames: 33.0,
        keys: &[(0.0, 0.0), (33.0, 316.8)],
    },
    Segment {
        frames: 50.0,
        keys: &[(0.0, 0.0), (9.0, 86.4)],
    },
];

pub(super) fn segments(dir: i32) -> &'static [Segment; 3] {
    if dir > 0 {
        &RIGHT
    } else {
        &LEFT
    }
}

#[cfg(test)]
fn segment(dir: i32, phase: Phase) -> Segment {
    segments(dir)[phase.index()]
}

/// Forward travel in canvas pixels at a media timestamp of the current phase.
/// Completed phases before the current one contribute their full measured
/// travel, and each completed loop cycle contributes one full stride.
pub(super) fn travel(
    dir: i32,
    phase: Phase,
    cycle: u32,
    cycles: u32,
    pts: i64,
    total: Option<Duration>,
) -> f64 {
    let segments = segments(dir);
    let entry = segments[0].total();
    let stride = segments[1].total();
    let current = segments[phase.index()].displacement(pts, total);
    match phase {
        Phase::In => current,
        Phase::Loop => entry + f64::from(cycle) * stride + current,
        Phase::Out => entry + f64::from(cycles) * stride + current,
    }
}

/// One planned travel leg. `total_px` is in screen pixels at the character's
/// current displayed size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LegPlan {
    pub dir: i32,
    pub cycles: u32,
    pub total_px: f64,
}

/// Plans a complete leg (entry, whole walk cycles, exit) that fits within
/// `room` on the chosen side. Zero loop cycles are allowed, matching a short
/// distance with just entry+exit. Distances are approximated to whole stride
/// cycles; the leg never exceeds the available room. `preferred` (the
/// alternating direction of a continuous run, or the sampled direction) is
/// kept whenever it can hold entry+exit; the opposite direction is tried only
/// when it cannot fit at all, so reversing wins over marching in place.
pub(super) fn plan_leg(
    preferred: i32,
    room_right: f64,
    room_left: f64,
    target_px: f64,
    factor: f64,
) -> Option<LegPlan> {
    let plan_for = |dir: i32| -> Option<u32> {
        let segments = segments(dir);
        let unit = (segments[0].total() + segments[2].total()) * factor;
        let stride = segments[1].total() * factor;
        if stride <= 0.5 {
            return None;
        }
        let room = (if dir > 0 { room_right } else { room_left }) - 0.5;
        if room + 1e-9 < unit {
            return None;
        }
        let desired = (((target_px - unit) / stride).round() as i64).max(0) as u32;
        let fit = ((room - unit) / stride + 1e-9).floor().max(0.0);
        let fit = fit.min(f64::from(u32::MAX) as f64) as u32;
        Some(desired.min(fit))
    };
    // Keep the preferred (alternating) direction whenever it can hold a full
    // entry+exit leg; reverse only when it cannot fit at all.
    let (dir, cycles) = if let Some(cycles) = plan_for(preferred) {
        (preferred, cycles)
    } else if let Some(cycles) = plan_for(-preferred) {
        (-preferred, cycles)
    } else {
        return None;
    };
    let segments = segments(dir);
    let unit = (segments[0].total() + segments[2].total()) * factor;
    let stride = segments[1].total() * factor;
    Some(LegPlan {
        dir,
        cycles,
        total_px: unit + f64::from(cycles) * stride,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last_pts(segment: Segment) -> i64 {
        Duration::from_secs_f64((segment.frames - 1.0) / f64::from(FPS)).as_micros() as i64
    }

    #[test]
    fn every_segment_starts_at_zero_and_stays_monotonic() {
        for dir in [1, -1] {
            for phase in Phase::ALL {
                let segment = segment(dir, phase);
                let total = segment.duration();
                assert_eq!(segment.displacement(0, Some(total)), 0.0);
                let mut previous = 0.0;
                let frames = segment.frames as i64;
                for frame in 0..frames {
                    let pts =
                        (Duration::from_secs_f64(frame as f64 / f64::from(FPS))).as_micros() as i64;
                    let value = segment.displacement(pts, Some(total));
                    assert!(value + 1e-6 >= previous, "{dir} {phase:?} frame {frame}");
                    assert!(value <= segment.total() + 1e-6);
                    previous = value;
                }
                // The final frame matches the source pose; the next clip's
                // first frame presents the remaining one-frame step. Measured
                // per-frame curves can end on a slightly longer step than the
                // widest internal one, but never on a jump of a whole stride.
                let last = segment.displacement(last_pts(segment), Some(total));
                let boundary = segment.total() - last;
                assert!(boundary >= -1e-6 && boundary <= segment.total() * 0.25 + 0.01);
                // A timestamp at or past the clip end clamps to the measured travel.
                assert!(
                    (segment.displacement(total.as_micros() as i64, Some(total)) - segment.total())
                        .abs()
                        < 1e-6
                );
                assert!(
                    (segment.displacement(i64::MAX / 2, Some(total)) - segment.total()).abs()
                        < 1e-6
                );
            }
            let stride = segment(dir, Phase::Loop).total();
            assert!(stride > 40.0, "loop stride must be visible");
            let full = travel(dir, Phase::Out, 0, 2, 0, None);
            assert!((full - (segment(dir, Phase::In).total() + 2.0 * stride)).abs() < 1e-6);
        }
    }

    #[test]
    fn steady_walking_segments_keep_their_measured_frame_speed() {
        // Loop clips walk at 8.8 px per 24 fps frame right, 9.6 left.
        for direction in [1, -1] {
            let speed = if direction > 0 { 8.8 } else { 9.6 };
            let looping = segment(direction, Phase::Loop);
            assert!((looping.total() / looping.frames - speed).abs() < 1e-6);
        }
        // Entries keep pose A and turn in place without sliding the window.
        for (direction, hold, turned, end) in [
            (1, 37.0, 44.0, (49.0, 75.6)),
            (-1, 40.0, 46.0, (59.0, 44.4)),
        ] {
            let entry = segment(direction, Phase::In);
            assert_eq!(entry.displacement(0, None), 0.0);
            for frame in [1.0, hold - 1.0] {
                let pts = Duration::from_secs_f64(frame / f64::from(FPS)).as_micros() as i64;
                assert_eq!(entry.displacement(pts, None), 0.0);
            }
            let moving = Duration::from_secs_f64(turned / f64::from(FPS)).as_micros() as i64;
            assert!(entry.displacement(moving, None) > 0.0);
            let last = Duration::from_secs_f64(end.0 / f64::from(FPS)).as_micros() as i64;
            assert!((entry.displacement(last, None) - end.1).abs() < 1e-2);
        }
        // The exit walks for its first 11/9 frames and then settles without sliding.
        let right_out = segment(1, Phase::Out);
        let settled = Duration::from_secs_f64(20.0 / 24.0).as_micros() as i64;
        assert!((right_out.displacement(settled, None) - 96.8).abs() < 1e-6);
        let left_out = segment(-1, Phase::Out);
        let left_settled = Duration::from_secs_f64(20.0 / 24.0).as_micros() as i64;
        assert!((left_out.displacement(left_settled, None) - 86.4).abs() < 1e-6);
    }

    #[test]
    fn timestamps_are_microseconds_and_mid_clip_travel_is_partial() {
        let loop_segment = segment(1, Phase::Loop);
        let total = loop_segment.duration();
        let mid = loop_segment.displacement(500_000, Some(total));
        assert!(mid > 0.36 * loop_segment.total() && mid < 0.39 * loop_segment.total());
        // Half a second of a 32-frame loop covers 12 of its 32 frames. Compare
        // on the same microsecond clock the playback code receives, since the
        // 1/3 microsecond truncation of as_micros() is visible at 1e-6 px.
        let expected = loop_segment.total() * (500_000.0 / total.as_micros() as f64);
        assert!((mid - expected).abs() < 0.001);
        // Supplying no container duration falls back to the same 24 fps clock.
        assert!((loop_segment.displacement(500_000, None) - expected).abs() < 0.001);
        // While she holds pose A and turns, the entry covers no ground; once
        // walking starts, the sampled curve stays partial instead of jumping
        // to the whole clip (the old seconds/microseconds mix-up jumped).
        let entry = segment(1, Phase::In);
        let total = entry.duration();
        assert_eq!(entry.displacement(250_000, Some(total)), 0.0);
        let walking = Duration::from_secs_f64(40.0 / 24.0).as_micros() as i64;
        let partial = entry.displacement(walking, Some(total));
        assert!((partial - 16.0).abs() < 0.05);
        assert!(partial < entry.total() * 0.5);
    }

    #[test]
    fn loop_travel_advances_one_stride_per_completed_cycle() {
        let dir = 1;
        let stride = segment(dir, Phase::Loop).total();
        let entry = segment(dir, Phase::In).total();
        let mid = (segment(dir, Phase::Loop).duration() / 3).as_micros() as i64;
        for cycle in 0..4 {
            let start_of_cycle = entry + f64::from(cycle) * stride;
            assert!((travel(dir, Phase::Loop, cycle, 4, 0, None) - start_of_cycle).abs() < 1e-6);
            let partial = travel(dir, Phase::Loop, cycle, 4, mid, None);
            assert!(partial > start_of_cycle && partial < start_of_cycle + stride);
        }
        let out_end = travel(dir, Phase::Out, 0, 3, 0, None);
        assert!((out_end - (entry + 3.0 * stride)).abs() < 1e-6);
    }

    #[test]
    fn a_short_distance_takes_the_nearest_fitting_cycle_count() {
        let unit = segment(1, Phase::In).total() + segment(1, Phase::Out).total();
        let stride = segment(1, Phase::Loop).total();
        let step = |target: f64| plan_leg(1, 4000.0, 4000.0, target, 1.0).unwrap();
        // A short target skips the loop entirely: entry feeds straight into exit.
        assert_eq!(step(10.0).cycles, 0);
        assert!((step(10.0).total_px - unit).abs() < 1e-6);
        assert_eq!(step(unit + stride).cycles, 1);
        assert_eq!(step(unit + stride * 1.6).cycles, 2);
        assert_eq!(step(unit + stride * 3.4).cycles, 3);
        let capped = plan_leg(1, 4000.0, 0.0, 5000.0, 1.0).unwrap();
        assert!(capped.cycles > 3);
        assert!(capped.total_px <= 3999.5 + 1e-6);
        assert!((capped.total_px - (unit + f64::from(capped.cycles) * stride)).abs() < 1e-6);
        let none = step(10.0);
        let three = step(unit + stride * 3.4);
        assert!(three.total_px > none.total_px * 2.0);
        // The plan honours the nearest whole cycle count.
        for target in [
            unit + stride * 0.4,
            unit + stride * 1.4,
            unit + stride * 2.5,
            unit + stride * 4.49,
        ] {
            let plan = step(target);
            assert!((plan.total_px - target).abs() <= stride * 0.5 + 1e-6);
        }
        // Longer distances never collapse back to the same cycle count.
        assert!(step(unit + stride * 8.0).cycles > step(unit + stride * 2.0).cycles);
    }

    #[test]
    fn boundary_truncates_preferred_direction_and_reverses_only_when_blocked() {
        let factor = 0.7;
        let right = |dir: i32, phase: Phase| segment(dir, phase).total() * factor;
        let unit = right(1, Phase::In) + right(1, Phase::Out);
        let stride = right(1, Phase::Loop);
        // Exactly room for two cycles on the right: the request for five is truncated.
        let room = unit + 2.0 * stride + 2.0;
        let plan = plan_leg(1, room, 0.0, unit + 5.0 * stride, factor).unwrap();
        assert_eq!((plan.dir, plan.cycles), (1, 2));
        assert!(plan.total_px <= room + 1e-6);
        // Preferred keeps fitting even when the opposite side has more room.
        let short_right = unit + stride + 1.0;
        let kept = plan_leg(1, short_right, 100_000.0, unit + 4.0 * stride, factor).unwrap();
        assert_eq!((kept.dir, kept.cycles), (1, 1));
        // A wall on the right flips the leg to the left, using the left gait's
        // own entry/exit/stride measurements.
        let left_unit = right(-1, Phase::In) + right(-1, Phase::Out);
        let left_stride = right(-1, Phase::Loop);
        let flipped = plan_leg(1, 0.0, 100_000.0, left_unit + 3.0 * left_stride, factor).unwrap();
        assert_eq!((flipped.dir, flipped.cycles), (-1, 3));
        assert!((flipped.total_px - (left_unit + 3.0 * left_stride)).abs() < 1e-6);
    }

    #[test]
    fn no_room_on_either_side_plans_no_leg() {
        let factor = 0.7;
        let unit = (segment(1, Phase::In).total() + segment(1, Phase::Out).total()) * factor;
        let left_unit = (segment(-1, Phase::In).total() + segment(-1, Phase::Out).total()) * factor;
        let stride = segment(1, Phase::Loop).total() * factor;
        // Even a zero-loop leg needs entry+exit room.
        let tiny = unit.min(left_unit) - 1.0;
        assert_eq!(plan_leg(1, tiny, tiny, 190.0, factor), None);
        // Entry+exit alone fits on the left: reverse instead of falling back.
        let plan = plan_leg(1, tiny, 100_000.0, 10.0, factor).unwrap();
        assert_eq!((plan.dir, plan.cycles), (-1, 0));
        // Preferred fits entry+exit only, so it is used without loops.
        let preferred = plan_leg(1, unit + 2.0, 100_000.0, unit + 3.0 * stride, factor).unwrap();
        assert_eq!((preferred.dir, preferred.cycles), (1, 0));
    }
}
