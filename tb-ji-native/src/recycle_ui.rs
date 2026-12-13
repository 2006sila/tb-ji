use std::{
    io,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode,
        SetTextColor, ANTIALIASED_QUALITY, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP,
        DT_VCENTER, DT_WORDBREAK, TRANSPARENT,
    },
};

use crate::{font::DEFAULT_FAMILY, scene, window::Bitmap};

const WIDTH: i32 = 300;
const ASK_HEIGHT: i32 = 166;
const ASK_OVERFLOW_HEIGHT: i32 = 200;
const RESULT_HEIGHT: i32 = 88;
const RESULT_OVERFLOW_HEIGHT: i32 = 112;
const PADDING: i32 = 14;
const BUTTON_WIDTH: i32 = 84;
const BUTTON_HEIGHT: i32 = 30;
const GAP: i32 = 8;
const ASK_SECONDS: u64 = 30;
const RESULT_SECONDS: u64 = 5;
const CARD: [u8; 4] = [69, 39, 48, 255];
const BUTTON: [u8; 4] = [120, 72, 89, 255];
const ACCENT: [u8; 4] = [152, 94, 110, 255];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Ask {
        count: usize,
        overflow: usize,
    },
    Result {
        succeeded: usize,
        failed: usize,
        overflow: usize,
    },
}

/// The modeless recycle confirmation and its result card.
///
/// The card lives in the pet's layered window, so the pet keeps drawing and the
/// focus countdown keeps running while the question is open.
#[derive(Default)]
pub(super) struct Card {
    stage: Option<Stage>,
    until: Option<Instant>,
    image: Option<Bitmap>,
    built: Option<(Stage, i32, i32, u32)>,
    bounds: RECT,
    cancel: RECT,
    confirm: RECT,
    focus: Option<RECT>,
}

impl Card {
    pub(super) fn ask(&mut self, count: usize, overflow: usize, now: Instant) {
        self.stage = Some(Stage::Ask { count, overflow });
        self.until = Some(now + Duration::from_secs(ASK_SECONDS));
        self.built = None;
        self.image = None;
    }

    /// Result feedback is only used while the focus decision occupies the speech
    /// area; otherwise the usual speaking bubble reports the outcome.
    pub(super) fn result(
        &mut self,
        succeeded: usize,
        failed: usize,
        overflow: usize,
        now: Instant,
    ) {
        self.stage = Some(Stage::Result {
            succeeded,
            failed,
            overflow,
        });
        self.until = Some(now + Duration::from_secs(RESULT_SECONDS));
        self.built = None;
        self.image = None;
    }

    /// Drops a result card once the focus decision it stood in for has ended, so
    /// the ordinary speech bubble is no longer covered. An open question keeps
    /// its deadline and held batch.
    pub(super) fn dismiss_result(&mut self) {
        if matches!(self.stage, Some(Stage::Result { .. })) {
            self.hide();
        }
    }

    pub(super) fn hide(&mut self) {
        self.stage = None;
        self.until = None;
        self.built = None;
        self.image = None;
        self.bounds = RECT::default();
        self.cancel = RECT::default();
        self.confirm = RECT::default();
        self.focus = None;
    }

    pub(super) fn showing(&self) -> bool {
        self.stage.is_some()
    }

    pub(super) fn pending(&self) -> bool {
        matches!(self.stage, Some(Stage::Ask { .. }))
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.until
    }

    pub(super) fn expired(&mut self, now: Instant) -> bool {
        if self.until.is_some_and(|deadline| now >= deadline) {
            self.hide();
            true
        } else {
            false
        }
    }

