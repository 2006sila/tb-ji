use windows_sys::Win32::Graphics::Gdi::{
    DrawFocusRect, DrawTextW, FillRect, FrameRect, GetStockObject, SelectObject, SetBkColor,
    SetBkMode, SetDCBrushColor, SetTextColor, DC_BRUSH, DT_CENTER, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, HDC, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{ODS_FOCUS, ODS_SELECTED};

use super::*;

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

const WHITE: u32 = rgb(255, 255, 255);
const SIDEBAR: u32 = rgb(249, 251, 253);
const SURFACE: u32 = rgb(245, 247, 250);
const BORDER: u32 = rgb(220, 227, 235);
const INK: u32 = rgb(28, 40, 55);
const MUTED: u32 = rgb(83, 101, 119);
const ACCENT: u32 = rgb(21, 100, 170);
const EMPHASIS: u32 = rgb(229, 241, 252);
pub(super) const PREVIEW_BG: u32 = rgb(237, 243, 251);

fn brush(dc: HDC, color: u32) -> HBRUSH {
    unsafe {
        SetDCBrushColor(dc, color);
        GetStockObject(DC_BRUSH).cast()
    }
}

pub(super) fn fill(dc: HDC, rect: &RECT, color: u32) {
    unsafe { FillRect(dc, rect, brush(dc, color)) };
}

pub(super) fn backdrop(hwnd: HWND, dc: HDC) {
    let dpi = layout_dpi(hwnd);
    let px = |value| physical(value, dpi);
    let rect = |left, top, right, bottom| RECT {
        left: px(left),
        top: px(top),
        right: px(right),
        bottom: px(bottom),
    };
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client) };
    fill(dc, &client, SURFACE);
    fill(
        dc,
        &RECT {
            right: px(146),
            ..client
        },
        SIDEBAR,
    );
    fill(
        dc,
        &RECT {
            left: px(146),
            bottom: px(75),
            ..client
        },
        WHITE,
    );
    fill(
        dc,
        &RECT {
            left: px(145),
            right: px(146),
            ..client
        },
        BORDER,
    );
    for card in [rect(166, 91, 490, 468), rect(500, 91, 735, 447)] {
        fill(dc, &card, WHITE);
        unsafe { FrameRect(dc, &card, brush(dc, BORDER)) };
    }
}

fn is_slider_value(id: i32) -> bool {
    SLIDERS
        .iter()
        .chain(WANDER_SLIDERS.iter())
        .any(|(slider, ..)| *slider + 200 == id)
}

fn static_colors(id: i32) -> (u32, u32) {
    match id {
        pages::BRAND => (INK, SIDEBAR),
        pages::CAPTION => (MUTED, SIDEBAR),
        MEDIA_STATUS | pages::MATERIALS | pages::WELCOME_OVERVIEW | pages::WELCOME_HINT => {
            (MUTED, WHITE)
        }
        _ if is_slider_value(id) => (ACCENT, WHITE),
        _ => (INK, WHITE),
    }
}

pub(super) fn static_color(dc: HDC, control: HWND) -> HBRUSH {
    let id = unsafe { GetDlgCtrlID(control) };
    let (text, background) = static_colors(id);
    unsafe {
        SetTextColor(dc, text);
        SetBkColor(dc, background);
    }
    brush(dc, background)
}

pub(super) fn button(hwnd: HWND, draw: &DRAWITEMSTRUCT, id: i32) {
    let dpi = layout_dpi(hwnd);
    let primary = id == CLOSE;
    let selected = unsafe { GetWindowLongPtrW(hwnd, 0) } == id as isize;
    let pressed = draw.itemState & ODS_SELECTED != 0;
    let (background, text) = if primary {
        (if pressed { rgb(12, 77, 139) } else { ACCENT }, WHITE)
    } else if selected || pressed {
        (EMPHASIS, ACCENT)
    } else {
        (SIDEBAR, INK)
    };
    let dc = draw.hDC;
    fill(dc, &draw.rcItem, background);
    if selected {
        let marker = RECT {
            right: draw.rcItem.left + physical(3, dpi),
            ..draw.rcItem
        };
        fill(dc, &marker, ACCENT);
    }
    let mut bounds = draw.rcItem;
    if !primary {
        bounds.left += physical(14, dpi);
    }
    let mut label = [0u16; 32];
    unsafe {
        let count = GetWindowTextW(draw.hwndItem, label.as_mut_ptr(), label.len() as i32);
        let font = SendMessageW(draw.hwndItem, WM_GETFONT, 0, 0);
        let previous = SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, text);
        let align = if primary { DT_CENTER } else { DT_LEFT };
        DrawTextW(
            dc,
            label.as_ptr(),
            count,
            &mut bounds,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
        if draw.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(dc, &draw.rcItem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_values_past_299_keep_the_accent_color() {
        for id in [299, 300, 319] {
            assert_eq!(static_colors(id), (ACCENT, WHITE));
        }
    }

    #[test]
    fn system_font_caption_and_slider_captions_use_dark_text() {
        for id in [200, 214] {
            assert_eq!(static_colors(id), (INK, WHITE));
        }
    }
}
