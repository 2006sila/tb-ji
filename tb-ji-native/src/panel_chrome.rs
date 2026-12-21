use windows_sys::Win32::Graphics::{
    Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    },
    Gdi::{
        BeginPaint, DrawTextW, EndPaint, FillRect, GetDC, GetStockObject, MapWindowPoints,
        RedrawWindow, ReleaseDC, RoundRect, SelectObject, SetBkColor, SetBkMode, SetDCBrushColor,
        SetDCPenColor, SetTextColor, DC_BRUSH, DC_PEN, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
        DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_ERASE,
        RDW_INVALIDATE, TRANSPARENT,
    },
    GdiPlus::{
        self as gdip, FillModeAlternate, GdiplusStartupInput, GpPath, PixelOffsetModeHalf,
        SmoothingModeAntiAlias8x8,
    },
};
use windows_sys::Win32::UI::{
    Controls::{
        BST_CHECKED, EM_GETMARGINS, ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT,
        ODS_SELECTED, TBM_GETCHANNELRECT, TBM_GETTHUMBRECT, WM_MOUSELEAVE,
    },
    Input::KeyboardAndMouse::{
        GetCapture, IsWindowEnabled, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
        TME_QUERY, TRACKMOUSEEVENT,
    },
    Shell::DefSubclassProc,
};

use super::*;

// Extra window slots: 0 page, 1 theme, 2 dropdown selection (panel.rs), 3 highlight field.
const THEME_OFFSET: i32 = mem::size_of::<isize>() as i32;
const HIGHLIGHT_OFFSET: i32 = THEME_OFFSET * 3;
pub(super) const EXTRA: i32 = THEME_OFFSET * 4;

const fn rgb(hex: u32) -> u32 {
    ((hex & 0xff) << 16) | (hex & 0xff00) | (hex >> 16)
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub surface: u32,
    sidebar: u32,
    pub(crate) card: u32,
    pub(crate) input: u32,
    pub(crate) line: u32,
    pub(crate) ink: u32,
    pub(crate) muted: u32,
    pub(crate) disabled: u32,
    pub(crate) accent: u32,
    pub(crate) tint: u32,
    pub(crate) on_accent: u32,
    danger: u32,
    pub checker: [u32; 2],
}

const LIGHT: Palette = Palette {
    surface: rgb(0xf8f7fc),
    sidebar: rgb(0xf0edf7),
    card: rgb(0xffffff),
    input: rgb(0xfcfbfe),
    line: rgb(0xddd7e8),
    ink: rgb(0x27233c),
    muted: rgb(0x625c76),
    disabled: rgb(0x858094),
    accent: rgb(0x6345b4),
    tint: rgb(0xeee8fc),
    on_accent: rgb(0xffffff),
    danger: rgb(0xb4233f),
    checker: [rgb(0xf7f4fc), rgb(0xeae5f3)],
};

const DARK: Palette = Palette {
    surface: rgb(0x191723),
    sidebar: rgb(0x211d30),
    card: rgb(0x252133),
    input: rgb(0x191624),
    line: rgb(0x443b56),
    ink: rgb(0xf2eefb),
    muted: rgb(0xc2b8d3),
    disabled: rgb(0x9386a7),
    accent: rgb(0xc5afff),
    tint: rgb(0x3b2d53),
    on_accent: rgb(0x261747),
    danger: rgb(0xff9aaa),
    checker: [rgb(0x342d46), rgb(0x2c263b)],
};

pub(super) const PREVIEW_BG: u32 = LIGHT.checker[0];

pub(super) fn studio(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, THEME_OFFSET) != 0 }
}

pub(super) fn palette(hwnd: HWND) -> &'static Palette {
    palette_for(studio(hwnd))
}

pub(crate) fn palette_for(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

pub(super) fn set_theme(hwnd: HWND, dark: bool) {
    unsafe { SetWindowLongPtrW(hwnd, THEME_OFFSET, isize::from(dark)) };
    set_caption(hwnd, dark);
}

pub(crate) fn set_caption(hwnd: HWND, dark: bool) {
    let p = palette_for(dark);
    for (attribute, color) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(dark)),
        (DWMWA_CAPTION_COLOR, p.surface),
        (DWMWA_TEXT_COLOR, p.ink),
    ] {
        // Windows 10 uses the system caption on builds without these attributes.
        unsafe {
            DwmSetWindowAttribute(hwnd, attribute as u32, (&color as *const u32).cast(), 4);
        }
    }
}

pub(super) fn highlight(hwnd: HWND, field: i32) {
    let previous = unsafe { SetWindowLongPtrW(hwnd, HIGHLIGHT_OFFSET, field as isize) };
    if previous != field as isize {
        unsafe {
            RedrawWindow(
                hwnd,
                ptr::null(),
                ptr::null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }
}

pub(crate) fn round_window(hwnd: HWND) {
    let preference = DWMWCP_ROUND;
    // Windows 10 uses its system frame without this Windows 11 attribute.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&preference as *const i32).cast(),
            mem::size_of_val(&preference) as u32,
        );
    }
}

pub(crate) struct RoundedPaint(usize);

impl RoundedPaint {
    pub(crate) fn start() -> io::Result<Self> {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let status = unsafe { gdip::GdiplusStartup(&mut token, &input, ptr::null_mut()) };
        if status == gdip::Ok {
            Ok(Self(token))
        } else {
            Err(io::Error::other(format!(
                "初始化设置窗口绘图失败（GDI+ {status}）"
            )))
        }
    }
}

impl Drop for RoundedPaint {
    fn drop(&mut self) {
        unsafe { gdip::GdiplusShutdown(self.0) };
    }
}

fn brush(dc: HDC, color: u32) -> HBRUSH {
    unsafe {
        SetDCBrushColor(dc, color);
        GetStockObject(DC_BRUSH) as HBRUSH
    }
}

pub(crate) fn fill(dc: HDC, rect: &RECT, color: u32) {
    unsafe { FillRect(dc, rect, brush(dc, color)) };
}

fn argb(color: u32) -> u32 {
    0xff00_0000 | color.swap_bytes() >> 8
}

unsafe fn append_rounded(path: *mut GpPath, rect: RECT, diameter: i32) {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let d = diameter.min(width).min(height);
    if d > 0 {
        gdip::GdipAddPathArcI(path, rect.left, rect.top, d, d, 180., 90.);
        gdip::GdipAddPathArcI(path, rect.right - d, rect.top, d, d, 270., 90.);
        gdip::GdipAddPathArcI(path, rect.right - d, rect.bottom - d, d, d, 0., 90.);
        gdip::GdipAddPathArcI(path, rect.left, rect.bottom - d, d, d, 90., 90.);
        gdip::GdipClosePathFigure(path);
    } else if width > 0 && height > 0 {
        gdip::GdipAddPathRectangleI(path, rect.left, rect.top, width, height);
    }
}

