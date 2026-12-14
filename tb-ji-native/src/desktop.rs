use std::time::{Duration, Instant};

use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    UI::WindowsAndMessaging::WindowFromPoint,
};

use crate::{cursor_position, peek, proximity, Pet};

#[derive(Default)]
pub(super) struct State {
    pub next: Option<Instant>,
    pub peek: peek::State,
    pub proximity: proximity::State,
    cursor_unavailable: bool,
    last_hover: Option<Instant>,
}

impl State {
    pub(super) fn acknowledge_hover(&mut self, now: Instant) {
        if self
            .last_hover
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(8))
        {
            self.last_hover = Some(now);
            self.next = None;
        }
    }

    fn responding(&self, now: Instant) -> bool {
        self.last_hover
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(240))
    }
}

pub(super) fn offset_rect(rect: RECT, offset: POINT) -> RECT {
    RECT {
        left: rect.left + offset.x,
        top: rect.top + offset.y,
        right: rect.right + offset.x,
        bottom: rect.bottom + offset.y,
    }
}

fn visible_bounds(pixels: &[u8], size: u32, body: RECT, flipped: bool) -> RECT {
    let size = size as usize;
    let (pixels, _) = pixels.as_chunks::<4>();
    let (mut left, mut top, mut right, mut bottom) = (size, size, 0, 0);
    for (y, row) in pixels.chunks_exact(size).enumerate() {
        if let Some(x) = row.iter().position(|pixel| pixel[3] != 0) {
            left = left.min(x);
            right = right.max(size - row.iter().rev().position(|pixel| pixel[3] != 0).unwrap());
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if right == 0 {
        return body;
    }
    if flipped {
        (left, right) = (size - right, size - left);
    }
    let scale = |value: usize, extent: i32| (value * extent as usize).div_ceil(size) as i32;
    RECT {
        left: body.left + scale(left, body.right - body.left),
        top: body.top + scale(top, body.bottom - body.top),
        right: body.left + scale(right, body.right - body.left),
        bottom: body.top + scale(bottom, body.bottom - body.top),
    }
}

impl Pet {
    pub(super) fn reset_desktop_effects(&mut self, now: Instant) {
        self.dirty |= self.desktop.peek.reset(now);
        self.dirty |= self.desktop.proximity.reset();
        self.desktop.next = None;
    }

    pub(super) fn desktop_tick(&mut self, now: Instant) {
        let settings = &self.store.settings;
        let Some((clip, frame)) = self.displayed.as_ref().filter(|_| {
            self.visible
                && !self.floating_speech.dragging()
                && self.drag.is_none()
                && self.physics.next.is_none()
                && !settings.follow_mouse
                && !settings.click_through
                && !self.rest.sleeping()
                && !self.focus_pending()
                && !self.recycle.pending()
                && self.drop_count == 0
        }) else {
            self.reset_desktop_effects(now);
            return;
        };
        let body = self.body(*clip, None);
        let at_edge = self.press.is_none()
            && settings.auto_peek_enabled
            && (self.desktop.peek.is_hidden() || peek::at_edge(body, self.work_area));
        // A pinned bubble only holds the pet open while its current line is fresh.
        let speech_end = self
            .bubble
            .as_ref()
            .map(|bubble| bubble.timer)
            .filter(|&end| at_edge && now < end);
        // A leg in progress stays fully visible: hiding it would re-anchor the
        // projection to the edge on every frame, so the walk would play in place
        // instead of reaching its target. A hidden pet starting a leg is woken by
        // the reset below.
        let can_peek = at_edge && self.wander.motion_start().is_none() && speech_end.is_none();
        let can_react =
            settings.proximity_reaction_enabled && settings.proximity_reaction_amplitude > 0.;
        if !can_peek && !can_react {
            self.reset_desktop_effects(now);
            self.desktop.next = speech_end;
            return;
        }
        if !can_peek && self.desktop.peek.is_hidden() {
            self.dirty |= self.desktop.peek.reset(now);
        }
        if self.desktop.next.is_some_and(|due| now < due) {
            return;
        }
        let cursor = match cursor_position() {
            Ok(point) => {
                self.desktop.cursor_unavailable = false;
                Some(point)
            }
            Err(error) => {
                if !self.desktop.cursor_unavailable {
                    eprintln!("桌面反应无法读取鼠标位置：{error}");
                    self.desktop.cursor_unavailable = true;
                }
                None
            }
        };
        if can_peek {
            let flipped = self.clip_mirrored(*clip);
            let hidden = self.desktop.peek.is_hidden();
            let pointer = cursor.map(|point| {
                (
                    point,
                    hidden && unsafe { WindowFromPoint(point) == self.hwnd },
                )
            });
            self.dirty |= self.desktop.peek.update(
                now,
                body,
                || visible_bounds(&frame.pixels, frame.canvas, body, flipped),
                self.work_area,
                pointer,
                settings.peek_visible_pixels.round() as i32,
                settings.peek_trigger_distance.round() as i32,
            );
        }
        if self.desktop.peek.is_hidden() {
            self.dirty |= self.desktop.proximity.reset();
        } else {
            let reaction =
                cursor
                    .filter(|_| can_react)
                    .map_or_else(proximity::Reaction::default, |point| {
                        let mut reaction = proximity::target(
                            point,
                            body,
                            settings.proximity_reaction_distance,
                            settings.proximity_reaction_amplitude,
                            settings.proximity_reaction_mode,
                        );
                        // Ease back toward neutral once, then resume the configured lean.
                        if self.desktop.responding(now)
                            && self.controls.hovered
                            && self.hover_allowed()
                        {
                            reaction.angle *= 0.35;
                            reaction.dx *= 0.35;
                        }
                        reaction.dx *= f64::from(self.dpi) / 96.;
                        reaction
                    });
            self.dirty |= self.desktop.proximity.update(now, reaction);
        }
        let delay = if cursor.is_none() {
            1000
        } else if self.desktop.proximity.settling() {
            16
        } else {
            64
        };
        self.desktop.next = Some(now + Duration::from_millis(delay));
    }

    /// Refits the hidden exposure to the frame that was just installed. Frames change
    /// the silhouette at playback rate while the setting width stays put, so this
    /// scans only while the pet is hidden: an awake pet has no projection to refit.
    pub(super) fn refresh_peek_frame(&mut self, now: Instant) {
        if !self.desktop.peek.is_hidden() {
            return;
        }
        let Some((clip, frame)) = &self.displayed else {
            return;
        };
        let body = self.body(*clip, None);
        let flipped = self.clip_mirrored(*clip);
        let visible = self.store.settings.peek_visible_pixels.round() as i32;
        let dirty = self.desktop.peek.refit(
            now,
            || visible_bounds(&frame.pixels, frame.canvas, body, flipped),
            self.work_area,
            visible,
        );
        self.dirty |= dirty;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_returns_to_rest_and_ignores_immediate_reentry() {
        let now = Instant::now();
        let mut state = State::default();
        state.acknowledge_hover(now);
        assert!(state.responding(now + Duration::from_millis(180)));
        assert!(!state.responding(now + Duration::from_millis(240)));
        state.acknowledge_hover(now + Duration::from_secs(2));
        assert!(!state.responding(now + Duration::from_secs(2)));
        state.acknowledge_hover(now + Duration::from_secs(8));
        assert!(state.responding(now + Duration::from_secs(8)));
    }

    #[test]
    fn mirrored_silhouettes_expose_the_opposite_side() {
        let size = 4;
        let mut pixels = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..2 {
                pixels[(y * size + x) * 4 + 3] = 255;
            }
        }
        let body = RECT {
            left: 100,
            top: 200,
            right: 140,
            bottom: 240,
        };
        let plain = visible_bounds(&pixels, size as u32, body, false);
        assert_eq!(
            (plain.left, plain.top, plain.right, plain.bottom),
            (100, 200, 120, 240)
        );
        let mirrored = visible_bounds(&pixels, size as u32, body, true);
        assert_eq!(
            (mirrored.left, mirrored.top, mirrored.right, mirrored.bottom),
            (120, 200, 140, 240)
        );
    }
}
