use super::*;
use crate::motion::Action;
use windows_sys::Win32::{
    Graphics::Gdi::{
        CreateRoundRectRgn, DeleteObject, RestoreDC, SaveDC, SelectClipRgn, DT_CENTER,
    },
    UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED},
};

pub const PAGE: i32 = 1700;
/// First and exclusive end of every control that exists only on the gallery
/// page, so the page switch and draw dispatch can recognise the whole block.
pub(crate) const FIRST: i32 = 1710;
pub(crate) const CARD_COUNT: usize = 8;
pub(crate) const STATUS: i32 = FIRST + CARD_COUNT as i32;
pub(crate) const PREV: i32 = STATUS + 1;
pub(crate) const NEXT: i32 = PREV + 1;
pub(crate) const END: i32 = NEXT + 1;

const COLUMNS: i32 = 4;
const ROWS: i32 = 2;
const GAP: i32 = 10;
const CONTENT_LEFT: i32 = 180;
const CONTENT_RIGHT: i32 = 26;
const SEARCH_TOP: i32 = 100;
const CARDS_TOP: i32 = 140;
const CARD_LABEL: i32 = 26;
const CARD_INSET: i32 = 7;
const FILTER_WIDTH: i32 = 92;
const PAGER_HEIGHT: i32 = 28;
/// The pager sits above the footer, like the six-column batch page.
const PAGER_LIFT: i32 = 41;

pub(super) fn layout(width: i32, height: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let right = width - CONTENT_RIGHT;
    let bottom = pages::page_cards(width, height).settings.bottom - PAGER_LIFT;
    place(ACTION_QUERY_LABEL, CONTENT_LEFT, SEARCH_TOP + 5, 62, 22);
    let filter_left = right - FILTER_WIDTH;
    place(
        ACTION_QUERY,
        CONTENT_LEFT + 64,
        SEARCH_TOP,
        filter_left - GAP - (CONTENT_LEFT + 64),
        28,
    );
    place(ACTION_FILTER, filter_left, SEARCH_TOP, FILTER_WIDTH, 280);
    let available = right - CONTENT_LEFT;
    let card_width = (available - (COLUMNS - 1) * GAP) / COLUMNS;
    let card_height = ((bottom - CARDS_TOP - (ROWS - 1) * GAP) / ROWS)
        .min(card_width + CARD_LABEL + 2 * CARD_INSET);
    // The grid stays centred so a wide window does not leave one heavy margin.
    let grid_width = COLUMNS * card_width + (COLUMNS - 1) * GAP;
    let grid_height = ROWS * card_height + (ROWS - 1) * GAP;
    let left = CONTENT_LEFT + (available - grid_width) / 2;
    let top = CARDS_TOP + ((bottom - CARDS_TOP) - grid_height).max(0) / 2;
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            place(
                FIRST + row * COLUMNS + column,
                left + column * (card_width + GAP),
                top + row * (card_height + GAP),
                card_width,
                card_height,
            );
        }
    }
    place(STATUS, CONTENT_LEFT, bottom + 4, available - 146, 22);
    place(PREV, right - 140, bottom, 66, PAGER_HEIGHT);
    place(NEXT, right - 68, bottom, 68, PAGER_HEIGHT);
}

