use std::time::{Duration, Instant};

use crate::emotion::Zone;

const MIN_LEG: i32 = 70;
const MOTION_STEP: i32 = 12;
const MAX_PAUSE: Duration = Duration::from_millis(300);
const MAX_STROKE: Duration = Duration::from_millis(1400);
const COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Stroke {
    trace: Option<Trace>,
    fired_at: Option<Instant>,
}

struct Trace {
    started_at: Instant,
    start_x: i32,
    moved_at: Instant,
    motion_x: i32,
    turn: Option<Turn>,
}

struct Turn {
    direction: i32,
    peak_x: i32,
}

impl Stroke {
    pub(super) fn sample(&mut self, now: Instant, x: i32, y: i32) -> bool {
        if zone(y) != Zone::Head {
            self.clear();
            return false;
        }
        if self.fired_at.is_some_and(|at| now - at < COOLDOWN) {
            return false;
        }
        if self.trace.as_ref().is_some_and(|trace| {
            now - trace.moved_at > MAX_PAUSE || now - trace.started_at > MAX_STROKE
        }) {
            self.clear();
        }
        let trace = self.trace.get_or_insert(Trace {
            started_at: now,
            start_x: x,
            moved_at: now,
            motion_x: x,
            turn: None,
        });
        // Tiny motion does not keep a paused trace alive; small steps can accumulate.
        if (x - trace.motion_x).abs() >= MOTION_STEP {
            trace.moved_at = now;
            trace.motion_x = x;
        }
        if let Some(turn) = &mut trace.turn {
            let advance = (x - turn.peak_x) * turn.direction;
            if advance > 0 {
                turn.peak_x = x;
            } else if advance <= -MIN_LEG {
                self.clear();
                self.fired_at = Some(now);
                return true;
            }
        } else {
            let travel = x - trace.start_x;
            if travel.abs() >= MIN_LEG {
                trace.turn = Some(Turn {
                    direction: travel.signum(),
                    peak_x: x,
                });
            }
        }
        false
    }

    pub(super) fn clear(&mut self) {
        self.trace = None;
    }
}

pub(super) fn zone(y: i32) -> Zone {
    match y {
        0..490 => Zone::Head,
        820.. => Zone::Feet,
        _ => Zone::Body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_boundaries() {
        for (y, expected) in [
            (0, Zone::Head),
            (489, Zone::Head),
            (490, Zone::Body),
            (819, Zone::Body),
            (820, Zone::Feet),
            (1000, Zone::Feet),
        ] {
            assert_eq!(zone(y), expected, "y={y}");
        }
    }

    #[test]
    fn both_directions_require_a_full_return_from_the_peak() {
        let start = Instant::now();
        for direction in [-1, 1] {
            let mut stroke = Stroke::default();
            for (i, offset) in [0, 69, 70, 120, 51].into_iter().enumerate() {
                let now = start + Duration::from_millis(50 * i as u64);
                assert!(!stroke.sample(now, 500 + offset * direction, 489));
            }
            assert!(stroke.sample(
                start + Duration::from_millis(250),
                500 + 50 * direction,
                489
            ));
        }
    }

    #[test]
    fn stationary_jitter_and_short_legs_do_not_fire() {
        let start = Instant::now();
        for offsets in [[0, 0, 0, 0, 0], [0, 8, -7, 8, -7], [0, 69, 0, 69, 0]] {
            let mut stroke = Stroke::default();
            for (i, offset) in offsets.into_iter().enumerate() {
                let now = start + Duration::from_millis(50 * i as u64);
                assert!(!stroke.sample(now, 500 + offset, 100));
            }
        }
    }

    #[test]
    fn a_long_pause_breaks_the_trace_even_with_micro_jitter() {
        let start = Instant::now();
        let mut stroke = Stroke::default();
        for (ms, x) in [
            (0, 500),
            (50, 570),
            (150, 575),
            (250, 568),
            (350, 570),
            (351, 500),
        ] {
            assert!(!stroke.sample(start + Duration::from_millis(ms), x, 100));
        }
        assert!(!stroke.sample(start + Duration::from_millis(401), 570, 100));
        assert!(stroke.sample(start + Duration::from_millis(451), 500, 100));
    }

    #[test]
    fn continuous_motion_cannot_extend_the_stroke_window() {
        let start = Instant::now();
        let mut stroke = Stroke::default();
        for (ms, x) in [
            (0, 500),
            (200, 570),
            (400, 582),
            (600, 594),
            (800, 606),
            (1000, 618),
            (1200, 630),
            (1401, 560),
        ] {
            assert!(!stroke.sample(start + Duration::from_millis(ms), x, 100));
        }
    }

    #[test]
    fn leaving_the_head_or_clearing_breaks_the_trace() {
        let start = Instant::now();
        for outside_y in [Some(490), Some(820), None] {
            let mut stroke = Stroke::default();
            assert!(!stroke.sample(start, 500, 489));
            assert!(!stroke.sample(start + Duration::from_millis(50), 570, 489));
            if let Some(y) = outside_y {
                assert!(!stroke.sample(start + Duration::from_millis(75), 570, y));
            } else {
                stroke.clear();
            }
            assert!(!stroke.sample(start + Duration::from_millis(100), 500, 489));
        }
    }

    #[test]
    fn clear_preserves_cooldown_until_exactly_five_seconds() {
        let start = Instant::now();
        let fired = start + Duration::from_millis(100);
        let mut stroke = Stroke::default();
        assert!(!stroke.sample(start, 500, 100));
        assert!(!stroke.sample(start + Duration::from_millis(50), 570, 100));
        assert!(stroke.sample(fired, 500, 100));
        stroke.clear();

        let ready = fired + Duration::from_secs(5);
        for (ms_before, x) in [(101, 500), (51, 570), (1, 500), (1, 570)] {
            assert!(!stroke.sample(ready - Duration::from_millis(ms_before), x, 100));
        }
        assert!(!stroke.sample(ready, 500, 100));
        assert!(!stroke.sample(ready + Duration::from_millis(50), 570, 100));
        assert!(stroke.sample(ready + Duration::from_millis(100), 500, 100));
    }
}