    pub(super) fn overlay(
        &mut self,
        body: RECT,
        area: RECT,
        dpi: u32,
        focus: Option<RECT>,
    ) -> io::Result<Option<(RECT, &Bitmap)>> {
        let Some(stage) = self.stage else {
            self.focus = focus;
            return Ok(None);
        };
        let (width, height) = size(stage, area, dpi);
        if self.built != Some((stage, width, height, dpi)) {
            self.image = Some(build(stage, width, height, dpi)?);
            self.built = Some((stage, width, height, dpi));
        }
        let bounds = place(body, area, width, height, dpi, focus);
        self.bounds = bounds;
        self.focus = focus;
        if matches!(stage, Stage::Ask { .. }) {
            let (cancel, confirm) = buttons(width, height, dpi);
            self.cancel = offset(cancel, bounds);
            self.confirm = offset(confirm, bounds);
        } else {
            self.cancel = RECT::default();
            self.confirm = RECT::default();
        }
        Ok(Some((bounds, self.image.as_ref().unwrap())))
    }

    pub(super) fn hit(&self, point: POINT) -> Option<u32> {
        if !scene::contains(self.bounds, point) {
            return None;
        }
        // The focus decision keeps its buttons even if a tiny work area forces
        // the recycle card to overlap it.
        if self.focus.is_some_and(|rect| scene::contains(rect, point)) {
            return None;
        }
        if !matches!(self.stage, Some(Stage::Ask { .. })) {
            return None;
        }
        if scene::contains(self.cancel, point) {
            Some(crate::recycle::CANCEL)
        } else if scene::contains(self.confirm, point) {
            Some(crate::recycle::CONFIRM)
        } else {
            None
        }
    }
}

fn size(stage: Stage, area: RECT, dpi: u32) -> (i32, i32) {
    let height = match stage {
        Stage::Ask { overflow: 0, .. } => ASK_HEIGHT,
        Stage::Ask { .. } => ASK_OVERFLOW_HEIGHT,
        Stage::Result { overflow: 0, .. } => RESULT_HEIGHT,
        Stage::Result { .. } => RESULT_OVERFLOW_HEIGHT,
    };
    (
        scene::physical(WIDTH, dpi)
            .min(area.right - area.left)
            .max(1),
        scene::physical(height, dpi)
            .min(area.bottom - area.top)
            .max(1),
    )
}

/// The focus decision card prefers the space above the pet. When it is showing,
/// the recycle card takes the first free side and never covers those buttons
/// (the hit test also defers inside the decision rect).
fn place(body: RECT, area: RECT, width: i32, height: i32, dpi: u32, focus: Option<RECT>) -> RECT {
    let Some(focus) = focus else {
        return scene::bubble_rect(body, area, width, height, dpi);
    };
    let gap = scene::physical(12, dpi);
    let centered = (body.left + body.right - width) / 2;
    for (x, y) in [
        (centered, body.bottom + gap),
        (body.right + gap, body.top),
        (body.left - gap - width, body.top),
        (centered, body.top - gap - height),
    ] {
        if let Some(rect) = fits(area, x, y, width, height) {
            if !intersects(rect, focus) {
                return rect;
            }
        }
    }
    let centered_on_focus = (focus.left + focus.right - width) / 2;
    for (x, y) in [
        (centered_on_focus, focus.top - gap - height),
        (centered_on_focus, focus.bottom + gap),
        (focus.right + gap, focus.top),
        (focus.left - gap - width, focus.top),
    ] {
        if let Some(rect) = fits(area, x, y, width, height) {
            if !intersects(rect, focus) && !intersects(rect, body) {
                return rect;
            }
        }
    }
    // A work area too small for the card and both controls: keep the card inside
    // the area; `hit` and draw order let the focus decision win the overlap.
    scene::clamp_bubble(centered, body.bottom - height, area, width, height)
}