unsafe fn rounded_path(path: *mut GpPath, rect: RECT, diameter: i32) {
    gdip::GdipResetPath(path);
    append_rounded(path, rect, diameter);
}

fn outline(dc: HDC, outer: RECT, thickness: i32, diameter: i32, color: u32) {
    let inner = RECT {
        left: outer.left + thickness,
        top: outer.top + thickness,
        right: outer.right - thickness,
        bottom: outer.bottom - thickness,
    };
    if inner.right <= inner.left || inner.bottom <= inner.top {
        return;
    }
    unsafe {
        let mut graphics = ptr::null_mut();
        let mut path = ptr::null_mut();
        let mut brush = ptr::null_mut();
        let ready = gdip::GdipCreateFromHDC(dc, &mut graphics) == gdip::Ok
            && gdip::GdipCreatePath(FillModeAlternate, &mut path) == gdip::Ok
            && gdip::GdipCreateSolidFill(argb(color), &mut brush) == gdip::Ok;
        if ready {
            gdip::GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
            gdip::GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
            append_rounded(path, outer, diameter);
            gdip::GdipStartPathFigure(path);
            append_rounded(path, inner, diameter - 2 * thickness);
            gdip::GdipFillPath(graphics, brush.cast(), path);
        }
        if !brush.is_null() {
            gdip::GdipDeleteBrush(brush.cast());
        }
        if !path.is_null() {
            gdip::GdipDeletePath(path);
        }
        if !graphics.is_null() {
            gdip::GdipDeleteGraphics(graphics);
        }
    }
}

pub(crate) fn rounded(dc: HDC, rect: RECT, diameter: i32, color: u32, border: u32) {
    let drawn = unsafe {
        let mut graphics = ptr::null_mut();
        let mut path = ptr::null_mut();
        let mut brush = ptr::null_mut();
        let ready = gdip::GdipCreateFromHDC(dc, &mut graphics) == gdip::Ok
            && gdip::GdipCreatePath(FillModeAlternate, &mut path) == gdip::Ok
            && gdip::GdipCreateSolidFill(argb(border), &mut brush) == gdip::Ok;
        if ready {
            gdip::GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
            gdip::GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
            rounded_path(path, rect, diameter);
            gdip::GdipFillPath(graphics, brush.cast(), path);
            if color != border && rect.right - rect.left > 2 && rect.bottom - rect.top > 2 {
                let inner = RECT {
                    left: rect.left + 1,
                    top: rect.top + 1,
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                };
                rounded_path(path, inner, diameter - 2);
                gdip::GdipSetSolidFillColor(brush, argb(color));
                gdip::GdipFillPath(graphics, brush.cast(), path);
            }
        }
        if !brush.is_null() {
            gdip::GdipDeleteBrush(brush.cast());
        }
        if !path.is_null() {
            gdip::GdipDeletePath(path);
        }
        if !graphics.is_null() {
            gdip::GdipDeleteGraphics(graphics);
        }
        ready
    };
    if drawn {
        return;
    }
    unsafe {
        let old_brush = SelectObject(dc, brush(dc, color));
        let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, border);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            diameter,
            diameter,
        );
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
    }
}

fn stroke<const N: usize>(dc: HDC, points: &[(f32, f32); N], width: f32, color: u32) {
    unsafe {
        let mut graphics = ptr::null_mut();
        if gdip::GdipCreateFromHDC(dc, &mut graphics) != gdip::Ok {
            return;
        }
        let mut pen = ptr::null_mut();
        if gdip::GdipCreatePen1(argb(color), width, gdip::UnitPixel, &mut pen) == gdip::Ok {
            gdip::GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
            gdip::GdipSetPenStartCap(pen, gdip::LineCapRound);
            gdip::GdipSetPenEndCap(pen, gdip::LineCapRound);
            gdip::GdipSetPenLineJoin(pen, gdip::LineJoinRound);
            let vertices = points.map(|(x, y)| gdip::PointF { X: x, Y: y });
            gdip::GdipDrawLines(graphics, pen, vertices.as_ptr(), N as i32);
            gdip::GdipDeletePen(pen);
        }
        gdip::GdipDeleteGraphics(graphics);
    }
}

fn checkmark(dc: HDC, bounds: RECT, dpi: u32, color: u32) {
    let x = (bounds.left + bounds.right) as f32 / 2.;
    let y = (bounds.top + bounds.bottom) as f32 / 2.;
    let s = dpi as f32 / 96.;
    stroke(
        dc,
        &[
            (x - 4. * s, y),
            (x - 1.2 * s, y + 2.6 * s),
            (x + 4. * s, y - 3. * s),
        ],
        1.65 * s,
        color,
    );
}

pub(super) fn hovering(control: HWND) -> bool {
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) != 0 && WindowFromPoint(cursor) == control }
}

pub(super) fn paint_popup_scrollbar(parent: HWND, dc: HDC, track: RECT, top: i32, bottom: i32) {
    let p = palette(parent);
    fill(dc, &track, p.card);
    let dpi = layout_dpi(parent);
    let width = physical(4, dpi);
    let left = (track.left + track.right - width) / 2;
    let inset = physical(6, dpi).min((bottom - top) / 4);
    let thumb = RECT {
        left,
        right: left + width,
        top: top + inset,
        bottom: bottom - inset,
    };
    if thumb.top < thumb.bottom {
        let color = mix(p.card, p.accent, 3);
        rounded(dc, thumb, width, color, color);
    }
}

pub(super) fn client_dips(hwnd: HWND, dpi: u32) -> (i32, i32) {
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client) };
    let dip = |value| (value * 96 + dpi as i32 / 2) / dpi as i32;
    (dip(client.right), dip(client.bottom))
}

pub(super) fn backdrop(hwnd: HWND, dc: HDC) {
    let dpi = layout_dpi(hwnd);
    let px = |value| physical(value, dpi);
    let scale = |rect: RECT| RECT {
        left: px(rect.left),
        top: px(rect.top),
        right: px(rect.right),
        bottom: px(rect.bottom),
    };
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client) };
    let p = palette(hwnd);
    fill(dc, &client, p.surface);
    fill(
        dc,
        &RECT {
            right: px(pages::SIDEBAR_WIDTH),
            ..client
        },
        p.sidebar,
    );
    fill(
        dc,
        &RECT {
            left: px(pages::SIDEBAR_WIDTH - 1),
            right: px(pages::SIDEBAR_WIDTH),
            ..client
        },
        p.line,
    );
    let actions = action_page(hwnd);
    let cards = if actions {
        let (width, height) = client_dips(hwnd, dpi);
        let cards = pages::action_cards(width, height);
        [cards.library, cards.editor, cards.preview]
    } else {
        let (width, height) = client_dips(hwnd, dpi);
        let cards = pages::page_cards(width, height);
        if matches!(
            unsafe { GetWindowLongPtrW(hwnd, 0) } as i32,
            grid::PAGE | gallery::PAGE
        ) {
            [
                RECT {
                    right: cards.preview.right,
                    ..cards.settings
                },
                RECT::default(),
                RECT::default(),
            ]
        } else {
            [cards.settings, cards.preview, RECT::default()]
        }
    };
    for card in cards.into_iter().filter(|rect| rect.right > rect.left) {
        rounded(dc, scale(card), px(28), p.card, p.line);
    }
    if actions {
        action_rules(hwnd, dc, dpi, p);
    }
    paint_edit_frames(hwnd, dc, dpi, p);
    paint_highlight(hwnd, dc, dpi, p);
}

