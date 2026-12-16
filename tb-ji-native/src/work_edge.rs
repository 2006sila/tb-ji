use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{POINT, RECT};

use crate::scene;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    // Absolute distance keeps an oversized window on the edge it pokes out of,
    // and the array order settles ties as left, right, top, bottom.
    pub(super) fn nearest(body: RECT, area: RECT) -> Self {
        Self::nearest_with_gap(body, area).0
    }

    fn nearest_with_gap(body: RECT, area: RECT) -> (Self, i32) {
        [
            (Self::Left, area.left - body.left),
            (Self::Right, area.right - body.right),
            (Self::Top, area.top - body.top),
            (Self::Bottom, area.bottom - body.bottom),
        ]
        .into_iter()
        .min_by_key(|&(_, gap)| gap.abs())
        .unwrap()
    }

    pub(super) fn snap(body: RECT, area: RECT, distance: i32) -> (POINT, Option<Self>) {
        fn snap_axis(start_gap: i32, end_gap: i32) -> i32 {
            if start_gap <= end_gap {
                0.clamp(start_gap, end_gap)
            } else if start_gap.abs() <= end_gap.abs() {
                // An oversized body can align with either edge on this axis.
                start_gap
            } else {
                end_gap
            }
        }
        let constrained = POINT {
            x: snap_axis(area.left - body.left, area.right - body.right),
            y: snap_axis(area.top - body.top, area.bottom - body.bottom),
        };
        // Clamping already places a body outside the work area against an edge.
        if constrained.x != 0 || constrained.y != 0 {
            let edge = if constrained.x != 0 && body.left + constrained.x == area.left {
                Self::Left
            } else if constrained.x != 0 {
                Self::Right
            } else if body.top + constrained.y == area.top {
                Self::Top
            } else {
                Self::Bottom
            };
            return (constrained, Some(edge));
        }
        let (edge, gap) = Self::nearest_with_gap(body, area);
        if gap.abs() > distance {
            return (constrained, None);
        }
        let offset = match edge {
            Self::Left | Self::Right => POINT { x: gap, y: 0 },
            Self::Top | Self::Bottom => POINT { x: 0, y: gap },
        };
        (offset, Some(edge))
    }

    pub(super) fn flush(body: RECT, area: RECT) -> Option<Self> {
        let (edge, gap) = Self::nearest_with_gap(body, area);
        (gap == 0).then_some(edge)
    }

    // The parallel axis goes through scene::constrain_foot so a move to the edge
    // reuses the drag clamping: off-window and oversized bodies stay reachable.
    pub(super) fn offset(self, body: RECT, area: RECT) -> POINT {
        let constrained = scene::constrain_foot(POINT::default(), body, area);
        let (x, y) = match self {
            Self::Left => (area.left - body.left, constrained.y),
            Self::Right => (area.right - body.right, constrained.y),
            Self::Top => (constrained.x, area.top - body.top),
            Self::Bottom => (constrained.x, area.bottom - body.bottom),
        };
        POINT { x, y }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: RECT = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1040,
    };

    fn body(left: i32, top: i32, width: i32, height: i32) -> RECT {
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn point(p: POINT) -> (i32, i32) {
        (p.x, p.y)
    }

    #[test]
    fn nearest_picks_each_work_area_edge() {
        for (body, expected) in [
            (body(-1900, 400, 150, 150), Edge::Left),
            (body(-200, 400, 150, 150), Edge::Right),
            (body(-900, 10, 150, 150), Edge::Top),
            (body(-900, 900, 150, 150), Edge::Bottom),
        ] {
            assert_eq!(Edge::nearest(body, AREA), expected);
        }
    }

    #[test]
    fn nearest_leaves_an_oversized_body_on_the_edge_it_overhangs() {
        let wide = body(-1900, 400, 2100, 150);
        assert_eq!(Edge::nearest(wide, AREA), Edge::Left);
        let tall = body(-900, -20, 150, 1100);
        assert_eq!(Edge::nearest(tall, AREA), Edge::Top);
    }

    #[test]
    fn nearest_settles_ties_in_left_right_top_bottom_order() {
        let balanced = RECT {
            left: 0,
            top: 0,
            right: 100,
            bottom: 200,
        };
        assert_eq!(Edge::nearest(body(40, 100, 20, 0), balanced), Edge::Left);
        let flat = RECT {
            left: 0,
            top: 0,
            right: 200,
            bottom: 100,
        };
        assert_eq!(Edge::nearest(body(100, 40, 0, 20), flat), Edge::Top);
    }

    #[test]
    fn offset_lands_each_body_on_its_edge() {
        let area = RECT {
            left: 100,
            top: 50,
            right: 500,
            bottom: 400,
        };
        for (edge, expected) in [
            (Edge::Left, (-200, 0)),
            (Edge::Right, (120, 0)),
            (Edge::Top, (0, -50)),
            (Edge::Bottom, (0, 240)),
        ] {
            let body = body(300, 100, 80, 60);
            assert_eq!(point(edge.offset(body, area)), expected);
        }
    }

    #[test]
    fn offset_keeps_a_body_hung_over_the_work_area_inside_it() {
        for (edge, body) in [
            (Edge::Left, body(-1960, -40, 150, 150)),
            (Edge::Right, body(-60, 960, 150, 150)),
            (Edge::Top, body(-1960, -40, 150, 150)),
            (Edge::Bottom, body(-60, 960, 150, 150)),
        ] {
            let offset = edge.offset(body, AREA);
            let (start, low, high) = match edge {
                Edge::Left | Edge::Right => (
                    body.top + offset.y,
                    AREA.top,
                    AREA.bottom - (body.bottom - body.top),
                ),
                Edge::Top | Edge::Bottom => (
                    body.left + offset.x,
                    AREA.left,
                    AREA.right - (body.right - body.left),
                ),
            };
            assert!(
                (low..=high).contains(&start),
                "{edge:?} {start} outside {low}..={high}"
            );
        }
    }

    #[test]
    fn offset_places_an_oversized_body_with_its_start_on_the_parallel_axis() {
        let wide = body(-2500, 400, 3000, 150);
        assert_eq!(wide.left + Edge::Top.offset(wide, AREA).x, AREA.left);
        let tall = body(-900, -300, 150, 1800);
        assert_eq!(tall.top + Edge::Left.offset(tall, AREA).y, AREA.top);
    }

    #[test]
    fn snap_applies_only_the_nearest_edge_within_the_distance() {
        let near_top = body(AREA.left + 20, AREA.top + 12, 150, 150);
        let tied = body(AREA.left + 12, AREA.top + 12, 150, 150);
        let (offset, edge) = Edge::snap(near_top, AREA, 12);
        assert_eq!((point(offset), edge), ((0, -12), Some(Edge::Top)));
        let (offset, edge) = Edge::snap(near_top, AREA, 11);
        assert_eq!((point(offset), edge), ((0, 0), None));
        let (offset, edge) = Edge::snap(tied, AREA, 12);
        assert_eq!((point(offset), edge), ((-12, 0), Some(Edge::Left)));
    }

    #[test]
    fn snap_clamps_an_overhang_without_pulling_the_parallel_axis() {
        let overhang = body(AREA.left - 65, AREA.top + 12, 150, 150);
        for distance in [0, 24] {
            let (offset, edge) = Edge::snap(overhang, AREA, distance);
            assert_eq!((point(offset), edge), ((65, 0), Some(Edge::Left)));
        }
    }

    #[test]
    fn snap_keeps_oversized_bodies_on_the_nearer_edge() {
        let wide = body(-2070, 200, 2100, 150);
        let (offset, edge) = Edge::snap(wide, AREA, 0);
        assert_eq!((point(offset), edge), ((-30, 0), Some(Edge::Right)));

        let tall = body(-950, -180, 150, 1220);
        let (offset, edge) = Edge::snap(tall, AREA, 0);
        assert_eq!((point(offset), edge), ((0, 0), Some(Edge::Bottom)));
    }

    #[test]
    fn flush_drop_keeps_its_side_after_the_action_shrinks() {
        let large = body(AREA.left, 100, 300, 300);
        let (offset, edge) = Edge::snap(large, AREA, 0);
        assert_eq!(point(offset), (0, 0));
        let idle = body(AREA.left + 50, 200, 200, 200);
        let landed = crate::desktop::offset_rect(idle, edge.unwrap().offset(idle, AREA));
        assert_eq!(landed.left, AREA.left);
        assert_eq!(landed.top, 200);
        assert_eq!(Edge::flush(landed, AREA), Some(Edge::Left));
    }
}