fn fits(area: RECT, left: i32, top: i32, width: i32, height: i32) -> Option<RECT> {
    (left >= area.left
        && top >= area.top
        && left + width <= area.right
        && top + height <= area.bottom)
        .then_some(RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        })
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn buttons(width: i32, height: i32, dpi: u32) -> (RECT, RECT) {
    let padding = scene::physical(PADDING, dpi);
    let gap = scene::physical(GAP, dpi);
    let button_width = scene::physical(BUTTON_WIDTH, dpi).min((width - 2 * padding).max(1));
    let button_height = scene::physical(BUTTON_HEIGHT, dpi).min((height - 2 * padding).max(1));
    let bottom = height - padding;
    let confirm = RECT {
        left: (width - padding - button_width).max(padding),
        top: bottom - button_height,
        right: width - padding,
        bottom,
    };
    let cancel_right = (confirm.left - gap).max(padding + button_width);
    let cancel = RECT {
        left: cancel_right - button_width,
        top: bottom - button_height,
        right: cancel_right,
        bottom,
    };
    (cancel, confirm)
}

fn offset(rect: RECT, bounds: RECT) -> RECT {
    RECT {
        left: rect.left + bounds.left,
        top: rect.top + bounds.top,
        right: rect.right + bounds.left,
        bottom: rect.bottom + bounds.top,
    }
}

fn fill(image: &mut Bitmap, bounds: RECT, color: [u8; 4]) {
    let width = image.width.max(1) as usize;
    for y in bounds.top.max(0)..bounds.bottom.min(image.height) {
        let row = y as usize * width;
        let start = row + bounds.left.max(0) as usize;
        let end = row + bounds.right.min(image.width) as usize;
        image.pixels_mut()[start..end].fill(color);
    }
}

/// Confirmation preview: the accepted count, the per-batch limit (or the unique
/// overflow beyond it), and the auto-cancel deadline.
fn ask_detail(count: usize, overflow: usize) -> String {
    let limit = if overflow == 0 {
        format!("单次上限 {} 项。", crate::recycle::MAX_ITEMS)
    } else {
        format!(
            "另有 {overflow} 个项目超出单次 {} 项上限，不会处理。",
            crate::recycle::MAX_ITEMS
        )
    };
    format!(
        "将把 {count} 个项目送入 Windows 回收站。\n{limit}\n{ASK_SECONDS} 秒内未选择将自动取消。\n可从回收站还原。"
    )
}

fn build(stage: Stage, width: i32, height: i32, dpi: u32) -> io::Result<Bitmap> {
    let mut image = Bitmap::new(width, height)?;
    image.pixels_mut().fill(CARD);
    let padding = scene::physical(PADDING, dpi);
    let title = RECT {
        left: padding,
        top: scene::physical(10, dpi),
        right: width - padding,
        bottom: scene::physical(36, dpi),
    };
    match stage {
        Stage::Ask { count, overflow } => {
            let (cancel, confirm) = buttons(width, height, dpi);
            let detail = RECT {
                left: padding,
                top: title.bottom,
                right: width - padding,
                bottom: cancel.top - scene::physical(4, dpi),
            };
            draw(
                &mut image,
                title,
                "送入回收站？",
                DEFAULT_FAMILY,
                scene::physical(15, dpi),
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            )?;
            draw(
                &mut image,
                detail,
                &ask_detail(count, overflow),
                DEFAULT_FAMILY,
                scene::physical(13, dpi),
                DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
            )?;
            fill(&mut image, cancel, BUTTON);
            fill(&mut image, confirm, ACCENT);
            for (bounds, label) in [(cancel, "取消"), (confirm, "确认")] {
                draw(
                    &mut image,
                    bounds,
                    label,
                    DEFAULT_FAMILY,
                    scene::physical(13, dpi),
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                )?;
            }
        }
        Stage::Result {
            succeeded,
            failed,
            overflow,
        } => {
            let heading = if failed == 0 {
                "回收完成"
            } else {
                "部分未能回收"
            };
            let detail = RECT {
                left: padding,
                top: title.bottom,
                right: width - padding,
                bottom: height - padding,
            };
            draw(
                &mut image,
                title,
                heading,
                DEFAULT_FAMILY,
                scene::physical(15, dpi),
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            )?;
            draw(
                &mut image,
                detail,
                &crate::recycle::summary(succeeded, failed, overflow),
                DEFAULT_FAMILY,
                scene::physical(13, dpi),
                DT_CENTER | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
            )?;
        }
    }
    for pixel in image.pixels_mut() {
        pixel[3] = 255;
    }
    Ok(image)
}

