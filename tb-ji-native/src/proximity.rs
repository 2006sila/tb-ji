//! Mouse proximity reaction: the character leans towards (or away from) the
//! cursor. Replaces the CSS `translateX`/`rotate` transform of the Tauri
//! renderer with an explicit screen-space transform.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{POINT, RECT};

pub(super) const MODES: [(&str, &str); 3] = [
    ("look", "看向鼠标"),
    ("avoid", "躲避鼠标"),
    ("move", "轻微移动"),
];

/// Full-strength slide, matching `--proximity-amplitude: 1` in the stylesheet.
const SLIDE: f64 = 7.;
/// Full-strength tilt, matching the stylesheet's `4deg`.
const TILT: f64 = 4. * std::f64::consts::PI / 180.;
/// The stylesheet's `transform 180ms cubic-bezier(.2,.8,.2,1)`.
const DURATION: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Mode {
    #[default]
    Look,
    Avoid,
    Move,
}

impl<'de> Deserialize<'de> for Mode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // `#[serde(other)]` is only allowed on internally tagged enums, so the
        // fallback is written out: the settings store may hold any legacy or
        // hand-edited value, and the old sanitizer folded those into `look`.
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(match value.as_str() {
            Some("avoid") => Self::Avoid,
            Some("move") => Self::Move,
            _ => Self::Look,
        })
    }
}

impl Mode {
    pub(super) fn index(self) -> usize {
        match self {
            Self::Look => 0,
            Self::Avoid => 1,
            Self::Move => 2,
        }
    }

    /// Combo box index back to a mode; anything outside `MODES` reads as the
    /// default look, which is how the old settings sanitizer behaved.
    pub(super) fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Avoid,
            2 => Self::Move,
            _ => Self::Look,
        }
    }
}

/// Screen-space offset of the character: horizontal slide in pixels and tilt in
/// radians around the bottom centre of the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Reaction {
    pub dx: f64,
    pub angle: f64,
}

impl Reaction {
    pub(super) fn is_identity(&self) -> bool {
        self.dx == 0. && self.angle == 0.
    }