impl Panel {
    pub(super) fn create_gallery(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<()> {
        for id in FIRST..STATUS {
            self.control(instance, "BUTTON", "", id, WS_TABSTOP | BS_OWNERDRAW as u32)?;
        }
        self.control(instance, "STATIC", "", STATUS, SS_NOPREFIX)?;
        for (id, label) in [(PREV, "上一页"), (NEXT, "下一页")] {
            self.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        Ok(())
    }

    fn gallery_text(&self, id: i32, text: &str) {
        unsafe {
            SetWindowTextW(self.item(id), window::wide(text).as_ptr());
        }
    }

    /// Draws one page of the filtered action list. `visible` is the same clip
    /// list the six-column page and the library list use, so a card, a list row
    /// and the editor all resolve through `action_clips`.
    pub(crate) fn fill_gallery(
        &self,
        actions: &[Action],
        filter: impl FnOnce() -> Vec<usize>,
        field: i32,
    ) {
        let changed = self.search_changed(&self.gallery_search);
        // Page navigation reuses the filtered order and thumbnail mapping.
        if changed || !matches!(field, PREV | NEXT) {
            let clips = filter();
            self.thumbnails
                .sync_actions(clips.iter().map(|&clip| &actions[clip]));
            self.set_library_clips(clips);
        }
        let visible = self.action_clips.borrow();
        let count = visible.len();
        let last = count.saturating_sub(1) / CARD_COUNT * CARD_COUNT;
        let offset = match field {
            _ if changed => 0,
            PREV => self.gallery_offset.get().saturating_sub(CARD_COUNT),
            NEXT => self.gallery_offset.get() + CARD_COUNT,
            _ => self.gallery_offset.get(),
        }
        .min(last);
        self.gallery_offset.set(offset);
        self.thumbnails.viewport_changed.set(true);
        self.gallery_text(
            STATUS,
            &if count == 0 {
                "没有匹配的动作".into()
            } else {
                format!(
                    "第 {} / {} 页　共 {count} 个动作",
                    offset / CARD_COUNT + 1,
                    last / CARD_COUNT + 1
                )
            },
        );
        unsafe {
            EnableWindow(self.item(PREV), i32::from(offset > 0));
            EnableWindow(self.item(NEXT), i32::from(offset < last));
        }
        for slot in 0..CARD_COUNT {
            let card = self.item(FIRST + slot as i32);
            let Some(&clip) = visible.get(offset + slot) else {
                unsafe {
                    ShowWindow(card, SW_HIDE);
                    SetWindowLongPtrW(card, GWLP_USERDATA, usize::MAX as isize);
                }
                continue;
            };
            self.gallery_text(FIRST + slot as i32, &actions[clip].label);
            // The card carries its row in the thumbnail cache, because the paint
            // callback only sees the control, not the page offset.
            unsafe {
                SetWindowLongPtrW(card, GWLP_USERDATA, (offset + slot) as isize);
                ShowWindow(card, SW_SHOWNA);
                InvalidateRect(card, ptr::null(), 0);
            }
        }
    }

    pub(crate) fn gallery_clip(&self, field: i32) -> Option<usize> {
        let slot = usize::try_from(field - FIRST).ok()?;
        if slot >= CARD_COUNT {
            return None;
        }
        self.action_clip(self.gallery_offset.get() + slot)
    }

    pub(super) fn gallery_range(&self) -> std::ops::Range<usize> {
        let start = self.gallery_offset.get();
        start..(start + CARD_COUNT).min(self.action_clips.borrow().len())
    }
}

/// Paints one 4 × 2 grid card, including its decoded action thumbnail. Returns
/// false for every other control so the page button painter keeps them.
pub(super) fn draw(
    hwnd: HWND,
    draw: &DRAWITEMSTRUCT,
    thumbs: Option<&thumbnails::Thumbnails>,
) -> bool {
    let id = draw.CtlID as i32;
    if !(FIRST..STATUS).contains(&id) {
        return false;
    }
    let p = chrome::palette(hwnd);
    let dpi = layout_dpi(hwnd);
    let px = |value| physical(value, dpi);
    let dc = draw.hDC;
    let r = draw.rcItem;
    chrome::fill(dc, &r, p.card);
    if draw.itemID == u32::MAX {
        return true;
    }
    let index = unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) } as usize;
    if index == usize::MAX {
        return true;
    }
    let pressed = draw.itemState & ODS_SELECTED != 0;
    let focused = draw.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let disabled = draw.itemState & ODS_DISABLED != 0;
    let hot = !disabled && chrome::hovering(draw.hwndItem);
    let (surface, edge) = if pressed {
        (p.tint, p.accent)
    } else if hot {
        (p.tint, p.line)
    } else {
        (p.card, p.line)
    };
    chrome::rounded(
        dc,
        r,
        px(16),
        surface,
        if focused { p.accent } else { edge },
    );
    let inset = px(CARD_INSET);
    let art = RECT {
        left: r.left + inset,
        top: r.top + inset,
        right: r.right - inset,
        bottom: r.bottom - inset - px(CARD_LABEL),
    };
    let radius = px(12);
    chrome::rounded(dc, art, radius, p.checker[1], p.line);
    if let Some(thumbs) = thumbs {
        let saved = unsafe { SaveDC(dc) };
        let region = unsafe {
            CreateRoundRectRgn(
                art.left,
                art.top,
                art.right + 1,
                art.bottom + 1,
                radius,
                radius,
            )
        };
        unsafe {
            SelectClipRgn(dc, region);
            thumbs.paint_row(dc, art, index);
            RestoreDC(dc, saved);
            DeleteObject(region);
        }
    }
    let mut label = [0u16; 256];
    let count = unsafe { GetWindowTextW(draw.hwndItem, label.as_mut_ptr(), label.len() as i32) }
        .max(0) as usize;
    chrome::draw_label(
        dc,
        draw.hwndItem,
        &label[..count],
        RECT {
            left: r.left + px(6),
            right: r.right - px(6),
            top: art.bottom + px(2),
            bottom: r.bottom - px(4),
        },
        if disabled { p.muted } else { p.ink },
        DT_CENTER,
    );
    true
}
