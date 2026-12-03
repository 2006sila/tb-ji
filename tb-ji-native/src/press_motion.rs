//! Press feedback poses: the Q-elastic squash, the wobble, and their combo.
//!
//! Ports the `squish`, `wobble` and `wobble-combo` keyframes
//! (`src/renderer/styles.css:26-34`) and the sequencing of `playPressSquash`
//! (`src/renderer/renderer.js:448-493`). The main model draws the random
//! mode and count, starts a sequence and owns the held state; this module is a
//! pure function of the elapsed time and keeps no state of its own.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Widening of a full-strength squash, `1 + pressure * 0.22`
/// (`--squash-width` in the old renderer).
const WIDEN: f64 = 0.22;
/// Flattening of a full-strength squash, `1 - pressure * 0.82`
/// (`--squash-height`).
const NARROW: f64 = 0.82;

/// CSS duration of the `squish` keyframes.
const SQUASH_LENGTH: f64 = 0.330;
/// CSS duration of the `wobble` keyframes.
const WOBBLE_LENGTH: f64 = 0.720;
/// CSS duration of the `wobble-combo` keyframes.
const COMBO_LENGTH: f64 = 0.900;

/// `cubic-bezier(.22,1.5,.4,1)`, the timing function of `squish`.
const SQUASH_CURVE: [f64; 4] = [0.22, 1.5, 0.4, 1.0];
/// `cubic-bezier(.2,.8,.2,1)`, shared by `wobble` and `wobble-combo`.
const SWING_CURVE: [f64; 4] = [0.2, 0.8, 0.2, 1.0];

/// The effect chosen for a press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Mode {
    #[default]
    Squash,
    Wobble,
    Combo,
}

impl Mode {
    pub(super) const ALL: [Self; 3] = [Self::Squash, Self::Wobble, Self::Combo];

    pub(super) fn index(self) -> usize {
        match self {
            Self::Squash => 0,
            Self::Wobble => 1,
            Self::Combo => 2,
        }
    }
}

/// Transform applied to the character at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub scale_x: f64,
    pub scale_y: f64,
    /// Clockwise rotation in radians.
    pub angle: f64,
}

impl Default for Pose {
    /// The identity transform: rest pose.
    fn default() -> Self {
        Self {
            scale_x: 1.,
            scale_y: 1.,
            angle: 0.,
        }
    }
}

impl Pose {
    /// The squash held while the button stays down (`.character.held`);
    /// `strength` runs from 0 to 1.
    pub(super) fn held(strength: f64) -> Self {
        Self {
            scale_x: 1. + strength * WIDEN,
            scale_y: 1. - strength * NARROW,
            angle: 0.,
        }
    }
}

/// One CSS `@keyframes` stop. Angles stay in degrees, as written in the
/// stylesheet.
struct Frame {
    at: f64,
    scale_x: f64,
    scale_y: f64,
    angle: f64,
    /// The stop's scale is `scaleX(var(--squash-width))`, resolved from the
    /// configured strength when sampling.
    squash: bool,
}

impl Frame {
    const fn new(at: f64, scale_x: f64, scale_y: f64, angle: f64) -> Self {
        Self {
            at,
            scale_x,
            scale_y,
            angle,
            squash: false,
        }
    }

    const fn squeezed(at: f64) -> Self {
        Self {
            at,
            scale_x: 1.,
            scale_y: 1.,
            angle: 0.,
            squash: true,
        }
    }

    fn scale(&self, strength: f64) -> (f64, f64) {
        if self.squash {
            (1. + strength * WIDEN, 1. - strength * NARROW)
        } else {
            (self.scale_x, self.scale_y)
        }
    }
}

/// `@keyframes squish` (330ms).
const SQUISH: &[Frame] = &[
    Frame::new(0., 1., 1., 0.),
    Frame::squeezed(0.42),
    Frame::new(0.72, 0.97, 1.04, 0.),
    Frame::new(1., 1., 1., 0.),
];