fn visible_window(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0
}

fn window_bounds(parent: HWND, control: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(control, &mut rect);
        MapWindowPoints(
            ptr::null_mut(),
            parent,
            (&mut rect as *mut RECT).cast::<POINT>(),
            2,
        );
    }
    rect
}

fn include_bounds(rect: &mut RECT, other: RECT) {
    rect.left = rect.left.min(other.left);
    rect.top = rect.top.min(other.top);
    rect.right = rect.right.max(other.right);
    rect.bottom = rect.bottom.max(other.bottom);
}

fn paint_highlight(hwnd: HWND, dc: HDC, dpi: u32, p: &Palette) {
    let field = unsafe { GetWindowLongPtrW(hwnd, HIGHLIGHT_OFFSET) } as i32;
    if field == 0 {
        return;
    }
    let control = unsafe { GetDlgItem(hwnd, field) };
    if !visible_window(control) {
        return;
    }
    let px = |value| physical(value, dpi);
    let mut rect = window_bounds(hwnd, control);
    if is_editor(field) {
        rect.left -= px(EDIT_INSET_X);
        rect.right += px(EDIT_INSET_X);
        rect.top -= px(EDIT_INSET_Y);
        rect.bottom += px(EDIT_INSET_Y);
    } else if is_slider(field) {
        for id in [field + 100, field + 200] {
            let part = unsafe { GetDlgItem(hwnd, id) };
            if visible_window(part) {
                include_bounds(&mut rect, window_bounds(hwnd, part));
            }
        }
    } else if combo_fields().any(|combo| combo == field) {
        let label = unsafe { GetDlgItem(hwnd, field + 100) };
        if visible_window(label) {
            let label_rect = window_bounds(hwnd, label);
            if label_rect.right <= rect.left
                && rect.left - label_rect.right <= px(2)
                && label_rect.top < rect.bottom
                && label_rect.bottom > rect.top
            {
                include_bounds(&mut rect, label_rect);
            }
        }
    }
    // WS_CLIPCHILDREN keeps the outline outside adjacent controls.
    let thickness = px(2).max(1);
    let outset = thickness + px(1);
    let outer = RECT {
        left: rect.left - outset,
        top: rect.top - outset,
        right: rect.right + outset,
        bottom: rect.bottom + outset,
    };
    outline(dc, outer, thickness, px(16) + 2 * outset, p.accent);
}

pub(super) fn is_editor(id: i32) -> bool {
    ACTION_EDITS.contains(&id)
        || matches!(
            id,
            CUSTOM_LINES | CLICK_LINES | ACTION_QUERY | manual::QUERY | NAME_EDIT | BIRTH_EDIT
        )
}

fn paint_edit_frames(hwnd: HWND, dc: HDC, dpi: u32, p: &Palette) {
    let (width, height) = client_dips(hwnd, dpi);
    let px = |value| physical(value, dpi);
    let focused = unsafe { GetFocus() };
    pages::layout_page(
        width,
        height,
        unsafe { GetWindowLongPtrW(hwnd, 0) } as i32,
        |id, x, y, w, h| {
            if is_editor(id) {
                let edit = unsafe { GetDlgItem(hwnd, id) };
                if unsafe { IsWindowVisible(edit) } == 0 {
                    return;
                }
                rounded(
                    dc,
                    RECT {
                        left: px(x),
                        top: px(y),
                        right: px(x + w),
                        bottom: px(y + h),
                    },
                    px(16),
                    p.input,
                    if edit == focused { p.accent } else { p.line },
                );
            }
        },
    );
}

fn action_rules(hwnd: HWND, dc: HDC, dpi: u32, p: &Palette) {
    let (width, height) = client_dips(hwnd, dpi);
    let cards = pages::action_cards(width, height);
    let px = |value| physical(value, dpi);
    let line = |x, y, end| {
        let y = px(y);
        fill(
            dc,
            &RECT {
                left: px(x),
                top: y,
                right: px(end),
                bottom: y + 1,
            },
            p.line,
        );
    };
    pages::layout(width, height, true, |id, _, y, _, h| match id {
        ACTION_PACK_IN => line(cards.library.left + 1, y - 5, cards.library.right - 1),
        ACTION_APPLY => line(cards.editor.left + 10, y - 5, cards.editor.right - 10),
        pages::ACTION_EDITOR_TITLE => {
            line(cards.editor.left + 1, y + h + 3, cards.editor.right - 1)
        }
        ACTION_BG => line(cards.preview.left + 9, y - 4, cards.preview.right - 9),
        MEDIA_STATUS => {
            let top = px(y - 2);
            fill(
                dc,
                &RECT {
                    left: 0,
                    top,
                    right: px(width),
                    bottom: px(height),
                },
                p.surface,
            );
            line(0, y - 2, width);
        }
        _ => {}
    });
}

pub(super) fn is_slider(id: i32) -> bool {
    SLIDERS
        .iter()
        .chain(WANDER_SLIDERS.iter())
        .chain([&SPEED_SLIDER, &COOL_SLIDER])
        .any(|(slider, ..)| *slider == id)
}

pub(super) fn slider(hwnd: HWND, control: HWND, dc: HDC) {
    let p = palette(hwnd);
    let dpi = layout_dpi(hwnd);
    let px = |dips| physical(dips, dpi);
    let mut client = RECT::default();
    let mut channel = RECT::default();
    let mut thumb = RECT::default();
    let (enabled, focused) = unsafe {
        GetClientRect(control, &mut client);
        SendMessageW(
            control,
            TBM_GETCHANNELRECT,
            0,
            (&mut channel as *mut RECT) as isize,
        );
        SendMessageW(
            control,
            TBM_GETTHUMBRECT,
            0,
            (&mut thumb as *mut RECT) as isize,
        );
        (IsWindowEnabled(control) != 0, GetFocus() == control)
    };
    fill(dc, &client, p.card);

    let x = (thumb.left + thumb.right) / 2;
    let y = (client.top + client.bottom) / 2;
    let track_height = px(4);
    let dragging = enabled && unsafe { GetCapture() == control };
    let hot = enabled && hovering(control);
    let knob = px(if dragging { 16 } else { 14 });
    let track = RECT {
        left: channel.left.min(x),
        right: channel.right.max(x),
        top: y - track_height / 2,
        bottom: y - track_height / 2 + track_height,
    };
    rounded(dc, track, track_height, p.line, p.line);
    let color = if enabled { p.accent } else { p.disabled };
    if x > track.left {
        let fill = RECT { right: x, ..track };
        rounded(dc, fill, track_height, color, color);
    }
    let circle = |diameter| {
        let left = x - diameter / 2;
        let top = y - diameter / 2;
        RECT {
            left,
            top,
            right: left + diameter,
            bottom: top + diameter,
        }
    };
    if enabled && (focused || hot) {
        let halo = px(22).min(client.bottom - client.top);
        let edge = if focused { color } else { p.tint };
        rounded(dc, circle(halo), halo, p.tint, edge);
    }
    rounded(dc, circle(knob), knob, color, color);
}

