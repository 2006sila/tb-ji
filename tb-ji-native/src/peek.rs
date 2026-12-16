use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{POINT, RECT};

const TOLERANCE: i32 = 16;
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

fn edge(body: RECT, work: RECT) -> Option<Edge> {
    if body.left >= work.right
        || body.right <= work.left
        || body.top >= work.bottom
        || body.bottom <= work.top
    {
        return None;
    }
    [
        (Edge::Left, body.left - work.left),
        (Edge::Right, work.right - body.right),
        (Edge::Top, body.top - work.top),
        (Edge::Bottom, work.bottom - body.bottom),
    ]
    .into_iter()
    .filter(|&(_, gap)| gap <= TOLERANCE)
    .min_by_key(|&(_, gap)| gap.abs())
    .map(|(edge, _)| edge)
}

pub(super) fn at_edge(body: RECT, work: RECT) -> bool {
    edge(body, work).is_some()
}

impl Edge {
    fn near(self, cursor: POINT, body: RECT, work: RECT, trigger: i32) -> bool {
        let (gap, parallel, start, end) = match self {
            Self::Left => (cursor.x - work.left, cursor.y, body.top, body.bottom),
            Self::Right => (work.right - 1 - cursor.x, cursor.y, body.top, body.bottom),
            Self::Top => (cursor.y - work.top, cursor.x, body.left, body.right),
            Self::Bottom => (work.bottom - 1 - cursor.y, cursor.x, body.left, body.right),
        };
        // The signed gap includes nearby reserved areas outside the work edge, such as the taskbar.
        // Hovering the exposed pet itself is reported separately as an actual pixel hit.
        (-trigger..=trigger).contains(&gap) && (start - trigger..end + trigger).contains(&parallel)
    }

    /// Slides the opaque silhouette out of the work area while leaving `visible` of
    /// its pixels exposed. The silhouette, not the window rect, decides how much
    /// shows, because every frame draws different transparent margins.
    fn hide(self, silhouette: RECT, work: RECT, visible: i32) -> POINT {
        let extent = match self {
            Self::Left | Self::Right => silhouette.right - silhouette.left,
            Self::Top | Self::Bottom => silhouette.bottom - silhouette.top,
        };
        if visible >= extent {
            return POINT::default();
        }
        match self {
            Self::Left => POINT {
                x: (work.left + visible - silhouette.right).min(0),
                y: 0,
            },
            Self::Right => POINT {
                x: (work.right - visible - silhouette.left).max(0),
                y: 0,
            },
            Self::Top => POINT {
                x: 0,
                y: (work.top + visible - silhouette.bottom).min(0),
            },
            Self::Bottom => POINT {
                x: 0,
                y: (work.bottom - visible - silhouette.top).max(0),
            },
        }
    }
}

struct Projection {
    edge: Edge,
    offset: POINT,
    visible: i32,
}

#[derive(Default)]
pub(super) struct State {
    projection: Option<Projection>,
    suppress_until: Option<Instant>,
}

impl State {
    pub(super) fn is_hidden(&self) -> bool {
        self.projection.is_some()
    }

    pub(super) fn offset(&self) -> POINT {
        self.projection
            .as_ref()
            .map_or(POINT::default(), |projection| projection.offset)
    }

    pub(super) fn reset(&mut self, now: Instant) -> bool {
        self.suppress_until = Some(now + SETTLE);
        self.projection.take().is_some()
    }

    pub(super) fn update(
        &mut self,
        now: Instant,
        body: RECT,
        visible_body: impl FnOnce() -> RECT,
        work: RECT,
        cursor: Option<(POINT, bool)>,
        visible: i32,
        trigger: i32,
    ) -> bool {
        let Some((cursor, hit)) = cursor else {
            return self.reset(now);
        };
        let projected = self
            .projection
            .as_ref()
            .map(|projection| (projection.edge, projection.visible));
        if let Some((edge, last_visible)) = projected {
            // Proximity wakes regardless of width, before any reprojection.
            if edge.near(cursor, body, work, trigger) {
                return self.reset(now);
            }
            if last_visible == visible {
                return hit && self.reset(now);
            }
            // A width change recomputes the exposure from the current silhouette. The
            // previously reported hit belongs to the old exposure and is ignored until
            // the next tick measures the new one.
            return self.refit(now, visible_body, work, visible);
        }
        if self.suppress_until.is_some_and(|deadline| now < deadline) {
            return false;
        }
        let Some(edge) = edge(body, work) else {
            return false;
        };
        if edge.near(cursor, body, work, trigger) || crate::scene::contains(body, cursor) {
            return false;
        }
        let offset = edge.hide(visible_body(), work, visible);
        if offset.x != 0 || offset.y != 0 {
            self.projection = Some(Projection {
                edge,
                offset,
                visible,
            });
            true
        } else {
            false
        }
    }