    /// Inverse of the transform for one body rect, ready for scanline
    /// compositing.
    pub(super) fn raster_about(&self, body: RECT, pivot: Option<POINT>) -> Raster {
        let left = f64::from(body.left);
        let top = f64::from(body.top);
        let width = f64::from(body.right - body.left);
        let height = f64::from(body.bottom - body.top);
        let (pivot_x, pivot_y) = pivot.map_or((width / 2., height), |point| {
            (f64::from(point.x) - left, f64::from(point.y) - top)
        });
        let (sin, cos) = self.angle.sin_cos();
        let place = |local_x: f64, local_y: f64| {
            let (x, y) = (local_x - pivot_x, local_y - pivot_y);
            (
                left + pivot_x + self.dx + cos * x - sin * y,
                top + pivot_y + sin * x + cos * y,
            )
        };
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for (local_x, local_y) in [(0., 0.), (width, 0.), (0., height), (width, height)] {
            let (x, y) = place(local_x, local_y);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let bounds = RECT {
            left: min_x.floor() as i32,
            top: min_y.floor() as i32,
            right: max_x.ceil() as i32,
            bottom: max_y.ceil() as i32,
        };
        // Pixel centres, with `body.left`/`body.top` as the local origin.
        let (centre_x, centre_y) = (0.5 - left - self.dx - pivot_x, 0.5 - top - pivot_y);
        Raster {
            bounds,
            step_x: cos,
            step_y: -sin,
            base_x: pivot_x + cos * centre_x + sin * centre_y,
            base_y: pivot_y - sin * centre_x + cos * centre_y,
            across_x: sin,
            across_y: cos,
        }
    }
}

/// Screen-to-local affine map of one reaction. Local coordinates use
/// `body.left`/`body.top` as origin and pixel centres, so a sample inside
/// `0.0..width` × `0.0..height` covers the body.
pub(super) struct Raster {
    /// Smallest screen rect enclosing the transformed body; every pixel whose
    /// centre lands on the body lies inside it.
    pub bounds: RECT,
    /// Local x advance per one screen pixel to the right.
    pub step_x: f64,
    /// Local y advance per one screen pixel to the right.
    pub step_y: f64,
    base_x: f64,
    base_y: f64,
    across_x: f64,
    across_y: f64,
}

impl Raster {
    /// Inverse local coordinates of the centre of screen pixel `(x, y)`.
    pub(super) fn row(&self, x: i32, y: i32) -> (f64, f64) {
        let (x, y) = (f64::from(x), f64::from(y));
        (
            self.base_x + self.step_x * x + self.across_x * y,
            self.base_y + self.step_y * x + self.across_y * y,
        )
    }
}

/// Reaction for the current cursor position: full strength on the body,
/// fading linearly to nothing across `radius`. `amplitude` is the settings
/// value in percent, where `100` is the stylesheet's 7px / 4deg.
pub(super) fn target(
    cursor: POINT,
    body: RECT,
    radius: f64,
    amplitude: f64,
    mode: Mode,
) -> Reaction {
    let left = f64::from(body.left);
    let right = f64::from(body.right);
    let top = f64::from(body.top);
    let bottom = f64::from(body.bottom);
    let (x, y) = (f64::from(cursor.x), f64::from(cursor.y));
    let gap_x = (left - x).max(x - right).max(0.);
    let gap_y = (top - y).max(y - bottom).max(0.);
    let distance = gap_x.hypot(gap_y);
    let strength = (1. - distance / radius).clamp(0., 1.) * amplitude / 100.;
    let sign = if x < left + (right - left) / 2. {
        -1.
    } else {
        1.
    };
    let sign = if mode == Mode::Avoid { -sign } else { sign };
    Reaction {
        dx: SLIDE * strength * sign,
        angle: if mode == Mode::Move {
            0.
        } else {
            TILT * strength * sign
        },
    }
}

/// Eased value of `cubic-bezier(.2,.8,.2,1)` at `progress`.
fn ease(progress: f64) -> f64 {
    let curve = |t: f64, a: f64, b: f64| {
        let s = 1. - t;
        3. * s * s * t * a + 3. * s * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..32 {
        let t = (low + high) / 2.;
        if curve(t, 0.2, 0.2) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    curve((low + high) / 2., 0.8, 1.)
}

#[derive(Default)]
pub(super) struct State {
    current: Reaction,
    from: Reaction,
    to: Reaction,
    start: Option<Instant>,
}

impl State {
    /// Advances the transition towards `target` and reports whether the
    /// rendered reaction changed. A fresh transition reports `false` at its
    /// first instant; while `settling()` holds, the caller keeps ticking.
    pub(super) fn update(&mut self, now: Instant, target: Reaction) -> bool {
        let previous = self.current;
        self.advance(now);
        // A cursor that keeps moving retargets every tick, so the new
        // transition starts from what is on screen, not from a stale value.
        if target != self.to {
            self.from = self.current;
            self.to = target;
            self.start = (target != self.current).then_some(now);
        }
        self.current != previous
    }

    fn advance(&mut self, now: Instant) {
        let Some(start) = self.start else { return };
        let progress = now.saturating_duration_since(start).as_secs_f64() / DURATION.as_secs_f64();
        if progress < 1. {
            let eased = ease(progress);
            self.current = Reaction {
                dx: self.from.dx + (self.to.dx - self.from.dx) * eased,
                angle: self.from.angle + (self.to.angle - self.from.angle) * eased,
            };
        } else {
            self.current = self.to;
            self.from = self.to;
            self.start = None;
        }
    }

    pub(super) fn reaction(&self) -> Reaction {
        self.current
    }

    pub(super) fn settling(&self) -> bool {
        self.start.is_some()
    }

    /// Drops the reaction and any transition; reports whether the last painted
    /// reaction was not the identity.
    pub(super) fn reset(&mut self) -> bool {
        let painted = !self.current.is_identity();
        *self = Self::default();
        painted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: RECT = RECT {
        left: 100,
        top: 100,
        right: 200,
        bottom: 200,
    };

    fn forward(reaction: Reaction, local_x: f64, local_y: f64) -> (f64, f64) {
        let (sin, cos) = reaction.angle.sin_cos();
        let (x, y) = (local_x - 50., local_y - 100.);
        (
            100. + 50. + reaction.dx + cos * x - sin * y,
            100. + 100. + sin * x + cos * y,
        )
    }

    #[test]
    fn modes_lean_towards_or_away_from_the_cursor() {
        let radius = 180.;
        let strength = 1. - 100. / radius;
        let cursor = POINT { x: 300, y: 150 };
        let look = target(cursor, BODY, radius, 100., Mode::Look);
        assert!((look.dx - 7. * strength).abs() < 1e-9);
        assert!((look.angle.to_degrees() - 4. * strength).abs() < 1e-9);

        let avoid = target(cursor, BODY, radius, 100., Mode::Avoid);
        assert!((avoid.dx + look.dx).abs() < 1e-12);
        assert!((avoid.angle + look.angle).abs() < 1e-12);

        let moved = target(cursor, BODY, radius, 100., Mode::Move);
        assert!((moved.dx - look.dx).abs() < 1e-12);
        assert_eq!(moved.angle, 0.);

        let left = target(POINT { x: 0, y: 150 }, BODY, radius, 100., Mode::Look);
        assert!(left.dx < 0. && left.angle < 0.);

        assert!(target(cursor, BODY, 90., 100., Mode::Look).is_identity());
        assert!(target(cursor, BODY, radius, 0., Mode::Look).is_identity());
    }

    #[test]
    fn unknown_stored_modes_read_as_look() {
        assert_eq!(
            serde_json::from_str::<Mode>("\"look\"").unwrap(),
            Mode::Look
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"avoid\"").unwrap(),
            Mode::Avoid
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"move\"").unwrap(),
            Mode::Move
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"spin\"").unwrap(),
            Mode::Look
        );
        assert_eq!(serde_json::to_string(&Mode::Move).unwrap(), "\"move\"");
    }

    #[test]
    fn transitions_ease_over_180ms() {
        let start = Instant::now();
        let mut state = State::default();
        let goal = Reaction {
            dx: 4.,
            angle: 0.03,
        };
        assert!(!state.update(start, goal));
        assert!(state.settling());
        assert!(state.reaction().is_identity());

        assert!(state.update(start + Duration::from_millis(90), goal));
        let mid = state.reaction();
        assert!(mid.dx > goal.dx * 0.5 && mid.dx < goal.dx);
        assert!(mid.angle > goal.angle * 0.5 && mid.angle < goal.angle);

        assert!(state.update(start + Duration::from_millis(180), goal));
        assert_eq!(state.reaction(), goal);
        assert!(!state.settling());
        assert!(!state.update(start + Duration::from_millis(400), goal));
    }

    #[test]
    fn reset_returns_to_identity() {
        let now = Instant::now();
        let mut state = State::default();
        let goal = Reaction {
            dx: 5.,
            angle: -0.05,
        };
        assert!(!state.reset());
        state.update(now, goal);
        state.update(now + Duration::from_millis(180), goal);
        assert!(state.reset());
        assert!(!state.settling());
        assert!(state.reaction().is_identity());
        assert!(!state.reset());
    }

    #[test]
    fn raster_covers_the_tilted_body() {
        let reaction = Reaction {
            dx: 6.,
            angle: 4f64.to_radians(),
        };
        let raster = reaction.raster_about(BODY, None);
        let inside = |x: f64, y: f64| {
            assert!(f64::from(raster.bounds.left) <= x && x <= f64::from(raster.bounds.right));
            assert!(f64::from(raster.bounds.top) <= y && y <= f64::from(raster.bounds.bottom));
        };
        for (local_x, local_y) in [(0., 0.), (100., 0.), (0., 100.), (100., 100.)] {
            inside(
                forward(reaction, local_x, local_y).0,
                forward(reaction, local_x, local_y).1,
            );
        }
        // One tilt to the right grows the body only by the rotated corners.
        assert!(raster.bounds.right - raster.bounds.left <= 108);
        assert!(raster.bounds.right > 200);

        let (x, y) = forward(reaction, 40., 70.);
        let (local_x, local_y) = raster.row(x.floor() as i32, y.floor() as i32);
        assert!((local_x - 40.).abs() <= 1. && (local_y - 70.).abs() <= 1.);

        let plain = Reaction::default().raster_about(BODY, None);
        assert_eq!(
            (
                plain.bounds.left,
                plain.bounds.top,
                plain.bounds.right,
                plain.bounds.bottom
            ),
            (100, 100, 200, 200)
        );
        assert_eq!(plain.row(100, 100), (0.5, 0.5));
        assert_eq!(plain.row(199, 199), (99.5, 99.5));
    }

    #[test]
    fn scanline_recurrence_matches_row() {
        let raster = Reaction {
            dx: -5.,
            angle: -0.06,
        }
        .raster_about(BODY, None);
        let y = raster.bounds.top + 3;
        let (mut local_x, mut local_y) = raster.row(raster.bounds.left, y);
        for x in raster.bounds.left..raster.bounds.right {
            let (expected_x, expected_y) = raster.row(x, y);
            assert!((local_x - expected_x).abs() < 1e-9);
            assert!((local_y - expected_y).abs() < 1e-9);
            local_x += raster.step_x;
            local_y += raster.step_y;
        }
    }
}
