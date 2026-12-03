//! Idle poses from the old renderer's CSS animations (`src/renderer/styles.css:20-26`).
//!
//! Each animation is an infinite loop whose keyframe intervals use the CSS
//! `ease-in-out` timing function. The main model composes the result with the
//! body rectangle and the proximity rotation.

use std::time::Duration;

/// The three looping state animations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Idle,
    Sleep,
    Wander,
}

/// Offset applied to the body at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// Downward offset in DIP.
    pub down: f64,
    /// Rotation in radians, positive clockwise.
    pub angle: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

/// One `@keyframes` stop. `at` is the animation progress; `angle` stays in
/// degrees, exactly as the stylesheet writes it.
struct Key {
    at: f64,
    down: f64,
    angle: f64,
    scale_x: f64,
    scale_y: f64,
}

const IDLE_PERIOD: Duration = Duration::from_millis(2600);
const SLEEP_PERIOD: Duration = Duration::from_millis(4200);
const WANDER_PERIOD: Duration = Duration::from_millis(420);

const IDLE: &[Key] = &[
    Key {
        at: 0.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 0.25,
        down: 2.,
        angle: -1.6,
        scale_x: 1.012,
        scale_y: 0.968,
    },
    Key {
        at: 0.5,
        down: 4.,
        angle: 0.,
        scale_x: 1.024,
        scale_y: 0.946,
    },
    Key {
        at: 0.75,
        down: 2.,
        angle: 1.6,
        scale_x: 1.012,
        scale_y: 0.968,
    },
    Key {
        at: 1.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
];

const SLEEP: &[Key] = &[
    Key {
        at: 0.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 0.3,
        down: 3.,
        angle: -1.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 0.7,
        down: 3.,
        angle: 1.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 1.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
];

const WANDER: &[Key] = &[
    Key {
        at: 0.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 0.5,
        down: 3.,
        angle: -1.,
        scale_x: 1.,
        scale_y: 1.,
    },
    Key {
        at: 1.,
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    },
];

/// Pose of `motion` at `elapsed` since the animation started. Wraps at the
/// CSS period; the end keyframe equals the start keyframe.
pub(super) fn pose(motion: Motion, elapsed: Duration) -> Pose {
    let (period, keys) = match motion {
        Motion::Idle => (IDLE_PERIOD, IDLE),
        Motion::Sleep => (SLEEP_PERIOD, SLEEP),
        Motion::Wander => (WANDER_PERIOD, WANDER),
    };
    let period = period.as_nanos();
    let phase = (elapsed.as_nanos() % period) as f64 / period as f64;
    let start = keys
        .partition_point(|key| key.at <= phase)
        .saturating_sub(1);
    let (from, to) = (&keys[start], &keys[start + 1]);
    let t = ease((phase - from.at) / (to.at - from.at));
    Pose {
        down: mix(from.down, to.down, t),
        angle: mix(from.angle, to.angle, t).to_radians(),
        scale_x: mix(from.scale_x, to.scale_x, t),
        scale_y: mix(from.scale_y, to.scale_y, t),
    }
}

fn mix(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// `cubic-bezier(.42, 0, .58, 1)`, the CSS `ease-in-out`, applied per keyframe
/// interval. The x curve is monotone, so bisection finds the parameter for the
/// requested progress in a fixed number of steps; only y depends on it.
fn ease(progress: f64) -> f64 {
    if progress <= 0. || progress >= 1. {
        return progress;
    }
    let curve = |t: f64, a: f64, b: f64| {
        let s = 1. - t;
        3. * s * s * t * a + 3. * s * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..32 {
        let t = (low + high) / 2.;
        if curve(t, 0.42, 0.58) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    curve((low + high) / 2., 0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: Pose = Pose {
        down: 0.,
        angle: 0.,
        scale_x: 1.,
        scale_y: 1.,
    };

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Bisection leaves about 1e-10 of easing error; compare within 1e-9.
    fn close(actual: Pose, expected: Pose) {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            near(actual.down, expected.down)
                && near(actual.angle, expected.angle)
                && near(actual.scale_x, expected.scale_x)
                && near(actual.scale_y, expected.scale_y),
            "{actual:?} != {expected:?}"
        );
    }

    #[test]
    fn periods_start_and_end_at_rest() {
        close(pose(Motion::Idle, Duration::ZERO), REST);
        close(pose(Motion::Sleep, Duration::ZERO), REST);
        close(pose(Motion::Wander, Duration::ZERO), REST);
        close(pose(Motion::Idle, ms(2600)), REST);
        close(pose(Motion::Sleep, ms(4200)), REST);
        close(pose(Motion::Wander, ms(420)), REST);
    }

    #[test]
    fn keyframes_match_the_stylesheet() {
        close(
            pose(Motion::Idle, ms(650)),
            Pose {
                down: 2.,
                angle: (-1.6f64).to_radians(),
                scale_x: 1.012,
                scale_y: 0.968,
            },
        );
        close(
            pose(Motion::Idle, ms(1300)),
            Pose {
                down: 4.,
                angle: 0.,
                scale_x: 1.024,
                scale_y: 0.946,
            },
        );
        close(
            pose(Motion::Idle, ms(1950)),
            Pose {
                down: 2.,
                angle: 1.6f64.to_radians(),
                scale_x: 1.012,
                scale_y: 0.968,
            },
        );
        close(
            pose(Motion::Sleep, ms(1260)),
            Pose {
                down: 3.,
                angle: (-1f64).to_radians(),
                scale_x: 1.,
                scale_y: 1.,
            },
        );
        close(
            pose(Motion::Sleep, ms(2940)),
            Pose {
                down: 3.,
                angle: 1f64.to_radians(),
                scale_x: 1.,
                scale_y: 1.,
            },
        );
        close(
            pose(Motion::Wander, ms(210)),
            Pose {
                down: 3.,
                angle: (-1f64).to_radians(),
                scale_x: 1.,
                scale_y: 1.,
            },
        );
    }

    #[test]
    fn periods_wrap() {
        assert_eq!(
            pose(Motion::Idle, ms(2600 + 650)),
            pose(Motion::Idle, ms(650))
        );
        assert_eq!(
            pose(Motion::Idle, ms(7 * 2600 + 1300)),
            pose(Motion::Idle, ms(1300))
        );
        assert_eq!(
            pose(Motion::Sleep, ms(4200 + 1260)),
            pose(Motion::Sleep, ms(1260))
        );
        assert_eq!(
            pose(Motion::Wander, ms(3 * 420 + 210)),
            pose(Motion::Wander, ms(210))
        );
    }
}