fn static_colors(p: &Palette, id: i32, actions: bool) -> (u32, u32) {
    match id {
        pages::BRAND => (p.ink, p.sidebar),
        pages::CAPTION => (p.muted, p.sidebar),
        pages::HEADING => (p.ink, p.surface),
        MEDIA_STATUS if actions => (p.muted, p.surface),
        pages::ACTION_NOTE | pages::ACTION_FOOTER => (p.muted, p.surface),
        pages::ACTION_PREVIEW_NAME | pages::ACTION_TIME => (p.muted, p.card),
        manual::STATUS | manual::TOPICS => (p.accent, p.card),
        MEDIA_STATUS | pages::MATERIALS | manual::HINT => (p.muted, p.card),
        _ if pages::NAV_GROUPS.iter().any(|(group, _)| *group == id) => (p.muted, p.sidebar),
        _ if ACTION_EDITS.contains(&id) => (p.disabled, p.input),
        grid::CLICK_NAMES | grid::IDLE_NAMES => (p.accent, p.card),
        grid::SLEEP_NOTE | grid::MODE_HINT | AUTO_STATUS | AUTO_HELP => (p.muted, p.card),
        bindings::TITLE | bindings::EVENTS_TITLE | AUTO_TITLE => (p.accent, p.card),
        bindings::HELP | EMOTION_NOTE => (p.muted, p.card),
        COMPANION_ROUTINE_TITLE | COMPANION_STATS_TITLE => (p.accent, p.card),
        COMPANION_ROUTINE | COMPANION_STATS | COMPANION_NOTE => (p.muted, p.card),
        COMPANION_NAME_LABEL | COMPANION_BIRTH_LABEL => (p.muted, p.card),
        COMPANION_BIRTH_ERROR => (p.danger, p.card),
        _ if is_slider(id - 200) => (p.accent, p.card),
        _ => (p.ink, p.card),
    }
}

pub(super) fn control_color(hwnd: HWND, dc: HDC, control: HWND, message: u32) -> HBRUSH {
    let id = unsafe { GetDlgCtrlID(control) };
    let p = palette(hwnd);
    let (text, background) = match message {
        WM_CTLCOLOREDIT => (p.ink, p.input),
        WM_CTLCOLORLISTBOX => (p.ink, p.card),
        _ => static_colors(p, id, action_page(hwnd)),
    };
    unsafe {
        SetTextColor(dc, text);
        SetBkColor(dc, background);
    }
    brush(dc, background)
}

pub(super) fn draw_label(
    dc: HDC,
    control: HWND,
    text: &[u16],
    bounds: RECT,
    color: u32,
    align: u32,
) {
    draw_text(
        dc,
        unsafe { SendMessageW(control, WM_GETFONT, 0, 0) } as HFONT,
        text,
        bounds,
        color,
        align,
    );
}

fn draw_text(dc: HDC, font: HFONT, text: &[u16], mut bounds: RECT, color: u32, align: u32) {
    unsafe {
        let previous = SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut bounds,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, previous);
    }
}

pub(super) fn button(hwnd: HWND, draw: &DRAWITEMSTRUCT, id: i32) {
    let px = |value| physical(value, layout_dpi(hwnd));
    let p = palette(hwnd);
    let actions = action_page(hwnd);
    let nav = pages::NAV.iter().position(|button| *button == id);
    let search = id == manual::SEARCH;
    let sidebar = nav.is_some() || search;
    let primary = matches!(id, ACTION_APPLY | ACTION_PREVIEW | CLOSE | manual::GO);
    let flat = actions && matches!(id, ACTION_PACK_IN | ACTION_PACK_OUT | ACTION_REMOVE);
    let active = unsafe { GetWindowLongPtrW(hwnd, 0) } as i32;
    let view = pages::view(id);
    let selected = nav.is_some() && pages::section(active) == id
        || search && active == manual::SEARCH
        || view == Some(active)
        || (manual::CATEGORIES..manual::END_CATEGORIES).contains(&id)
            && unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) } != 0;
    let pressed = draw.itemState & ODS_SELECTED != 0;
    let disabled = draw.itemState & ODS_DISABLED != 0;
    let focused = draw.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let hot = !disabled && hovering(draw.hwndItem);
    let outside = if sidebar {
        p.sidebar
    } else if matches!(id, CLOSE | THEME | pages::ACTION_BACK | ACTION_HISTORY_OPEN)
        || view.is_some()
    {
        p.surface
    } else {
        p.card
    };
    let (background, edge, text) = if disabled {
        (
            outside,
            if sidebar || flat { outside } else { p.line },
            p.disabled,
        )
    } else if primary {
        let color = if pressed {
            mix(p.accent, p.ink, 4)
        } else if hot {
            mix(p.accent, p.ink, 8)
        } else {
            p.accent
        };
        (color, color, p.on_accent)
    } else if pressed {
        (p.tint, p.accent, p.accent)
    } else if selected || hot {
        (p.tint, p.tint, p.accent)
    } else if sidebar || flat {
        (outside, outside, if flat { p.muted } else { p.ink })
    } else {
        (p.card, p.line, p.ink)
    };
    let dc = draw.hDC;
    fill(dc, &draw.rcItem, outside);
    let edge = if focused && !disabled {
        if primary && !pressed {
            p.ink
        } else {
            p.accent
        }
    } else {
        edge
    };
    if background != outside || edge != outside {
        rounded(dc, draw.rcItem, px(16), background, edge);
    }
    let mut bounds = draw.rcItem;
    let mut label = [0u16; 128];
    let count = unsafe { GetWindowTextW(draw.hwndItem, label.as_mut_ptr(), label.len() as i32) };
    let label = &label[..count as usize];
    let left_aligned = sidebar || flat && id != ACTION_REMOVE;
    if left_aligned {
        bounds.left += px(9);
    }
    let icon = if let Some(nav) = nav {
        Some(
            [
                0xe790, 0xe714, 0xe815, 0xeb52, 0xe7f4, 0xe708, 0xe8f2, 0xe823, 0xe713, 0xe897,
            ][nav],
        )
    } else if search {
        Some(0xe721)
    } else if actions {
        match id {
            ACTION_PREVIEW => Some(0),
            ACTION_PAGE_IMPORT if bounds.right - bounds.left >= px(80) => Some(0),
            ACTION_PACK_IN | ACTION_PACK_OUT if bounds.right - bounds.left >= px(82) => Some(0),
            _ => None,
        }
    } else {
        None
    };
    if let Some(icon) = icon {
        let font = unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) } as HFONT;
        if icon == 0 || !font.is_null() {
            let left = if left_aligned {
                bounds.left
            } else {
                bounds.left + px(if id == ACTION_PAGE_IMPORT { 2 } else { 5 })
            };
            let icon_area = RECT {
                left,
                right: left + px(15),
                ..bounds
            };
            if icon == 0 {
                action_icon(
                    dc,
                    icon_area,
                    layout_dpi(hwnd),
                    text,
                    id,
                    label.first() == Some(&('停' as u16)),
                );
            } else {
                draw_text(dc, font, &[icon], icon_area, text, DT_CENTER);
            }
            bounds.left = icon_area.right + px(if id == ACTION_PAGE_IMPORT { 1 } else { 4 });
            if !left_aligned {
                bounds.right -= px(2);
            }
        }
    }
    draw_label(
        dc,
        draw.hwndItem,
        label,
        bounds,
        text,
        if left_aligned { DT_LEFT } else { DT_CENTER },
    );
}