/// `@keyframes wobble` (720ms).
const WOBBLE: &[Frame] = &[
    Frame::new(0., 1., 1., 0.),
    Frame::new(0.24, 1., 1., -10.),
    Frame::new(0.44, 1., 1., 8.),
    Frame::new(0.62, 1., 1., -5.),
    Frame::new(0.78, 1., 1., 3.),
    Frame::new(1., 1., 1., 0.),
];

/// `@keyframes wobble-combo` (900ms): one squash flowing into a wobble.
const COMBO: &[Frame] = &[
    Frame::new(0., 1., 1., 0.),
    Frame::squeezed(0.16),
    Frame::new(0.30, 0.97, 1.04, -10.),
    Frame::new(0.44, 0.99, 1., 8.),
    Frame::new(0.60, 1., 1., -5.),
    Frame::new(0.76, 1., 1., 3.),
    Frame::new(1., 1., 1., 0.),
];

#[derive(Clone, Copy)]
enum Effect {
    Squash,
    Wobble,
    Combo,
}

impl Effect {
    /// Keyframes, CSS duration in seconds, and timing function.
    fn animation(self) -> (&'static [Frame], f64, [f64; 4]) {
        match self {
            Self::Squash => (SQUISH, SQUASH_LENGTH, SQUASH_CURVE),
            Self::Wobble => (WOBBLE, WOBBLE_LENGTH, SWING_CURVE),
            Self::Combo => (COMBO, COMBO_LENGTH, SWING_CURVE),
        }
    }
}

/// A queued run of press effects, played back by elapsed time.
///
/// Counts and speeds mirror the old settings: `*_count` is how many times an
/// effect plays and `*_speed` divides the CSS duration. In combo mode whole
/// pairs play the combo animation first; whatever is left over plays alone.
pub(super) struct Sequence {
    strength: f64,
    squash_speed: f64,
    wobble_speed: f64,
    combo_speed: f64,
    combos: u32,
    squash: u32,
    wobble: u32,
}

impl Sequence {
    pub(super) fn new(
        mode: Mode,
        strength: f64,
        squash_count: u32,
        wobble_count: u32,
        squash_speed: f64,
        wobble_speed: f64,
        combo_speed: f64,
    ) -> Self {
        let (mut squash, mut wobble) = match mode {
            Mode::Squash => (squash_count, 0),
            Mode::Wobble => (0, wobble_count),
            Mode::Combo => (squash_count, wobble_count),
        };
        // The old renderer returned early at zero strength unless the press
        // was a pure wobble: a squash with no pressure would be invisible.
        if strength <= 0. && mode != Mode::Wobble {
            squash = 0;
            wobble = 0;
        }
        let combos = squash.min(wobble);
        Self {
            strength,
            squash_speed,
            wobble_speed,
            combo_speed,
            combos,
            squash: squash - combos,
            wobble: wobble - combos,
        }
    }

    /// Pose at `elapsed` since the press started, or `None` once every queued
    /// effect has finished.
    pub(super) fn pose(&self, elapsed: Duration) -> Option<Pose> {
        let seconds = elapsed.as_secs_f64();
        let mut offset = 0.;
        for (effect, count, speed) in [
            (Effect::Combo, self.combos, self.combo_speed),
            (Effect::Squash, self.squash, self.squash_speed),
            (Effect::Wobble, self.wobble, self.wobble_speed),
        ] {
            if count == 0 {
                continue;
            }
            let (frames, base, curve) = effect.animation();
            let step = base / speed;
            let span = step * f64::from(count);
            if seconds < offset + span {
                // `fract` keeps the phase below one even when the division
                // rounds up at a step boundary, so sampling never runs past
                // the last keyframe.
                let phase = ((seconds - offset) / step).fract();
                return Some(sample(frames, self.strength, phase, curve));
            }
            offset += span;
        }
        None
    }
}