    /// Recomputes a held projection from a new silhouette. A swapped animation frame
    /// and a new exposure width both land here, so the strip always measures opaque
    /// pixels instead of the window rect. Returns false without scanning while
    /// nothing is hidden; clears the projection when the silhouette fits again.
    pub(super) fn refit(
        &mut self,
        now: Instant,
        visible_body: impl FnOnce() -> RECT,
        work: RECT,
        visible: i32,
    ) -> bool {
        let Some(projection) = self.projection.as_ref() else {
            return false;
        };
        let edge = projection.edge;
        let current = projection.offset;
        let offset = edge.hide(visible_body(), work, visible);
        if offset.x == 0 && offset.y == 0 {
            return self.reset(now);
        }
        self.projection = Some(Projection {
            edge,
            offset,
            visible,
        });
        offset.x != current.x || offset.y != current.y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_edges_leave_the_opaque_sliver_and_wake_locally() {
        let work = RECT {
            left: -800,
            top: -600,
            right: -200,
            bottom: -100,
        };
        let now = Instant::now();
        let away = POINT { x: -500, y: -350 };
        for (left, top, delta, wake) in [
            (-800, -400, (-50, 0), POINT { x: -790, y: -350 }),
            (-300, -400, (50, 0), POINT { x: -210, y: -350 }),
            (-550, -600, (0, -50), POINT { x: -500, y: -590 }),
            (-550, -200, (0, 50), POINT { x: -500, y: -110 }),
        ] {
            let body = RECT {
                left,
                top,
                right: left + 100,
                bottom: top + 100,
            };
            let opaque = RECT {
                left: left + 20,
                top: top + 20,
                right: left + 80,
                bottom: top + 80,
            };
            let mut state = State::default();
            assert!(state.update(now, body, || opaque, work, Some((away, false)), 30, 20));
            let offset = state.offset();
            assert_eq!((offset.x, offset.y), delta);
            assert!(state.update(
                now,
                body,
                || panic!("already hidden"),
                work,
                Some((wake, false)),
                30,
                20
            ));
            assert!(!state.is_hidden());
            assert!(!state.update(
                now,
                body,
                || panic!("still settling"),
                work,
                Some((away, false)),
                30,
                20
            ));
        }
    }

    #[test]
    fn exposed_strip_wakes_on_hit_and_nearby_taskbar_wakes_by_proximity() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 240,
            top: 220,
            right: 420,
            bottom: 400,
        };
        let away = POINT { x: 100, y: 395 };
        let now = Instant::now();
        for (wake, hit) in [
            (POINT { x: 330, y: 340 }, true),
            (POINT { x: 330, y: 407 }, false),
        ] {
            let mut state = State::default();
            assert!(state.update(now, body, || body, work, Some((away, false)), 72, 18));
            assert!(state.update(now, body, || body, work, Some((wake, hit)), 72, 18));
            let later = now + SETTLE;
            assert!(!state.update(later, body, || body, work, Some((wake, false)), 72, 18));
            let over_body = POINT { x: 330, y: 240 };
            assert!(!state.update(later, body, || body, work, Some((over_body, false)), 72, 18));
            assert!(state.update(later, body, || body, work, Some((away, false)), 72, 18));
        }
    }

    #[test]
    fn hidden_strip_wakes_on_actual_hit_but_not_on_blank_pixels_beyond_trigger() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 240,
            top: 220,
            right: 420,
            bottom: 400,
        };
        let away = POINT { x: 100, y: 0 };
        // 86 px stay exposed; this blank pixel is inside that strip but 79 px from
        // the work edge, beyond the 77 px recovery distance.
        let blank = POINT { x: 330, y: 320 };
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 86, 77));
        let offset = state.offset();
        assert_eq!((offset.x, offset.y), (0, 94));
        assert!(!state.update(
            now,
            body,
            || panic!("unchanged width rescans"),
            work,
            Some((blank, false)),
            86,
            77
        ));
        assert!(state.is_hidden());
        assert!(state.update(
            now,
            body,
            || panic!("unchanged width rescans"),
            work,
            Some((blank, true)),
            86,
            77
        ));
        assert!(!state.is_hidden());
    }

    #[test]
    fn hidden_wake_happens_exactly_at_the_recovery_distance() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 240,
            top: 220,
            right: 420,
            bottom: 400,
        };
        let away = POINT { x: 100, y: 0 };
        let now = Instant::now();
        for (cursor, wakes) in [
            // Gap 77 is still inside the trigger; 78 is not.
            (POINT { x: 330, y: 322 }, true),
            (POINT { x: 330, y: 321 }, false),
        ] {
            let mut state = State::default();
            assert!(state.update(now, body, || body, work, Some((away, false)), 86, 77));
            assert_eq!(
                state.update(
                    now,
                    body,
                    || panic!("unchanged width rescans"),
                    work,
                    Some((cursor, false)),
                    86,
                    77
                ),
                wakes
            );
            assert_eq!(state.is_hidden(), !wakes);
        }
    }

    #[test]
    fn hidden_width_change_reprojects_and_defers_a_stale_hit_to_the_next_tick() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let away = POINT { x: 300, y: 300 };
        let on_pet = POINT { x: 20, y: 140 };
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 72, 8));
        assert_eq!((state.offset().x, state.offset().y), (-28, 0));
        // The width is unchanged: the projection and its cost stay untouched.
        assert!(!state.update(
            now,
            body,
            || panic!("unchanged width rescans"),
            work,
            Some((away, false)),
            72,
            8
        ));
        assert_eq!((state.offset().x, state.offset().y), (-28, 0));
        // The hit was measured against the 72 px exposure, so changing the width
        // reprojects without waking; the next tick can wake from the new exposure.
        assert!(state.update(now, body, || body, work, Some((on_pet, true)), 40, 8));
        assert!(state.is_hidden());
        assert_eq!((state.offset().x, state.offset().y), (-60, 0));
        assert!(state.update(
            now,
            body,
            || panic!("unchanged width rescans"),
            work,
            Some((on_pet, true)),
            40,
            8
        ));
        assert!(!state.is_hidden());
    }

    #[test]
    fn hidden_width_change_wakes_directly_when_near_and_resets_when_nothing_stays_hidden() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let away = POINT { x: 300, y: 300 };
        let near = POINT { x: 8, y: 140 };
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 72, 8));
        // Proximity is tested before reprojection and wins without scanning.
        assert!(state.update(
            now,
            body,
            || panic!("near wake rescans"),
            work,
            Some((near, false)),
            40,
            8
        ));
        assert!(!state.is_hidden());

        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 72, 8));
        // 180 px covers the whole body, so nothing stays hidden.
        assert!(state.update(now, body, || body, work, Some((away, false)), 180, 8));
        assert!(!state.is_hidden());
        assert!(!state.update(
            now,
            body,
            || panic!("still settling"),
            work,
            Some((away, false)),
            180,
            8
        ));
        let later = now + SETTLE;
        assert!(!state.update(later, body, || body, work, Some((away, false)), 180, 8));
        assert!(!state.is_hidden());
    }

    #[test]
    fn trigger_change_preserves_projection_and_applies_live() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let away = POINT { x: 300, y: 300 };
        let gap50 = POINT { x: 50, y: 140 };
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 72, 8));
        assert_eq!((state.offset().x, state.offset().y), (-28, 0));
        // The width is unchanged, so the projection is kept and no scan happens;
        // the cursor is still outside the 48 px distance.
        assert!(!state.update(
            now,
            body,
            || panic!("trigger change rescans"),
            work,
            Some((gap50, false)),
            72,
            48
        ));
        assert!(state.is_hidden());
        assert_eq!((state.offset().x, state.offset().y), (-28, 0));
        // The widened distance takes effect immediately on the same projection.
        assert!(state.update(
            now,
            body,
            || panic!("trigger change rescans"),
            work,
            Some((gap50, false)),
            72,
            60
        ));
        assert!(!state.is_hidden());
    }

    #[test]
    fn tiny_character_and_unavailable_cursor_do_not_leave_hidden_state() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let now = Instant::now();
        let distant = POINT { x: 0, y: 399 };
        let mut state = State::default();
        let tiny = RECT { right: 23, ..body };
        assert!(!state.update(now, body, || tiny, work, Some((distant, false)), 24, 40));
        assert!(state.update(now, body, || body, work, Some((distant, false)), 24, 40));
        assert!(state.update(
            now,
            body,
            || panic!("cursor unavailable"),
            work,
            None,
            24,
            40
        ));
        assert!(!state.is_hidden());
    }

    #[test]
    fn hidden_refit_tracks_a_new_silhouette_at_unchanged_width() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let away = POINT { x: 300, y: 300 };
        let now = Instant::now();
        let mut state = State::default();
        // The window body never changes; each frame only redraws the opaque contour.
        let first = RECT {
            left: 0,
            top: 90,
            right: 80,
            bottom: 190,
        };
        assert!(state.update(now, body, || first, work, Some((away, false)), 40, 8));
        assert_eq!((state.offset().x, state.offset().y), (-40, 0));
        // Exactly 40 opaque pixels remain exposed at the work edge.
        assert_eq!(first.right + state.offset().x, 40);
        // The next frame fills the window back up to its own right edge.
        let second = RECT {
            right: 100,
            ..first
        };
        assert!(state.refit(now, || second, work, 40));
        assert!(state.is_hidden());
        assert_eq!((state.offset().x, state.offset().y), (-60, 0));
        assert_eq!(second.right + state.offset().x, 40);
        // A frame repeating the same contour keeps the projection untouched.
        assert!(!state.refit(now, || second, work, 40));
        assert_eq!((state.offset().x, state.offset().y), (-60, 0));
        // The exposure width is unchanged, so the tick still never scans a frame.
        assert!(!state.update(
            now,
            body,
            || panic!("unchanged width rescans"),
            work,
            Some((away, false)),
            40,
            8
        ));
        assert!(state.is_hidden());

        // The bottom edge measures the same strip from the top of the silhouette.
        let body = RECT {
            left: 200,
            top: 300,
            right: 300,
            bottom: 400,
        };
        let mut state = State::default();
        let first = RECT {
            bottom: 380,
            ..body
        };
        assert!(state.update(now, body, || first, work, Some((away, false)), 40, 8));
        assert_eq!((state.offset().x, state.offset().y), (0, 60));
        let second = RECT { top: 320, ..first };
        assert!(state.refit(now, || second, work, 40));
        assert_eq!((state.offset().x, state.offset().y), (0, 40));
        assert_eq!(second.top + state.offset().y, work.bottom - 40);
    }

    #[test]
    fn refit_clears_the_projection_when_the_silhouette_fits_again() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let body = RECT {
            left: 0,
            top: 90,
            right: 100,
            bottom: 190,
        };
        let away = POINT { x: 300, y: 300 };
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.update(now, body, || body, work, Some((away, false)), 40, 8));
        assert_eq!(state.offset().x, -60);
        // The frame shrank to a sliver narrower than the exposed strip, so nothing
        // would stay hidden and the pet returns to its natural position.
        let sliver = RECT {
            left: 55,
            right: 85,
            ..body
        };
        assert!(state.refit(now, || sliver, work, 40));
        assert!(!state.is_hidden());
        assert_eq!(state.offset().x, 0);
        assert!(!state.update(
            now,
            body,
            || panic!("still settling"),
            work,
            Some((away, false)),
            40,
            8
        ));
    }

    #[test]
    fn refit_without_a_projection_never_scans() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let now = Instant::now();
        let mut state = State::default();
        assert!(!state.refit(now, || panic!("awake refit scans"), work, 40));
    }
}