fn mix(base: u32, overlay: u32, divisor: u32) -> u32 {
    let channel = |shift| {
        let a = (base >> shift) & 0xffu32;
        let b = (overlay >> shift) & 0xffu32;
        ((a * (divisor - 1) + b) / divisor) << shift
    };
    channel(0) | channel(8) | channel(16)
}

fn action_icon(dc: HDC, bounds: RECT, dpi: u32, color: u32, id: i32, stop: bool) {
    let x = (bounds.left + bounds.right) as f32 / 2.;
    let y = (bounds.top + bounds.bottom) as f32 / 2.;
    let s = dpi as f32 / 96.;
    let point = |dx: f32, dy: f32| (x + dx * s, y + dy * s);
    let width = 1.4 * s;
    if id == ACTION_PREVIEW {
        if stop {
            let half = physical(4, dpi);
            let rect = RECT {
                left: x as i32 - half,
                top: y as i32 - half,
                right: x as i32 + half,
                bottom: y as i32 + half,
            };
            rounded(dc, rect, physical(2, dpi), color, color);
        } else {
            stroke(
                dc,
                &[
                    point(-3., -4.),
                    point(4., 0.),
                    point(-3., 4.),
                    point(-3., -4.),
                ],
                width,
                color,
            );
        }
    } else {
        let direction = if id == ACTION_PACK_OUT { -1. } else { 1. };
        stroke(dc, &[point(0., -5.), point(0., 2.)], width, color);
        let tip = direction * 3. - 1.;
        stroke(
            dc,
            &[
                point(-2.5, tip - direction * 2.5),
                point(0., tip),
                point(2.5, tip - direction * 2.5),
            ],
            width,
            color,
        );
        stroke(
            dc,
            &[point(-5., 2.), point(-5., 5.), point(5., 5.), point(5., 2.)],
            width,
            color,
        );
    }
}

fn combo_text(control: HWND, item: usize, mut draw: impl FnMut(&[u16])) {
    unsafe {
        let len = SendMessageW(control, CB_GETLBTEXTLEN, item, 0);
        if len == CB_ERR as isize {
            return;
        }
        let len = len as usize;
        let mut small = [0u16; 64];
        let mut large;
        let label = if len < small.len() {
            &mut small[..=len]
        } else {
            large = vec![0; len + 1];
            &mut large[..]
        };
        SendMessageW(control, CB_GETLBTEXT, item, label.as_mut_ptr() as isize);
        draw(&label[..len]);
    }
}

pub(super) fn combo(hwnd: HWND, draw: &DRAWITEMSTRUCT) {
    let p = palette(hwnd);
    let dpi = layout_dpi(hwnd);
    let px = |value| physical(value, dpi);
    let control = draw.hwndItem;
    let dc = draw.hDC;
    if draw.itemState & ODS_COMBOBOXEDIT != 0 {
        return;
    }
    fill(dc, &draw.rcItem, p.card);
    if draw.itemID == u32::MAX {
        return;
    }
    // The native popup moves its current row while it is open. The checkmark
    // belongs to the value captured before opening, independent of navigation.
    let opening_choice = unsafe { GetWindowLongPtrW(hwnd, DROPDOWN_SELECTION) }.abs() - 2;
    let selected = opening_choice == draw.itemID as isize;
    let highlighted = draw.itemState & ODS_SELECTED != 0;
    let scroll_inset = if draw.CtlID == ACTION_NEXT as u32 {
        super::combo_popup::unused_scrollbar_width(control)
    } else {
        0
    };
    let row = RECT {
        left: draw.rcItem.left + px(3),
        right: draw.rcItem.right - px(3) - scroll_inset,
        top: draw.rcItem.top + px(1),
        bottom: draw.rcItem.bottom - px(1),
    };
    if selected || highlighted {
        let edge = if highlighted { p.line } else { p.tint };
        rounded(dc, row, px(8), p.tint, edge);
    }
    let color = if draw.itemState & ODS_DISABLED != 0 {
        p.disabled
    } else if selected {
        p.accent
    } else {
        p.ink
    };
    let bounds = RECT {
        left: row.left + px(7),
        right: row.right - px(21),
        ..row
    };
    combo_text(control, draw.itemID as usize, |label| {
        draw_label(dc, control, label, bounds, color, DT_LEFT);
    });
    if selected {
        checkmark(
            dc,
            RECT {
                left: bounds.right,
                ..row
            },
            dpi,
            color,
        );
    }
}

fn combo_face(control: HWND, dc: HDC) {
    let hwnd = unsafe { GetParent(control) };
    let p = palette(hwnd);
    let dpi = layout_dpi(hwnd);
    let px = |value| physical(value, dpi);
    let mut rect = RECT::default();
    unsafe { GetClientRect(control, &mut rect) };
    fill(dc, &rect, p.card);
    let disabled = unsafe { IsWindowEnabled(control) } == 0;
    let opened = unsafe { SendMessageW(control, CB_GETDROPPEDSTATE, 0, 0) } != 0;
    let focused = !disabled && (unsafe { GetFocus() } == control || opened);
    let hot = !disabled && hovering(control);
    rounded(
        dc,
        rect,
        px(14),
        if hot || opened { p.tint } else { p.input },
        if focused { p.accent } else { p.line },
    );
    let color = if disabled { p.disabled } else { p.ink };
    let selected = unsafe { SendMessageW(control, CB_GETCURSEL, 0, 0) };
    if selected >= 0 {
        let bounds = RECT {
            left: px(6),
            right: rect.right - px(18),
            ..rect
        };
        combo_text(control, selected as usize, |label| {
            draw_label(dc, control, label, bounds, color, DT_LEFT);
        });
    }
    let x = (rect.right - px(9)) as f32;
    let y = (rect.top + rect.bottom) as f32 / 2.;
    let s = dpi as f32 / 96.;
    let d = if opened { -s } else { s };
    stroke(
        dc,
        &[(x - 3. * s, y - d), (x, y + 1.7 * d), (x + 3. * s, y - d)],
        1.4 * s,
        color,
    );
}