fn draw(
    image: &mut Bitmap,
    mut bounds: RECT,
    text: &str,
    family: &str,
    height: i32,
    format: u32,
) -> io::Result<()> {
    let wide = crate::window::wide(text);
    let mut font = scene::system_font(family);
    font.lfHeight = -height;
    font.lfWeight = 600;
    font.lfQuality = ANTIALIASED_QUALITY;
    unsafe {
        let font = CreateFontIndirectW(&font);
        if font.is_null() {
            return Err(io::Error::last_os_error());
        }
        let old = SelectObject(image.dc, font);
        if old.is_null() || old as isize == -1 {
            let error = io::Error::last_os_error();
            DeleteObject(font);
            return Err(error);
        }
        SetBkMode(image.dc, TRANSPARENT as i32);
        SetTextColor(image.dc, 0xffffff);
        DrawTextW(image.dc, wide.as_ptr(), -1, &mut bounds, format);
        GdiFlush();
        SelectObject(image.dc, old);
        DeleteObject(font);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_avoids_focus_decision_and_uses_free_space() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let body = RECT {
            left: 800,
            top: 400,
            right: 1100,
            bottom: 700,
        };
        let plain = place(body, area, 300, 150, 96, None);
        assert!(plain.bottom <= body.top);
        let focus = RECT {
            left: 795,
            top: 306,
            right: 1105,
            bottom: 388,
        };
        let card = place(body, area, 300, 150, 96, Some(focus));
        assert!(!intersects(card, focus));
        assert!(card.top >= body.bottom);
        assert!(
            card.left >= area.left
                && card.top >= area.top
                && card.right <= area.right
                && card.bottom <= area.bottom
        );
    }

    #[test]
    fn pinned_bottom_card_stays_clear_of_focus_buttons() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let body = RECT {
            left: 700,
            top: 640,
            right: 1140,
            bottom: 1080,
        };
        let focus = RECT {
            left: 775,
            top: 546,
            right: 1065,
            bottom: 628,
        };
        let card = place(body, area, 300, 150, 96, Some(focus));
        assert!(!intersects(card, focus));
        assert!(card.bottom <= area.bottom && card.right <= area.right);
        // A full-width pet leaves only the band above the focus card.
        let wide = RECT {
            left: 0,
            top: 300,
            right: 1920,
            bottom: 1080,
        };
        let focus = RECT {
            left: 815,
            top: 206,
            right: 1105,
            bottom: 288,
        };
        let card = place(wide, area, 300, 150, 96, Some(focus));
        assert!(!intersects(card, focus));
        assert!(!intersects(card, wide));
    }

    #[test]
    fn hit_maps_ask_buttons_and_ignores_result_card() {
        let mut card = Card {
            stage: Some(Stage::Ask {
                count: 2,
                overflow: 0,
            }),
            bounds: RECT {
                left: 100,
                top: 150,
                right: 450,
                bottom: 260,
            },
            ..Card::default()
        };
        card.cancel = RECT {
            left: 120,
            top: 200,
            right: 200,
            bottom: 230,
        };
        card.confirm = RECT {
            left: 300,
            top: 200,
            right: 380,
            bottom: 230,
        };
        assert_eq!(
            card.hit(POINT { x: 150, y: 215 }),
            Some(crate::recycle::CANCEL)
        );
        assert_eq!(
            card.hit(POINT { x: 350, y: 215 }),
            Some(crate::recycle::CONFIRM)
        );
        assert_eq!(card.hit(POINT { x: 250, y: 215 }), None);
        card.focus = Some(RECT {
            left: 320,
            top: 200,
            right: 400,
            bottom: 240,
        });
        assert_eq!(card.hit(POINT { x: 350, y: 215 }), None);
        card.focus = None;
        card.result(1, 0, 0, Instant::now());
        assert_eq!(card.hit(POINT { x: 350, y: 215 }), None);
    }

    #[test]
    fn confirmation_reports_unique_overflow_beyond_the_cap() {
        assert_eq!(
            ask_detail(30, 0),
            "将把 30 个项目送入 Windows 回收站。\n单次上限 30 项。\n30 秒内未选择将自动取消。\n可从回收站还原。"
        );
        let detail = ask_detail(30, 5);
        assert!(detail.contains("将把 30 个项目送入 Windows 回收站。"));
        assert!(detail.contains("另有 5 个项目超出单次 30 项上限，不会处理。"));
        assert!(detail.contains("30 秒内未选择将自动取消。"));
        assert!(detail.ends_with("可从回收站还原。"));
    }

    #[test]
    fn confirmation_auto_cancels_at_the_deadline() {
        let now = Instant::now();
        let mut card = Card::default();
        card.ask(2, 0, now);
        assert!(card.pending());
        assert_eq!(card.next(), Some(now + Duration::from_secs(ASK_SECONDS)));
        assert!(!card.expired(now + Duration::from_secs(ASK_SECONDS - 1)));
        assert!(card.pending());
        assert!(card.expired(now + Duration::from_secs(ASK_SECONDS)));
        assert!(!card.pending());
        assert!(!card.showing());
        assert_eq!(card.next(), None);
    }

    #[test]
    fn ask_card_keeps_clear_of_focus_before_the_deadline() {
        let now = Instant::now();
        let mut card = Card::default();
        card.ask(2, 0, now);
        let stage = Stage::Ask {
            count: 2,
            overflow: 0,
        };
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let body = RECT {
            left: 800,
            top: 400,
            right: 1100,
            bottom: 700,
        };
        let focus = RECT {
            left: 795,
            top: 306,
            right: 1105,
            bottom: 388,
        };
        let (width, height) = size(stage, area, 96);
        let bounds = place(body, area, width, height, 96, Some(focus));
        assert!(!intersects(bounds, focus));
        assert!(!card.expired(now + Duration::from_secs(ASK_SECONDS - 1)));
        assert!(card.showing());
    }

    #[test]
    fn overflow_stages_reserve_more_text_height() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let plain = Stage::Ask {
            count: 30,
            overflow: 0,
        };
        let overflow = Stage::Ask {
            count: 30,
            overflow: 5,
        };
        assert!(size(overflow, area, 96).1 > size(plain, area, 96).1);
        let plain = Stage::Result {
            succeeded: 30,
            failed: 0,
            overflow: 0,
        };
        let overflow = Stage::Result {
            succeeded: 30,
            failed: 0,
            overflow: 5,
        };
        assert!(size(overflow, area, 96).1 > size(plain, area, 96).1);
    }

    #[test]
    fn result_card_expires_on_its_deadline() {
        let now = Instant::now();
        let mut card = Card::default();
        card.result(2, 0, 0, now);
        assert!(card.showing());
        assert!(!card.expired(now));
        assert!(card.expired(now + Duration::from_secs(RESULT_SECONDS + 1)));
        assert!(!card.showing());
        assert_eq!(card.next(), None);
    }

    #[test]
    fn ending_the_focus_decision_drops_only_the_result_card() {
        let now = Instant::now();
        let mut result = Card::default();
        result.result(2, 0, 0, now);
        assert!(result.showing());
        result.dismiss_result();
        assert!(!result.showing());
        assert!(!result.pending());
        assert_eq!(result.next(), None);

        // The question keeps its held batch and its own auto-cancel deadline.
        let mut ask = Card::default();
        ask.ask(2, 0, now);
        let deadline = ask.next();
        ask.dismiss_result();
        assert!(ask.showing());
        assert!(ask.pending());
        assert_eq!(ask.next(), deadline);
        assert!(!ask.expired(now + Duration::from_secs(ASK_SECONDS - 1)));

        // Nothing to do when no card is showing.
        let mut idle = Card::default();
        idle.dismiss_result();
        assert!(!idle.showing());
    }
}
