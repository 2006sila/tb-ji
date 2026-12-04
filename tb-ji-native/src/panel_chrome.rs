use windows_sys::Win32::Graphics::{
    Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    },
    Gdi::{
        BeginPaint, DrawFocusRect, DrawTextW, EndPaint, FillRect, GetDC, GetStockObject,
        MapWindowPoints, ReleaseDC, RoundRect, SelectObject, SetBkColor, SetBkMode,
        SetDCBrushColor, SetDCPenColor, SetTextColor, DC_BRUSH, DC_PEN, DT_CENTER, DT_END_ELLIPSIS,
        DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, PAINTSTRUCT, TRANSPARENT,
    },
    GdiPlus::{
        self as gdip, FillModeAlternate, GdiplusStartupInput, GpPath, PixelOffsetModeHalf,
        SmoothingModeAntiAlias8x8,
    },
};
use windows_sys::Win32::UI::{
    Controls::{
        EM_GETMARGINS, ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED,
        TBM_GETCHANNELRECT, TBM_GETTHUMBRECT,
    },
    Input::KeyboardAndMouse::IsWindowEnabled,
    Shell::DefSubclassProc,
};

use super::*;

const THEME_OFFSET: i32 = mem::size_of::<isize>() as i32;
pub(super) const EXTRA: i32 = THEME_OFFSET * 2;

const fn rgb(hex: u32) -> u32 {
    ((hex & 0xff) << 16) | (hex & 0xff00) | (hex >> 16)
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub surface: u32,
    sidebar: u32,
    pub(super) card: u32,
    input: u32,
    line: u32,
    ink: u32,
    muted: u32,
    disabled: u32,
    accent: u32,
    tint: u32,
    on_accent: u32,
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
    checker: [rgb(0x342d46), rgb(0x2c263b)],
};

pub(super) const PREVIEW_BG: u32 = LIGHT.checker[0];

pub(super) fn studio(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, THEME_OFFSET) != 0 }
}

pub(super) fn palette(hwnd: HWND) -> &'static Palette {
    if studio(hwnd) {
        &DARK
    } else {
        &LIGHT
    }
}