fn paint_control(hwnd: HWND, dc: HDC, combo: bool) {
    if combo {
        combo_face(hwnd, dc);
    } else {
        checkbox(hwnd, dc);
    }
}

pub(super) fn action_item(
    hwnd: HWND,
    draw: &DRAWITEMSTRUCT,
    thumbnails: Option<&thumbnails::Thumbnails>,
) {
    let p = palette(hwnd);
    let px = |value| physical(value, layout_dpi(hwnd));
    let dc = draw.hDC;
    fill(dc, &draw.rcItem, p.card);
    if draw.itemID == u32::MAX {
        return;
    }
    let r = draw.rcItem;
    let card = RECT {
        left: r.left + px(2),
        top: r.top + px(1),
        right: r.right - px(3),
        bottom: r.bottom - px(1),
    };
    let selected = draw.itemState & ODS_SELECTED != 0;
    let focused = draw.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    if selected || focused {
        let background = if selected { p.tint } else { p.card };
        let edge = if focused { p.accent } else { p.line };
        rounded(dc, card, px(16), background, edge);
    }
    let control = draw.hwndItem;
    let count = unsafe { SendMessageW(control, LB_GETTEXTLEN, draw.itemID as usize, 0) };
    if count < 0 {
        return;
    }
    let mut label = vec![0u16; count as usize + 1];
    unsafe {
        SendMessageW(
            control,
            LB_GETTEXT,
            draw.itemID as usize,
            label.as_mut_ptr() as isize,
        )
    };
    let size = (card.bottom - card.top - px(8)).clamp(px(16), px(42));
    let top = (card.top + card.bottom - size) / 2;
    let tile = RECT {
        left: card.left + px(5),
        top,
        right: card.left + px(5) + size,
        bottom: top + size,
    };
    rounded(dc, tile, px(10), p.checker[1], p.line);
    if let Some(thumbnails) = thumbnails {
        thumbnails.paint_row(dc, tile, draw.itemID as usize);
    }
    let label_rect = RECT {
        left: tile.right + px(5),
        right: card.right - px(if selected { 15 } else { 5 }),
        top: card.top + 1,
        bottom: card.bottom - 1,
    };
    let split = label[..count as usize]
        .iter()
        .position(|code| *code == b'\n' as u16)
        .unwrap_or(count as usize);
    let title_bottom = (label_rect.top + label_rect.bottom) / 2;
    let row_font = unsafe { GetDlgItem(hwnd, pages::ACTION_TIME) };
    draw_label(
        dc,
        row_font,
        &label[..split],
        RECT {
            bottom: if split < count as usize {
                title_bottom
            } else {
                label_rect.bottom
            },
            ..label_rect
        },
        p.ink,
        DT_LEFT,
    );
    if split < count as usize {
        draw_label(
            dc,
            row_font,
            &label[split + 1..count as usize],
            RECT {
                top: title_bottom,
                ..label_rect
            },
            p.muted,
            DT_LEFT,
        );
    }
    if selected {
        draw_label(
            dc,
            control,
            &[0x203a],
            RECT {
                left: label_rect.right,
                right: card.right - px(2),
                ..card
            },
            p.muted,
            DT_CENTER,
        );
    }
}

fn checkbox(control: HWND, dc: HDC) {
    let mut rect = RECT::default();
    unsafe { GetClientRect(control, &mut rect) };
    let parent = unsafe { GetParent(control) };
    let id = unsafe { GetDlgCtrlID(control) };
    let p = palette(parent);
    let dpi = layout_dpi(parent);
    let px = |value| physical(value, dpi);
    let state = unsafe { SendMessageW(control, BM_GETSTATE, 0, 0) } as u32;
    let checked = state & BST_CHECKED != 0;
    let enabled = unsafe { IsWindowEnabled(control) } != 0;
    let focused = enabled && unsafe { GetFocus() } == control;
    let hot = enabled && (hovering(control) || state & BST_PUSHED != 0);
    let mut label = [0u16; 128];
    let count = unsafe { GetWindowTextW(control, label.as_mut_ptr(), label.len() as i32) };
    let label = &label[..count as usize];
    fill(dc, &rect, p.card);

    if let Some(segment) = ACTION_BACKGROUNDS.iter().position(|&(item, _)| item == id) {
        let mut preview = RECT::default();
        unsafe { GetClientRect(GetDlgItem(parent, pages::PREVIEW), &mut preview) };
        let stacked = rect.right == preview.right;
        let mut shape = rect;
        if !stacked && segment != 0 {
            shape.left -= px(6);
        }
        if !stacked && segment != ACTION_BACKGROUNDS.len() - 1 {
            shape.right += px(6);
        }
        let (surface, edge) = if !enabled {
            (if checked { p.tint } else { p.input }, p.line)
        } else if checked {
            (p.accent, p.accent)
        } else if hot {
            (p.tint, p.accent)
        } else if focused {
            (p.input, p.accent)
        } else {
            (p.input, p.line)
        };
        rounded(dc, shape, px(12), surface, edge);
        if !stacked && segment != 0 {
            fill(dc, &RECT { right: 1, ..rect }, p.line);
        }
        let color = if !enabled {
            p.disabled
        } else if checked {
            p.on_accent
        } else if hot || focused {
            p.accent
        } else {
            p.ink
        };
        draw_label(dc, control, label, rect, color, DT_CENTER);
        if focused && enabled {
            let line = RECT {
                left: rect.left + px(8),
                right: rect.right - px(8),
                top: rect.bottom - px(4),
                bottom: rect.bottom - px(2),
            };
            fill(dc, &line, if checked { p.on_accent } else { p.accent });
        }
        return;
    }

    let cell = (grid::ROWS..grid::END).contains(&id)
        || (grid::BATCH_FIRST..grid::BATCH_ROW_END).contains(&id);
    let switch = (grid::ROWS..grid::END).contains(&id) && (id - grid::ROWS) % 6 == 1
        || matches!(
            id,
            MIRROR
                | TURN
                | HIDE_GEAR
                | LAUNCH_AT_LOGIN
                | FULL_SCREEN_HIDE
                | RESUME_GREETING
                | BATTERY_REACTIONS
                | manual::DAILY
                | QUIET
                | ACTION_NO_MIRROR
                | IDLE_ACTIONS
                | AUTO_ENABLED
                | AUTO_INCLUDE
                | DRAG_ELASTIC
                | DRAG_THROW
                | THROW_GRAVITY
                | THROW_BOUNCE
                | IMPACT_FEEDBACK
                | RANDOM_SLEEP
                | DREAM_TALK
                | BREAK_NUDGE
                | AUTO_PAIRS
                | EMOTION_ENABLED
                ..=EMOTION_LINES
                    | ROUTINE_ENABLED
                    | STATS_ENABLED
                    | NAME_ON
                    | RICH_ON
                    | RETURN_ON
                    | HOLIDAY_ON
                    | BIRTH_ON
                    | ANNIV_ON
        );
    let width = px(if switch { 30 } else { 16 });
    let height = px(16);
    let top = (rect.bottom - height) / 2;
    let left = if cell {
        (rect.right - width) / 2
    } else if switch {
        rect.right - width - px(2)
    } else {
        px(2)
    };
    let icon = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    let accent = if enabled { p.accent } else { p.disabled };
    let surface = if checked {
        accent
    } else if hot {
        p.tint
    } else {
        p.input
    };
    let edge = if checked || hot || focused {
        accent
    } else if enabled {
        p.muted
    } else {
        p.line
    };
    rounded(dc, icon, px(if switch { 16 } else { 5 }), surface, edge);
    if switch {
        let left = icon.left + if checked { width - px(13) } else { px(3) };
        let knob = RECT {
            left,
            top: top + px(3),
            right: left + px(10),
            bottom: icon.bottom - px(3),
        };
        let color = if checked {
            p.on_accent
        } else if enabled {
            p.muted
        } else {
            p.disabled
        };
        rounded(dc, knob, px(10), color, color);
    } else if checked {
        checkmark(dc, icon, dpi, p.on_accent);
    }
    if cell {
        return;
    }
    let text = RECT {
        left: if switch { px(2) } else { icon.right + px(7) },
        right: if switch {
            icon.left - px(6)
        } else {
            rect.right - px(2)
        },
        ..rect
    };
    draw_label(
        dc,
        control,
        label,
        text,
        if enabled { p.ink } else { p.disabled },
        DT_LEFT,
    );
    if focused {
        let line = RECT {
            top: icon.bottom + 1,
            bottom: icon.bottom + 2,
            ..icon
        };
        fill(dc, &line, p.accent);
    }
}