/// Samples one keyframe track at `progress` through a single effect.
fn sample(frames: &[Frame], strength: f64, progress: f64, curve: [f64; 4]) -> Pose {
    let start = frames
        .partition_point(|frame| frame.at <= progress)
        .saturating_sub(1);
    let (from, to) = (&frames[start], &frames[start + 1]);
    // CSS applies the timing function to each keyframe interval separately.
    let t = ease((progress - from.at) / (to.at - from.at), curve);
    let (from_x, from_y) = from.scale(strength);
    let (to_x, to_y) = to.scale(strength);
    Pose {
        scale_x: mix(from_x, to_x, t),
        scale_y: mix(from_y, to_y, t),
        angle: mix(from.angle, to.angle, t).to_radians(),
    }
}

fn mix(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// The CSS `cubic-bezier(x1, y1, x2, y2)` timing function applied to
/// `progress`. The control points used here keep x monotone, so bisection
/// finds the curve parameter for the requested progress; only y is needed for
/// the result and y may overshoot 1 (`squish` bounces).
fn ease(progress: f64, [x1, y1, x2, y2]: [f64; 4]) -> f64 {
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
        if curve(t, x1, x2) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    curve((low + high) / 2., y1, y2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn nanos(value: u64) -> Duration {
        Duration::from_nanos(value)
    }

    fn at_degrees(scale_x: f64, scale_y: f64, angle: f64) -> Pose {
        Pose {
            scale_x,
            scale_y,
            angle: angle.to_radians(),
        }
    }

    /// Bisection leaves about 1e-10 of curve-parameter error; compare within
    /// 1e-8 so the eased mid-segment values stay reliable.
    fn assert_pose(actual: Option<Pose>, expected: Pose) {
        let actual = actual.expect("expected a pose");
        let near = |a: f64, b: f64| (a - b).abs() < 1e-8;
        assert!(
            near(actual.scale_x, expected.scale_x)
                && near(actual.scale_y, expected.scale_y)
                && near(actual.angle, expected.angle),
            "{actual:?} != {expected:?}"
        );
    }

    #[test]
    fn sequences_start_at_rest_and_finish() {
        for mode in Mode::ALL {
            let sequence = Sequence::new(mode, 1., 1, 1, 1., 1., 1.);
            assert_pose(sequence.pose(Duration::ZERO), Pose::default());
            let end = match mode {
                Mode::Squash => 330,
                Mode::Wobble => 720,
                Mode::Combo => 900,
            };
            assert!(sequence.pose(ms(end - 1)).is_some(), "{mode:?}");
            assert!(sequence.pose(ms(end)).is_none(), "{mode:?}");
        }
    }

    #[test]
    fn manual_counts_play_every_repeat_up_to_twenty() {
        let squash = Sequence::new(Mode::Squash, 1., 15, 0, 1., 1., 1.);
        assert!(squash.pose(ms(15 * 330 - 1)).is_some());
        assert!(squash.pose(ms(15 * 330)).is_none());

        let wobble = Sequence::new(Mode::Wobble, 1., 0, 20, 1., 1., 1.);
        assert!(wobble.pose(ms(20 * 720 - 1)).is_some());
        assert!(wobble.pose(ms(20 * 720)).is_none());

        let combo = Sequence::new(Mode::Combo, 1., 15, 20, 1., 1., 1.);
        assert!(combo.pose(ms(15 * 900 + 5 * 720 - 1)).is_some());
        assert!(combo.pose(ms(15 * 900 + 5 * 720)).is_none());
    }

    #[test]
    fn squash_keyframes_match_the_stylesheet() {
        let sequence = Sequence::new(Mode::Squash, 0.5, 1, 0, 1., 1., 1.);
        assert_pose(sequence.pose(Duration::ZERO), Pose::default());
        // Halfway through the first interval, the `cubic-bezier(.22,1.5,.4,1)`
        // function has already overshot its target scale.
        assert_pose(
            sequence.pose(nanos(69_300_000)),
            at_degrees(1.118_481_244, 0.558_388_089, 0.),
        );
        assert_pose(
            sequence.pose(nanos(138_600_000)),
            at_degrees(1.11, 0.59, 0.),
        );
        assert_pose(
            sequence.pose(nanos(237_600_000)),
            at_degrees(0.97, 1.04, 0.),
        );
        assert!(sequence.pose(ms(330)).is_none());
    }

    #[test]
    fn wobble_keyframes_match_the_stylesheet() {
        let sequence = Sequence::new(Mode::Wobble, 1., 0, 1, 1., 1., 1.);
        assert_pose(sequence.pose(Duration::ZERO), Pose::default());
        assert_pose(
            sequence.pose(nanos(86_400_000)),
            at_degrees(1., 1., -9.460_794_615),
        );
        assert_pose(sequence.pose(nanos(172_800_000)), at_degrees(1., 1., -10.));
        assert_pose(sequence.pose(nanos(316_800_000)), at_degrees(1., 1., 8.));
        assert_pose(sequence.pose(nanos(446_400_000)), at_degrees(1., 1., -5.));
        assert_pose(sequence.pose(nanos(561_600_000)), at_degrees(1., 1., 3.));
        assert!(sequence.pose(ms(720)).is_none());
    }

    #[test]
    fn combo_keyframes_match_the_stylesheet() {
        let sequence = Sequence::new(Mode::Combo, 1., 1, 1, 1., 1., 1.);
        assert_pose(sequence.pose(Duration::ZERO), Pose::default());
        assert_pose(sequence.pose(ms(144)), at_degrees(1.22, 0.18, 0.));
        // Halfway through the squash-to-wobble interval.
        assert_pose(
            sequence.pose(ms(207)),
            at_degrees(0.983_480_135, 0.993_628_337, -9.460_794_615),
        );
        assert_pose(sequence.pose(ms(270)), at_degrees(0.97, 1.04, -10.));
        assert_pose(sequence.pose(ms(396)), at_degrees(0.99, 1., 8.));
        assert_pose(sequence.pose(ms(540)), at_degrees(1., 1., -5.));
        assert_pose(sequence.pose(ms(684)), at_degrees(1., 1., 3.));
        assert!(sequence.pose(ms(900)).is_none());
    }

    #[test]
    fn combo_spends_pairs_before_the_unpaired_effect() {
        // Three squash and one wobble: one combo, then two lone squashes.
        let squash_heavy = Sequence::new(Mode::Combo, 1., 3, 1, 1., 1., 1.);
        assert!(squash_heavy.pose(ms(899)).is_some());
        assert_pose(squash_heavy.pose(ms(900)), Pose::default());
        assert_pose(
            squash_heavy.pose(nanos(1_038_600_000)),
            at_degrees(1.22, 0.18, 0.),
        );
        assert_pose(
            squash_heavy.pose(nanos(1_368_600_000)),
            at_degrees(1.22, 0.18, 0.),
        );
        assert!(squash_heavy.pose(ms(1559)).is_some());
        assert!(squash_heavy.pose(ms(1560)).is_none());

        // One squash and three wobbles: one combo, then two lone wobbles.
        let wobble_heavy = Sequence::new(Mode::Combo, 1., 1, 3, 1., 1., 1.);
        assert!(wobble_heavy.pose(ms(899)).is_some());
        assert_pose(wobble_heavy.pose(ms(900)), Pose::default());
        assert_pose(
            wobble_heavy.pose(nanos(1_072_800_000)),
            at_degrees(1., 1., -10.),
        );
        assert_pose(wobble_heavy.pose(ms(1620)), Pose::default());
        assert_pose(
            wobble_heavy.pose(nanos(1_792_800_000)),
            at_degrees(1., 1., -10.),
        );
        assert!(wobble_heavy.pose(ms(2339)).is_some());
        assert!(wobble_heavy.pose(ms(2340)).is_none());
    }

    #[test]
    fn speeds_scale_each_effect_duration() {
        let fast = Sequence::new(Mode::Squash, 1., 1, 0, 2., 1., 1.);
        assert_pose(fast.pose(nanos(69_300_000)), at_degrees(1.22, 0.18, 0.));
        assert!(fast.pose(ms(164)).is_some());
        assert!(fast.pose(ms(165)).is_none());

        let slow = Sequence::new(Mode::Squash, 1., 1, 0, 0.5, 1., 1.);
        assert_pose(slow.pose(nanos(277_200_000)), at_degrees(1.22, 0.18, 0.));
        assert!(slow.pose(ms(659)).is_some());
        assert!(slow.pose(ms(660)).is_none());

        let wobble = Sequence::new(Mode::Wobble, 1., 0, 2, 1., 4., 1.);
        assert_pose(wobble.pose(nanos(43_200_000)), at_degrees(1., 1., -10.));
        assert_pose(wobble.pose(ms(180)), Pose::default());
        assert_pose(wobble.pose(nanos(223_200_000)), at_degrees(1., 1., -10.));
        assert!(wobble.pose(ms(359)).is_some());
        assert!(wobble.pose(ms(360)).is_none());

        let combo = Sequence::new(Mode::Combo, 1., 1, 1, 1., 1., 2.);
        assert_pose(combo.pose(ms(72)), at_degrees(1.22, 0.18, 0.));
        assert!(combo.pose(ms(449)).is_some());
        assert!(combo.pose(ms(450)).is_none());
    }

    #[test]
    fn zero_strength_silences_squash_and_combo_but_not_wobble() {
        let squash = Sequence::new(Mode::Squash, 0., 3, 0, 1., 1., 1.);
        assert!(squash.pose(Duration::ZERO).is_none());
        assert!(squash.pose(ms(100)).is_none());

        let combo = Sequence::new(Mode::Combo, 0., 2, 2, 1., 1., 1.);
        assert!(combo.pose(Duration::ZERO).is_none());
        assert!(combo.pose(ms(500)).is_none());

        let wobble = Sequence::new(Mode::Wobble, 0., 0, 1, 1., 1., 1.);
        assert_pose(wobble.pose(nanos(172_800_000)), at_degrees(1., 1., -10.));
        assert!(wobble.pose(ms(720)).is_none());
    }

    #[test]
    fn mode_selects_only_its_own_counts() {
        let squash = Sequence::new(Mode::Squash, 1., 0, 5, 1., 1., 1.);
        assert!(squash.pose(Duration::ZERO).is_none());
        let wobble = Sequence::new(Mode::Wobble, 1., 5, 0, 1., 1., 1.);
        assert!(wobble.pose(Duration::ZERO).is_none());
        let combo = Sequence::new(Mode::Combo, 1., 0, 0, 1., 1., 1.);
        assert!(combo.pose(Duration::ZERO).is_none());
    }

    #[test]
    fn held_pose_uses_the_configured_strength() {
        assert_eq!(Pose::default(), at_degrees(1., 1., 0.));
        assert_eq!(Pose::held(0.), Pose::default());
        let held = Pose::held(0.45);
        assert!((held.scale_x - 1.099).abs() < 1e-12);
        assert!((held.scale_y - 0.631).abs() < 1e-12);
        assert_eq!(held.angle, 0.);
        let full = Pose::held(1.);
        assert!((full.scale_x - 1.22).abs() < 1e-12);
        assert!((full.scale_y - 0.18).abs() < 1e-12);
    }

    #[test]
    fn mode_round_trips_and_indexes() {
        for (mode, json) in [
            (Mode::Squash, "\"squash\""),
            (Mode::Wobble, "\"wobble\""),
            (Mode::Combo, "\"combo\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), json);
            assert_eq!(serde_json::from_str::<Mode>(json).unwrap(), mode);
        }
        assert_eq!(Mode::default(), Mode::Squash);
        assert_eq!(Mode::ALL, [Mode::Squash, Mode::Wobble, Mode::Combo]);
        assert_eq!(Mode::ALL.map(Mode::index), [0, 1, 2]);
    }
}
