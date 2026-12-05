//! Styling for the pop-up list window of the settings combo boxes.
//!
//! The list is a native pop-up with a non-client border and, when it does not
//! fit, a native scroll bar. A window region gives it the same rounded
//! silhouette as the combo face, keeping the native scroll bar column square
//! so the bar is never clipped; the frame is painted after the native
//! non-client and client passes so it follows the true outer boundary.
//! Rows, keyboard, mouse and scrolling stay native.

use std::{mem, ptr};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GetWindowDC, RedrawWindow,
        ReleaseDC, SelectClipRgn, SetWindowRgn, HRGN, RDW_FRAME, RDW_INVALIDATE, RGN_DIFF, RGN_OR,
    },
    UI::{
        Controls::{GetComboBoxInfo, COMBOBOXINFO, STATE_SYSTEM_INVISIBLE},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GetParent, GetScrollBarInfo, GetWindowRect, OBJID_VSCROLL, SCROLLBARINFO, WM_NCPAINT,
            WM_PAINT, WM_SIZE,
        },
    },
};

/// Subclass identity, reused every time the list is dropped again.
const SUBCLASS_ID: usize = 0x434f_4d42;
/// Corner diameter in DIPs for the rounded silhouette.
const CORNER: i32 = 12;

/// Called from CBN_DROPDOWN, before the list is displayed.
pub(super) unsafe fn style(combo: HWND) {
    let mut info = COMBOBOXINFO {
        cbSize: mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    if GetComboBoxInfo(combo, &mut info) == 0 || info.hwndList.is_null() {
        return;
    }
    let panel = GetParent(combo);
    // Using the same callback and ID updates the existing subclass in place.
    if SetWindowSubclass(info.hwndList, Some(list_proc), SUBCLASS_ID, panel as usize) == 0 {
        eprintln!("设置下拉列表样式失败：{}", std::io::Error::last_os_error());
        return;
    }
    shape(info.hwndList, panel);
}

unsafe extern "system" fn list_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    panel: usize,
) -> LRESULT {
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    match message {
        // The combo resizes the list after CBN_DROPDOWN on some paths, and a
        // resize also decides whether the native scroll bar is shown.
        WM_SIZE => shape(hwnd, panel as HWND),
        // WM_NCPAINT covers the scroll bar; WM_PAINT repaints the ring after
        // the owner-drawn rows, which would otherwise cover the rounded
        // corners where the frame crosses the client area.
        WM_NCPAINT | WM_PAINT => paint_frame(hwnd, panel as HWND),
        _ => {}
    }
    result
}

/// Rounds the whole list window, leaving the native scroll bar column square
/// so the bar keeps its full width and is never clipped at its outer edge.
unsafe fn shape(list: HWND, panel: HWND) {
    let Some((width, height)) = size(list) else {
        return;
    };
    let bar = scrollbar_left(list, width);
    let region = frame_region(
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
        corner(panel),
        bar,
    );
    if region.is_null() {
        return;
    }
    // On success the window owns the region and frees it on destruction.
    if SetWindowRgn(list, region, 1) == 0 {
        DeleteObject(region);
        return;
    }
    // The list is usually still hidden here; leave the frame invalid so the
    // themed border is painted when it is shown, even after a theme change.
    RedrawWindow(
        list,
        ptr::null(),
        ptr::null_mut(),
        RDW_FRAME | RDW_INVALIDATE,
    );
}

/// Paints only the frame ring; `paint_popup_frame` fills its bounds, so the
/// clip keeps the fill off the native rows and scroll bar while the ring still
/// lands on the window's true outer boundary.
unsafe fn paint_frame(list: HWND, panel: HWND) {
    let Some((width, height)) = size(list) else {
        return;
    };
    if width <= 2 || height <= 2 {
        return;
    }
    let dc = GetWindowDC(list);
    if dc.is_null() {
        return;
    }
    let corner = corner(panel);
    let bar = scrollbar_left(list, width);
    let bounds = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let outer = frame_region(bounds, corner, bar);
    // Same contour, one pixel inside: the difference is a uniform hairline
    // band that also stays square beside a native scroll bar.
    let inset = RECT {
        left: 1,
        top: 1,
        right: width - 1,
        bottom: height - 1,
    };
    let inner = frame_region(inset, (corner - 2).max(0), bar);
    if !outer.is_null()
        && !inner.is_null()
        && CombineRgn(outer, outer, inner, RGN_DIFF) != 0
        && SelectClipRgn(dc, outer) != 0
    {
        super::chrome::paint_popup_frame(panel, dc, bounds);
        SelectClipRgn(dc, ptr::null_mut());
    }
    if !inner.is_null() {
        DeleteObject(inner);
    }
    if !outer.is_null() {
        DeleteObject(outer);
    }
    ReleaseDC(list, dc);
}

/// Rounded window region; when a native vertical scroll bar is shown its whole
/// column is added back as a rectangle, so the region never cuts the bar.
unsafe fn frame_region(bounds: RECT, corner: i32, bar: Option<i32>) -> HRGN {
    let region = CreateRoundRectRgn(
        bounds.left,
        bounds.top,
        bounds.right,
        bounds.bottom,
        corner,
        corner,
    );
    if region.is_null() {
        return region;
    }
    if let Some(left) = bar {
        let left = left.max(bounds.left);
        if left < bounds.right {
            let column = CreateRectRgn(left, bounds.top, bounds.right, bounds.bottom);
            if !column.is_null() {
                CombineRgn(region, region, column, RGN_OR);
                DeleteObject(column);
            }
        }
    }
    region
}

unsafe fn size(list: HWND) -> Option<(i32, i32)> {
    let mut bounds = RECT::default();
    if GetWindowRect(list, &mut bounds) == 0 {
        return None;
    }
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    (width > 0 && height > 0).then_some((width, height))
}

/// Client-coordinate left edge of the list's visible native vertical scroll
/// bar, so that column can stay square. `None` when no bar is shown.
unsafe fn scrollbar_left(list: HWND, width: i32) -> Option<i32> {
    let mut info = SCROLLBARINFO {
        cbSize: mem::size_of::<SCROLLBARINFO>() as u32,
        ..Default::default()
    };
    if GetScrollBarInfo(list, OBJID_VSCROLL, &mut info) == 0
        || info.rgstate[0] & STATE_SYSTEM_INVISIBLE != 0
    {
        return None;
    }
    let bar = (info.rcScrollBar.right - info.rcScrollBar.left).max(info.dxyLineButton);
    (bar > 0).then(|| (width - bar).max(0))
}

fn corner(panel: HWND) -> i32 {
    super::physical(CORNER, super::layout_dpi(panel))
}