pub(super) fn action_badge(hwnd: HWND, draw: &DRAWITEMSTRUCT) {
    let p = palette(hwnd);
    let mut label = [0u16; 96];
    let count = unsafe { GetWindowTextW(draw.hwndItem, label.as_mut_ptr(), label.len() as i32) };
    fill(draw.hDC, &draw.rcItem, p.card);
    if count > 0 {
        rounded(
            draw.hDC,
            draw.rcItem,
            physical(14, layout_dpi(hwnd)),
            p.tint,
            p.tint,
        );
        let id = &label[..count as usize];
        let caption = if id
            .iter()
            .copied()
            .take("imported:".len())
            .eq("imported:".encode_utf16())
        {
            &['导' as u16, '入' as u16, '动' as u16, '作' as u16][..]
        } else {
            id
        };
        draw_label(
            draw.hDC,
            draw.hwndItem,
            caption,
            draw.rcItem,
            p.accent,
            DT_CENTER,
        );
    }
}

pub(super) fn action_progress(hwnd: HWND, draw: &DRAWITEMSTRUCT) {
    let p = palette(hwnd);
    let height = physical(3, layout_dpi(hwnd)).max(2);
    let area = draw.rcItem;
    let top = (area.top + area.bottom - height) / 2;
    let track = RECT {
        top,
        bottom: top + height,
        ..area
    };
    fill(draw.hDC, &area, p.card);
    rounded(draw.hDC, track, height, p.line, p.line);
    let progress = unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) } as i32;
    let fill_width = (track.right - track.left) * progress / 1000;
    if fill_width > 0 {
        rounded(
            draw.hDC,
            RECT {
                right: track.left + fill_width,
                ..track
            },
            height,
            p.accent,
            p.accent,
        );
    }
}

pub(super) unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(message, WM_GETOBJECT | WM_NCDESTROY) && GetDlgCtrlID(hwnd) == ACTION_QUERY {
        if let Some(result) =
            super::search_accessibility::window_message(hwnd, message, wparam, lparam)
        {
            return result;
        }
    }
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if matches!(message, WM_PAINT | WM_PRINTCLIENT | WM_PRINT) && GetWindowTextLengthW(hwnd) == 0 {
        let hint = match GetDlgCtrlID(hwnd) {
            ACTION_FOOT_X | ACTION_FOOT_Y => "默认",
            _ => return result,
        };
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds);
        let margins = SendMessageW(hwnd, EM_GETMARGINS, 0, 0) as i32;
        bounds.left += margins & 0xffff;
        bounds.right -= margins >> 16;
        let dc = if wparam == 0 {
            GetDC(hwnd)
        } else {
            wparam as HDC
        };
        let hint = window::wide(hint);
        draw_label(
            dc,
            hwnd,
            &hint[..hint.len() - 1],
            bounds,
            palette(GetParent(hwnd)).muted,
            DT_LEFT,
        );
        if wparam == 0 {
            ReleaseDC(hwnd, dc);
        }
    }
    if matches!(message, WM_SETFOCUS | WM_KILLFOCUS) {
        let parent = GetParent(hwnd);
        let mut area = RECT::default();
        GetWindowRect(hwnd, &mut area);
        MapWindowPoints(
            ptr::null_mut(),
            parent,
            (&mut area as *mut RECT).cast::<POINT>(),
            2,
        );
        let dpi = layout_dpi(parent);
        let horizontal = physical(EDIT_INSET_X, dpi) + 1;
        let vertical = physical(EDIT_INSET_Y, dpi) + 1;
        area.left -= horizontal;
        area.right += horizontal;
        area.top -= vertical;
        area.bottom += vertical;
        InvalidateRect(parent, &area, 1);
    }
    result
}

// Keep the list box as the only source of scroll position, including keyboard
// navigation, selection changes and wheel scrolling.
pub(super) unsafe extern "system" fn list_proc(
    list: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    scroll: usize,
) -> LRESULT {
    if msg == WM_MOUSEWHEEL {
        return SendMessageW(scroll as HWND, msg, w, l);
    }
    let result = DefSubclassProc(list, msg, w, l);
    if matches!(
        msg,
        WM_VSCROLL
            | WM_KEYDOWN
            | WM_CHAR
            | WM_LBUTTONDOWN
            | WM_TIMER
            | LB_SETTOPINDEX
            | LB_SETCURSEL
            | LB_SETITEMHEIGHT
            | LB_RESETCONTENT
            | WM_SIZE
    ) || msg == WM_MOUSEMOVE && GetCapture() == list
    {
        let thumbs = GetWindowLongPtrW(list, GWLP_USERDATA) as *const thumbnails::Thumbnails;
        if let Some(thumbs) = thumbs.as_ref() {
            thumbs.viewport_changed.set(true);
        }
        InvalidateRect(scroll as HWND, ptr::null(), 0);
    }
    result
}

