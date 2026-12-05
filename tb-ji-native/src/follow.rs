use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{POINT, RECT};

use crate::{cursor_position, Pet, Result};

const POSITION_SETTLE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct State {
    pub next: Option<Instant>,
    cursor_unavailable: bool,
    position_due: Option<Instant>,
}

fn step(cursor: POINT, body: RECT, area: RECT) -> POINT {
    let width = body.right - body.left;
    let height = body.bottom - body.top;
    let x = (cursor.x - (f64::from(width) * 0.18).round() as i32)
        .clamp(area.left, (area.right - width).max(area.left));
    let y = (cursor.y - (f64::from(height) * 0.20).round() as i32)
        .clamp(area.top, (area.bottom - height).max(area.top));
    let approach = |current: i32, target: i32| {
        let gap = target - current;
        let step = if gap.abs() <= 2 {
            gap
        } else {
            (f64::from(gap) * 0.28).round() as i32
        };
        current + step
    };
    POINT {
        x: approach(body.left, x).clamp(area.left, (area.right - width).max(area.left)),
        y: approach(body.top, y).clamp(area.top, (area.bottom - height).max(area.top)),
    }
}

impl Pet {
    pub(super) fn commit_follow_position(&mut self) {
        if self.follow.position_due.take().is_some() {
            self.store.dirty = true;
        }
    }

    pub(super) fn follow_tick(&mut self, now: Instant) -> Result<()> {
        let clip = match &self.displayed {
            Some((clip, _))
                if self.store.settings.follow_mouse
                    && self.visible
                    && self.drag.is_none()
                    && self.press.is_none()
                    && !self.focus_pending() =>
            {
                *clip
            }
            _ => {
                self.follow.next = None;
                if self.follow.position_due.is_some() {
                    self.commit_follow_position();
                    self.changed();
                }
                return Ok(());
            }
        };
        if self.follow.next.is_some_and(|due| now < due) {
            return Ok(());
        }

        let cursor = match cursor_position() {
            Ok(cursor) => cursor,
            Err(error) => {
                if !self.follow.cursor_unavailable {
                    eprintln!("暂时无法读取鼠标位置：{error}");
                    self.follow.cursor_unavailable = true;
                }
                self.follow.next = Some(now + Duration::from_secs(1));
                return Ok(());
            }
        };
        self.follow.cursor_unavailable = false;
        self.follow.next = Some(
            now + Duration::from_millis(self.store.settings.follow_mouse_interval_ms.round() as u64),
        );
        let body = self.body(clip, None);
        let next = step(cursor, body, self.work_area);
        if next.x == body.left && next.y == body.top {
            if self.follow.position_due.is_some_and(|due| now >= due) {
                self.commit_follow_position();
                self.changed();
            }
            return Ok(());
        }
        if next.x != body.left {
            let was_mirrored = self.mirrored();
            self.moving_left = next.x < body.left;
            self.dirty |= self.mirrored() != was_mirrored;
        }
        let oriented = self.body(clip, None);
        self.move_to(POINT {
            x: self.foot.x + next.x - oriented.left,
            y: self.foot.y + next.y - oriented.top,
        })?;
        self.record_position();
        self.follow.position_due = Some(now + POSITION_SETTLE);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_to_the_cursor_offset_without_stalling() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let cursor = POINT { x: 216, y: 192 };
        let mut body = RECT {
            left: 10,
            top: 10,
            right: 110,
            bottom: 110,
        };
        let first = step(cursor, body, area);
        assert_eq!((first.x, first.y), (63, 55));
        for _ in 0..30 {
            let next = step(cursor, body, area);
            body = RECT {
                left: next.x,
                top: next.y,
                right: next.x + 100,
                bottom: next.y + 100,
            };
        }
        assert_eq!((body.left, body.top), (198, 172));
        let still = step(cursor, body, area);
        assert_eq!((still.x, still.y), (198, 172));
    }

    #[test]
    fn respects_work_area_with_negative_coordinates_and_oversized_body() {
        let area = RECT {
            left: -480,
            top: -300,
            right: 0,
            bottom: -30,
        };
        let body = RECT {
            left: -190,
            top: -290,
            right: -90,
            bottom: -190,
        };
        let next = step(POINT { x: 900, y: -700 }, body, area);
        assert_eq!((next.x, next.y), (-165, -293));
        let oversized = RECT {
            right: body.left + 600,
            bottom: body.top + 330,
            ..body
        };
        let next = step(POINT { x: -250, y: -200 }, oversized, area);
        assert_eq!((next.x, next.y), (area.left, area.top));
    }
}