pub(super) fn set_theme(hwnd: HWND, dark: bool) {
    unsafe { SetWindowLongPtrW(hwnd, THEME_OFFSET, isize::from(dark)) };
    let p = palette(hwnd);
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

pub(super) fn round_window(hwnd: HWND) {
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

pub(super) struct RoundedPaint(usize);

impl RoundedPaint {
    pub(super) fn start() -> io::Result<Self> {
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

pub(super) fn fill(dc: HDC, rect: &RECT, color: u32) {
    unsafe { FillRect(dc, rect, brush(dc, color)) };
}

fn argb(color: u32) -> u32 {
    0xff00_0000 | color.swap_bytes() >> 8
}

unsafe fn rounded_path(path: *mut GpPath, rect: RECT, diameter: i32) {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let d = diameter.min(width).min(height);
    gdip::GdipResetPath(path);
    if d > 0 {
        gdip::GdipAddPathArcI(path, rect.left, rect.top, d, d, 180., 90.);
        gdip::GdipAddPathArcI(path, rect.right - d, rect.top, d, d, 270., 90.);
        gdip::GdipAddPathArcI(path, rect.right - d, rect.bottom - d, d, d, 0., 90.);
        gdip::GdipAddPathArcI(path, rect.left, rect.bottom - d, d, d, 90., 90.);
        gdip::GdipClosePathFigure(path);
    } else {
        gdip::GdipAddPathRectangleI(path, rect.left, rect.top, width, height);
    }
}

fn rounded(dc: HDC, rect: RECT, diameter: i32, color: u32, border: u32) {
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
        [
            RECT {
                left: 166,
                top: 91,
                right: 490,
                bottom: 468,
            },
            RECT {
                left: 500,
                top: 91,
                right: 735,
                bottom: 447,
            },
            RECT::default(),
        ]
    };
    for card in cards.into_iter().filter(|rect| rect.right > rect.left) {
        rounded(dc, scale(card), px(28), p.card, p.line);
    }
    if actions {
        action_rules(hwnd, dc, dpi, p);
    }
    paint_edit_frames(hwnd, dc, dpi, p, actions);
}

pub(super) fn is_editor(id: i32) -> bool {
    ACTION_EDITS.contains(&id) || matches!(id, CUSTOM_LINES | CLICK_LINES)
}

fn paint_edit_frames(hwnd: HWND, dc: HDC, dpi: u32, p: &Palette, actions: bool) {
    let (width, height) = client_dips(hwnd, dpi);
    let px = |value| physical(value, dpi);
    let focused = unsafe { GetFocus() };
    pages::layout(width, height, actions, |id, x, y, w, h| {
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
    });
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
    pages::layout(width, height, true, |id, x, y, w, h| match id {
        ACTION_PACK_IN => line(cards.library.left + 1, y - 5, cards.library.right - 1),
        ACTION_APPLY => line(cards.editor.left + 10, y - 5, cards.editor.right - 10),
        pages::ACTION_EDITOR_TITLE => {
            line(cards.editor.left + 1, y + h + 3, cards.editor.right - 1)
        }
        pages::ACTION_CALIBRATION_TITLE => line(x + w + 5, y + h / 2, cards.editor.right - 12),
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
    let knob = px(14);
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
    if focused {
        let halo = px(22);
        rounded(dc, circle(halo), halo, p.tint, color);
    }
    rounded(dc, circle(knob), knob, p.card, color);
    let center = px(6);
    rounded(dc, circle(center), center, color, color);
}

fn static_colors(p: &Palette, id: i32, actions: bool) -> (u32, u32) {
    match id {
        pages::BRAND => (p.ink, p.sidebar),
        pages::CAPTION => (p.muted, p.sidebar),
        pages::HEADING => (p.ink, p.surface),
        MEDIA_STATUS if actions => (p.muted, p.surface),
        pages::ACTION_NOTE | pages::ACTION_FOOTER => (p.muted, p.surface),
        pages::ACTION_PREVIEW_NAME | pages::ACTION_TIME => (p.muted, p.card),
        MEDIA_STATUS | pages::MATERIALS | pages::WELCOME_OVERVIEW | pages::WELCOME_HINT => {
            (p.muted, p.card)
        }
        _ if pages::NAV_GROUPS.iter().any(|(group, _)| *group == id) => (p.muted, p.sidebar),
        _ if ACTION_EDITS.contains(&id) => (p.disabled, p.input),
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

fn draw_label(dc: HDC, control: HWND, text: &[u16], bounds: RECT, color: u32, align: u32) {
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
    let primary = matches!(id, ACTION_APPLY | ACTION_PREVIEW) || id == CLOSE && !actions;
    let flat = actions && matches!(id, ACTION_PACK_IN | ACTION_PACK_OUT | ACTION_REMOVE);
    let backdrop = ACTION_BACKGROUNDS
        .iter()
        .position(|(button, _)| *button == id);
    let selected = (nav.is_some() && unsafe { GetWindowLongPtrW(hwnd, 0) } == id as isize)
        || (backdrop.is_some() && unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) != 0 });
    let pressed = draw.itemState & ODS_SELECTED != 0;
    let disabled = draw.itemState & ODS_DISABLED != 0;
    let focused = draw.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let outside = if nav.is_some() {
        p.sidebar
    } else if matches!(id, CLOSE | THEME) {
        p.surface
    } else {
        p.card
    };
    let (background, edge, text) = if disabled {
        (
            outside,
            if nav.is_some() || flat || backdrop.is_some() {
                outside
            } else {
                p.line
            },
            p.disabled,
        )
    } else if primary && !pressed {
        (p.accent, p.accent, p.on_accent)
    } else if selected || pressed {
        (p.tint, p.tint, p.accent)
    } else if nav.is_some() || flat || backdrop.is_some() {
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
    let left_aligned = nav.is_some() || flat && id != ACTION_REMOVE;
    if left_aligned {
        bounds.left += px(9);
    }
    let icon = if let Some(nav) = nav {
        Some(
            [
                0xe80f, 0xe790, 0xe815, 0xe714, 0xe7f4, 0xe708, 0xe7c1, 0xe74d, 0xe823, 0xe8f2,
                0xe8d2, 0xe713,
            ][nav],
        )
    } else if actions {
        match id {
            ACTION_PREVIEW => Some(if label.first() == Some(&('停' as u16)) {
                0xe71a
            } else {
                0xe768
            }),
            ACTION_PAGE_IMPORT => Some(0xe710),
            ACTION_PACK_IN | ACTION_PACK_OUT if bounds.right - bounds.left >= px(89) => {
                Some(0xe8a5)
            }
            CLOSE => Some(0xe74e),
            _ => None,
        }
    } else {
        None
    };
    if let Some(icon) = icon {
        let font = unsafe { GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) } as HFONT;
        if !font.is_null() {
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
            draw_text(dc, font, &[icon], icon_area, text, DT_CENTER);
            bounds.left = icon_area.right + px(if id == ACTION_PAGE_IMPORT { 1 } else { 4 });
            if !left_aligned {
                bounds.right -= px(2);
            }
        }
    } else if let Some(style) = backdrop.filter(|_| bounds.right - bounds.left >= px(42)) {
        let middle = (bounds.top + bounds.bottom) / 2;
        let swatch = RECT {
            left: bounds.left + px(4),
            right: bounds.left + px(11),
            top: middle - px(3),
            bottom: middle + px(4),
        };
        let color = [p.checker[1], rgb(0xffffff), rgb(0x17141e)][style];
        rounded(dc, swatch, px(3), color, p.line);
        if style == 0 {
            let half = px(3);
            fill(
                dc,
                &RECT {
                    right: swatch.left + half,
                    bottom: swatch.top + half,
                    ..swatch
                },
                p.checker[0],
            );
            fill(
                dc,
                &RECT {
                    left: swatch.right - half,
                    top: swatch.bottom - half,
                    ..swatch
                },
                p.checker[0],
            );
        }
        bounds.left += px(12);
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

pub(super) fn combo(hwnd: HWND, draw: &DRAWITEMSTRUCT) {
    let p = palette(hwnd);
    let control = draw.hwndItem;
    let mut label = [0u16; 64];
    let count = if draw.itemID == u32::MAX {
        0
    } else {
        unsafe {
            SendMessageW(
                control,
                CB_GETLBTEXT,
                draw.itemID as usize,
                label.as_mut_ptr() as isize,
            )
            .max(0) as usize
        }
    };
    let highlighted = draw.itemState & (ODS_SELECTED | ODS_COMBOBOXEDIT) == ODS_SELECTED;
    let background = if highlighted { p.tint } else { p.input };
    let foreground = if draw.itemState & ODS_DISABLED != 0 {
        p.disabled
    } else if highlighted {
        p.accent
    } else {
        p.ink
    };
    fill(draw.hDC, &draw.rcItem, background);
    let bounds = RECT {
        left: draw.rcItem.left + physical(6, layout_dpi(hwnd)),
        ..draw.rcItem
    };
    draw_label(
        draw.hDC,
        control,
        &label[..count],
        bounds,
        foreground,
        DT_LEFT,
    );
}

fn combo_face(control: HWND, dc: HDC) {
    let hwnd = unsafe { GetParent(control) };
    let p = palette(hwnd);
    let px = |value| physical(value, layout_dpi(hwnd));
    let mut rect = RECT::default();
    unsafe { GetClientRect(control, &mut rect) };
    fill(dc, &rect, p.card);
    if unsafe { GetDlgCtrlID(control) } == ACTION_TRIGGER {
        rect.bottom = rect.bottom.min(px(FIELD_HEIGHT));
    }
    let disabled = unsafe { IsWindowEnabled(control) } == 0;
    let focused = unsafe { GetFocus() } == control;
    rounded(
        dc,
        rect,
        px(16),
        p.input,
        if focused { p.accent } else { p.line },
    );
    let color = if disabled { p.disabled } else { p.ink };
    let selected = unsafe { SendMessageW(control, CB_GETCURSEL, 0, 0) };
    if selected >= 0 {
        let mut label = [0u16; 64];
        let count = unsafe {
            SendMessageW(
                control,
                CB_GETLBTEXT,
                selected as usize,
                label.as_mut_ptr() as isize,
            )
            .max(0) as usize
        };
        let bounds = RECT {
            left: px(7),
            right: rect.right - px(20),
            ..rect
        };
        draw_label(dc, control, &label[..count], bounds, color, DT_LEFT);
    }
    let arrow = RECT {
        left: rect.right - px(22),
        right: rect.right - px(3),
        ..rect
    };
    draw_label(dc, control, &[0x2304], arrow, color, DT_CENTER);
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
        top: r.top + px(2),
        right: r.right - px(3),
        bottom: r.bottom - px(2),
    };
    let selected = draw.itemState & ODS_SELECTED != 0;
    let (background, edge) = if selected {
        (p.tint, p.accent)
    } else {
        (p.card, p.card)
    };
    if selected {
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
    let size = (card.bottom - card.top - px(8)).clamp(px(16), px(27));
    let top = (card.top + card.bottom - size) / 2;
    let tile = RECT {
        left: card.left + px(5),
        top,
        right: card.left + px(5) + size,
        bottom: top + size,
    };
    rounded(dc, tile, px(10), p.checker[1], p.line);
    let kind = match draw.itemData {
        0 => thumbnails::Thumbnail::Wave,
        1 => thumbnails::Thumbnail::Meal,
        _ => thumbnails::Thumbnail::Imported,
    };
    if let Some(thumbnails) = thumbnails {
        thumbnails.paint(dc, tile, kind);
    }
    let label_rect = RECT {
        left: tile.right + px(5),
        right: card.right - px(if selected { 15 } else { 5 }),
        ..card
    };
    let split = label[..count as usize]
        .iter()
        .position(|code| *code == b'\n' as u16)
        .unwrap_or(count as usize);
    let center = (label_rect.top + label_rect.bottom) / 2;
    draw_label(
        dc,
        unsafe { GetDlgItem(hwnd, pages::ACTION_EDITOR_TITLE) },
        &label[..split],
        RECT {
            top: center - px(18),
            bottom: center + px(2),
            ..label_rect
        },
        p.ink,
        DT_LEFT,
    );
    if split < count as usize {
        draw_label(
            dc,
            unsafe { GetDlgItem(hwnd, pages::ACTION_TIME) },
            &label[split + 1..count as usize],
            RECT {
                top: center + px(1),
                bottom: center + px(17),
                right: card.right - px(4),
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
    if draw.itemState & ODS_FOCUS != 0 {
        let focus = RECT {
            left: card.left + px(3),
            top: card.top + px(3),
            right: card.right - px(3),
            bottom: card.bottom - px(3),
        };
        unsafe { DrawFocusRect(dc, &focus) };
    }
}

fn checkbox(control: HWND, dc: HDC) {
    let mut rect = RECT::default();
    unsafe { GetClientRect(control, &mut rect) };
    let hwnd = unsafe { GetParent(control) };
    let p = palette(hwnd);
    let px = |value| physical(value, layout_dpi(hwnd));
    let checked = unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) } != 0;
    let enabled = unsafe { IsWindowEnabled(control) } != 0;
    let switch = unsafe { GetDlgCtrlID(control) } == ACTION_NO_MIRROR;
    fill(dc, &rect, p.card);
    let width = px(if switch { 28 } else { 14 });
    let y = (rect.bottom - px(14)) / 2;
    let icon = RECT {
        left: if switch { rect.right - width } else { 0 },
        top: y,
        right: if switch { rect.right } else { width },
        bottom: y + px(14),
    };
    rounded(
        dc,
        icon,
        px(if switch { 14 } else { 4 }),
        if checked { p.accent } else { p.input },
        if checked { p.accent } else { p.muted },
    );
    if switch {
        let left = icon.left + if checked { width - px(12) } else { px(2) };
        let color = if checked { p.on_accent } else { p.muted };
        rounded(
            dc,
            RECT {
                left,
                top: y + px(2),
                right: left + px(10),
                bottom: y + px(12),
            },
            px(10),
            color,
            color,
        );
    } else if checked {
        let mark = [b'v' as u16];
        draw_label(dc, control, &mark, icon, p.on_accent, DT_CENTER);
    }
    let mut label = [0u16; 128];
    let count = unsafe { GetWindowTextW(control, label.as_mut_ptr(), label.len() as i32) };
    let text = RECT {
        left: if switch {
            rect.left
        } else {
            icon.right + px(6)
        },
        right: if switch {
            icon.left - px(6)
        } else {
            rect.right
        },
        ..rect
    };
    draw_label(
        dc,
        control,
        &label[..count as usize],
        text,
        if enabled { p.ink } else { p.disabled },
        DT_LEFT,
    );
    if unsafe { GetFocus() } == control {
        unsafe {
            DrawFocusRect(
                dc,
                &RECT {
                    left: px(1),
                    top: px(2),
                    bottom: rect.bottom - px(2),
                    ..rect
                },
            )
        };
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
        draw_label(
            draw.hDC,
            draw.hwndItem,
            &label[..count as usize],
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
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if matches!(message, WM_PAINT | WM_PRINTCLIENT | WM_PRINT) && GetWindowTextLengthW(hwnd) == 0 {
        let hint = match GetDlgCtrlID(hwnd) {
            ACTION_FOOT_X | ACTION_FOOT_Y => "默认",
            ACTION_NEXT => "播完回待机",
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

pub(super) unsafe extern "system" fn control_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    combo: usize,
) -> LRESULT {
    match message {
        WM_PAINT if wparam != 0 => {
            paint_control(hwnd, wparam as HDC, combo != 0);
            0
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            paint_control(hwnd, dc, combo != 0);
            EndPaint(hwnd, &paint);
            0
        }
        WM_PRINTCLIENT | WM_PRINT => {
            paint_control(hwnd, wparam as HDC, combo != 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | BM_SETCHECK | CB_SETCURSEL | WM_LBUTTONUP
        | WM_KEYUP => {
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