struct ListThumb {
    top: i32,
    height: i32,
    travel: i32,
    last: i32,
    page: i32,
}
impl ListThumb {
    unsafe fn read(list: HWND, height: i32, dpi: u32) -> Option<Self> {
        let count = SendMessageW(list, LB_GETCOUNT, 0, 0) as i32;
        let row = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
        let page = (height / row).max(1);
        let last = count - page;
        if last <= 0 || height <= physical(24, dpi) {
            return None;
        }
        let size = ((height as i64 * height as i64) / (count as i64 * row as i64)) as i32;
        let size = size.max(physical(24, dpi));
        let travel = height - size;
        let index = SendMessageW(list, LB_GETTOPINDEX, 0, 0) as i32;
        let top = ((index as i64 * travel as i64 + last as i64 / 2) / last as i64) as i32;
        Some(Self {
            top,
            height: size,
            travel,
            last,
            page,
        })
    }
}

pub(super) unsafe extern "system" fn scroll_proc(
    bar: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    list: usize,
) -> LRESULT {
    let list = list as HWND;
    let panel = GetParent(bar);
    let thumb = |r: &mut RECT| {
        GetClientRect(bar, r);
        ListThumb::read(list, r.bottom, layout_dpi(panel))
    };
    let paint = |dc| {
        let mut r = RECT::default();
        let t = thumb(&mut r);
        let p = palette(panel);
        fill(dc, &r, p.card);
        if let Some(t) = t {
            let hot = GetCapture() == bar || hovering(bar);
            let width = physical(if hot { 6 } else { 4 }, layout_dpi(panel));
            let left = (r.right - width) / 2;
            let color = if hot {
                p.accent
            } else {
                mix(p.card, p.accent, 3)
            };
            rounded(
                dc,
                RECT {
                    left,
                    right: left + width,
                    top: t.top,
                    bottom: t.top + t.height,
                },
                width,
                color,
                color,
            );
        }
    };
    let y = (l >> 16) as i16 as i32;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT if w == 0 => {
            let mut ps = PAINTSTRUCT::default();
            paint(BeginPaint(bar, &mut ps));
            EndPaint(bar, &ps);
            0
        }
        WM_PRINTCLIENT | WM_PRINT | WM_PAINT => {
            paint(w as HDC);
            0
        }
        WM_MOUSEWHEEL => {
            // While captured the bar stores the drag offset instead of fractional wheel motion.
            if GetCapture() == bar || IsWindowEnabled(list) == 0 {
                return 0;
            }
            let Some(t) = thumb(&mut RECT::default()) else {
                return 0;
            };
            let mut lines = 0u32;
            if SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                ptr::addr_of_mut!(lines).cast(),
                0,
            ) == 0
            {
                eprintln!("读取鼠标滚轮设置失败：{}", io::Error::last_os_error());
                return 0;
            }
            let delta = (w >> 16) as i16 as i32;
            let motion = GetWindowLongPtrW(bar, GWLP_USERDATA) as i32
                + delta * lines.min(t.page as u32) as i32;
            SetWindowLongPtrW(bar, GWLP_USERDATA, (motion % 120) as isize);
            let index = SendMessageW(list, LB_GETTOPINDEX, 0, 0) as i32;
            let next = (index - motion / 120).clamp(0, t.last);
            if next != index {
                SendMessageW(list, LB_SETTOPINDEX, next as usize, 0);
            }
            0
        }
        WM_CAPTURECHANGED => {
            SetWindowLongPtrW(bar, GWLP_USERDATA, 0);
            InvalidateRect(bar, ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if let Some(t) = thumb(&mut RECT::default()) {
                if (t.top..t.top + t.height).contains(&y) {
                    SetWindowLongPtrW(bar, GWLP_USERDATA, (y - t.top) as isize);
                    SetCapture(bar);
                } else {
                    let index = SendMessageW(list, LB_GETTOPINDEX, 0, 0) as i32;
                    let next = if y < t.top {
                        index - t.page
                    } else {
                        index + t.page
                    };
                    SendMessageW(list, LB_SETTOPINDEX, next.clamp(0, t.last) as usize, 0);
                }
            }
            0
        }
        WM_MOUSEMOVE if GetCapture() == bar => {
            if let Some(t) = thumb(&mut RECT::default()) {
                let pos = (y - GetWindowLongPtrW(bar, GWLP_USERDATA) as i32).clamp(0, t.travel);
                let index = (pos as i64 * t.last as i64 + t.travel as i64 / 2) / t.travel as i64;
                if index as isize != SendMessageW(list, LB_GETTOPINDEX, 0, 0) {
                    SendMessageW(list, LB_SETTOPINDEX, index as usize, 0);
                }
            }
            0
        }
        WM_LBUTTONUP | WM_CANCELMODE if GetCapture() == bar => {
            ReleaseCapture();
            0
        }
        _ => control_proc(bar, msg, w, l, 0, 2),
    }
}
pub(super) unsafe extern "system" fn control_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    kind: usize,
) -> LRESULT {
    match message {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_QUERY,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            if track.dwFlags & TME_LEAVE == 0 || track.hwndTrack != hwnd {
                track.dwFlags = TME_LEAVE;
                track.hwndTrack = hwnd;
                TrackMouseEvent(&mut track);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            let result = DefSubclassProc(hwnd, message, wparam, lparam);
            result
        }
        WM_PAINT if kind < 2 && wparam != 0 => {
            paint_control(hwnd, wparam as HDC, kind == 1);
            0
        }
        WM_PAINT if kind < 2 => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            paint_control(hwnd, dc, kind == 1);
            EndPaint(hwnd, &paint);
            0
        }
        WM_PRINTCLIENT | WM_PRINT if kind < 2 => {
            paint_control(hwnd, wparam as HDC, kind == 1);
            0
        }
        WM_ERASEBKGND if kind < 2 => 1,
        WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | BM_SETCHECK | CB_SETCURSEL | CB_SHOWDROPDOWN
        | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_MOUSELEAVE | WM_KEYUP => {
            let result = DefSubclassProc(hwnd, message, wparam, lparam);
            InvalidateRect(hwnd, ptr::null(), 0);
            result
        }
        _ => DefSubclassProc(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_values_use_the_accent_in_both_palettes() {
        for p in [&LIGHT, &DARK] {
            for id in [299, 300, 319] {
                assert_eq!(static_colors(p, id, false), (p.accent, p.card));
            }
            for id in [200, 214] {
                assert_eq!(static_colors(p, id, false), (p.ink, p.card));
            }
        }
    }
}
