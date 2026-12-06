//! Styling for the pop-up list window of the settings combo boxes.
//!
//! The native list owns the rows, scrolling and hit testing. A transparent
//! layered window supplies the border and covers the native scroll bar.

use std::{
    cell::{Cell, RefCell},
    io, mem, ptr,
    rc::Rc,
};

use crate::window::Bitmap;

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, GdiFlush, SetWindowRgn, HRGN},
    UI::{
        Controls::{GetComboBoxInfo, COMBOBOXINFO, STATE_SYSTEM_INVISIBLE},
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetParent, GetPropW, GetScrollBarInfo, GetWindow,
            GetWindowRect, IsWindowVisible, RemovePropW, SetPropW, SetWindowPos, ShowWindow,
            GW_HWNDPREV, HWND_TOPMOST, LB_SETTOPINDEX, OBJID_VSCROLL, SCROLLBARINFO, SM_CXVSCROLL,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
            WM_KEYDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SIZE, WM_VSCROLL,
            WM_WINDOWPOSCHANGED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

/// Subclass identity, reused every time the list is dropped again.
const SUBCLASS_ID: usize = 0x434f_4d42;
const STYLED: *const u16 = windows_sys::w!("TBJiComboPopupStyled");
/// Corner diameter in DIPs for all four popup corners.
const CORNER: i32 = 16;

/// Called from CBN_DROPDOWN, before the list is displayed.
pub(super) unsafe fn style(combo: HWND) {
    let mut info = COMBOBOXINFO {
        cbSize: mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    if GetComboBoxInfo(combo, &mut info) == 0 || info.hwndList.is_null() {
        return;
    }
    let list = info.hwndList;
    if GetPropW(list, STYLED).is_null() {
        let state = Rc::new(Popup::new(GetParent(combo)));
        let data = Rc::as_ptr(&state);
        if SetPropW(list, STYLED, data.cast_mut().cast()) == 0 {
            eprintln!("记录下拉列表样式失败：{}", io::Error::last_os_error());
            return;
        }
        if SetWindowSubclass(list, Some(list_proc), SUBCLASS_ID, data as usize) == 0 {
            let error = io::Error::last_os_error();
            RemovePropW(list, STYLED);
            eprintln!("设置下拉列表样式失败：{error}");
            return;
        }
        let _ = Rc::into_raw(state);
    }
    shape(list, GetParent(combo));
}

unsafe extern "system" fn list_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let data = data as *const Popup;
    // The native call can dispatch nested messages, including list destruction.
    Rc::increment_strong_count(data);
    let state = Rc::from_raw(data);

    if message == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(list_proc), SUBCLASS_ID);
        RemovePropW(hwnd, STYLED);
        drop(Rc::from_raw(data));
        return DefSubclassProc(hwnd, message, wparam, lparam);
    }

    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if message == WM_SIZE {
        shape(hwnd, state.panel);
    }
    // The list can scroll in USER32's modal loop without invalidating a frame.
    if matches!(
        message,
        WM_WINDOWPOSCHANGED
            | WM_PAINT
            | WM_VSCROLL
            | WM_MOUSEWHEEL
            | WM_MOUSEMOVE
            | WM_KEYDOWN
            | LB_SETTOPINDEX
    ) {
        if let Err(error) = state.sync_layer(hwnd, message == WM_WINDOWPOSCHANGED) {
            eprintln!("绘制下拉列表外框失败：{error}");
        }
    }
    result
}

/// Clips native painting to the same contour used by the themed border.
unsafe fn shape(list: HWND, panel: HWND) {
    let mut window = RECT::default();
    if GetWindowRect(list, &mut window) == 0 {
        return;
    }
    if let Err(error) = set_shape(list, local_bounds(window), corner(panel), 1) {
        eprintln!("设置下拉列表圆角失败：{error}");
    }
}

unsafe fn set_shape(hwnd: HWND, bounds: RECT, corner: i32, redraw: i32) -> io::Result<()> {
    let region = frame_region(bounds, corner);
    if region.is_null() {
        return Err(io::Error::last_os_error());
    }
    // On success USER32 owns the region.
    if SetWindowRgn(hwnd, region, redraw) == 0 {
        let error = io::Error::last_os_error();
        DeleteObject(region);
        return Err(error);
    }
    Ok(())
}

fn local_bounds(window: RECT) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: window.right - window.left,
        bottom: window.bottom - window.top,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PopupFrame {
    position: [i32; 2],
    size: [i32; 2],
    scrollbar: Option<[i32; 3]>,
}

struct Popup {
    panel: HWND,
    layer: Cell<HWND>,
    frame: Cell<Option<PopupFrame>>,
    bitmap: RefCell<Option<Bitmap>>,
}

impl Popup {
    fn new(panel: HWND) -> Self {
        Self {
            panel,
            layer: Cell::new(ptr::null_mut()),
            frame: Cell::new(None),
            bitmap: RefCell::new(None),
        }
    }

    unsafe fn sync_layer(&self, list: HWND, z_order_changed: bool) -> io::Result<()> {
        if IsWindowVisible(list) == 0 {
            if self.frame.take().is_some() {
                ShowWindow(self.layer.get(), SW_HIDE);
            }
            return Ok(());
        }
        let mut window = RECT::default();
        if GetWindowRect(list, &mut window) == 0 {
            return Err(io::Error::last_os_error());
        }
        let bounds = local_bounds(window);
        let frame = PopupFrame {
            position: [window.left, window.top],
            size: [bounds.right, bounds.bottom],
            scrollbar: scrollbar_info(list).map(|info| {
                let y = info.rcScrollBar.top - window.top;
                [
                    info.rcScrollBar.left - window.left,
                    y + info.xyThumbTop,
                    y + info.xyThumbBottom,
                ]
            }),
        };
        if self.frame.get() == Some(frame) {
            if z_order_changed {
                self.raise_if_covered(list)?;
            }
            return Ok(());
        }
        let mut layer = self.layer.get();
        if layer.is_null() {
            layer = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                self.panel,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if layer.is_null() {
                return Err(io::Error::last_os_error());
            }
            self.layer.set(layer);
        }
        {
            let [width, height] = frame.size;
            let mut bitmap = self.bitmap.borrow_mut();
            if bitmap
                .as_ref()
                .is_none_or(|image| (image.width, image.height) != (width, height))
            {
                *bitmap = Some(Bitmap::new(width, height)?);
            }
            let bitmap = bitmap.as_mut().unwrap();
            let track_left = frame.scrollbar.map(|bar| bar[0]);
            if self.frame.get().is_none_or(|old| {
                old.size != frame.size || old.scrollbar.map(|bar| bar[0]) != track_left
            }) {
                bitmap.pixels_mut().fill([0; 4]);
            }
            if let Some([left, top, bottom]) = frame.scrollbar {
                let track = RECT { left, ..bounds };
                super::chrome::paint_popup_scrollbar(self.panel, bitmap.dc, track, top, bottom);
                GdiFlush();
                for row in bitmap.pixels_mut().chunks_exact_mut(width as usize) {
                    for pixel in &mut row[left as usize..] {
                        pixel[3] = 255;
                    }
                }
            }
            let [red, green, blue, _] = super::chrome::palette(self.panel).line.to_le_bytes();
            paint_frame(bitmap, corner(self.panel), track_left, [blue, green, red]);
            bitmap.present(layer, window, POINT::default())?;
        }
        let previous = self.frame.replace(Some(frame));
        if previous.is_none() || z_order_changed {
            if let Err(error) = self.raise_if_covered(list) {
                self.frame.set(previous);
                return Err(error);
            }
        }
        Ok(())
    }

    unsafe fn raise_if_covered(&self, list: HWND) -> io::Result<()> {
        let layer = self.layer.get();
        if IsWindowVisible(layer) != 0 {
            // Other topmost windows can sit between the overlay and the list.
            let mut above = GetWindow(list, GW_HWNDPREV);
            while !above.is_null() {
                if above == layer {
                    return Ok(());
                }
                above = GetWindow(above, GW_HWNDPREV);
            }
        }
        if SetWindowPos(
            layer,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        let layer = self.layer.get();
        if !layer.is_null() {
            unsafe { DestroyWindow(layer) };
        }
    }
}

fn paint_frame(bitmap: &mut Bitmap, corner: i32, track_left: Option<i32>, color: [u8; 3]) {
    let (width, height) = (bitmap.width, bitmap.height);
    let radius = (corner / 2).max(1).min(width.min(height) / 2);
    let border = [color[0], color[1], color[2], 255];
    let pixels = bitmap.pixels_mut();
    let stride = width as usize;
    for y in [0, height - 1] {
        let offset = y as usize * stride;
        pixels[offset + radius as usize..offset + (width - radius) as usize].fill(border);
    }
    for y in radius..height - radius {
        let offset = y as usize * stride;
        pixels[offset] = border;
        pixels[offset + stride - 1] = border;
    }

    // The outer disc clips the track; the inset disc leaves a one-pixel outline.
    // Supersample only the four corners. The long edges are pixel-aligned.
    let outer = (radius * 8).pow(2);
    let inner = ((radius - 1) * 8).pow(2);
    for y in 0..radius {
        for x in 0..radius {
            let mut edge = 0u16;
            let mut fill = 0u16;
            for sub_y in [1, 3, 5, 7] {
                for sub_x in [1, 3, 5, 7] {
                    let distance =
                        ((radius - x) * 8 - sub_x).pow(2) + ((radius - y) * 8 - sub_y).pow(2);
                    if distance <= inner {
                        fill += 1;
                    } else if distance <= outer {
                        edge += 1;
                    }
                }
            }
            for row in [y, height - 1 - y] {
                for column in [x, width - 1 - x] {
                    let pixel = &mut pixels[row as usize * stride + column as usize];
                    let track = if track_left.is_some_and(|left| column >= left) {
                        fill
                    } else {
                        0
                    };
                    for (channel, line) in pixel[..3].iter_mut().zip(color) {
                        *channel =
                            ((u16::from(*channel) * track + u16::from(line) * edge + 8) / 16) as u8;
                    }
                    pixel[3] = ((255 * (track + edge) + 8) / 16) as u8;
                }
            }
        }
    }
}

unsafe fn frame_region(bounds: RECT, corner: i32) -> HRGN {
    CreateRoundRectRgn(
        bounds.left,
        bounds.top,
        // GDI excludes one additional pixel on the far sides of a rounded region.
        bounds.right + 1,
        bounds.bottom + 1,
        corner,
        corner,
    )
}

/// Keep the same row width when the native list doesn't need its scroll bar.
pub(super) fn unused_scrollbar_width(combo: HWND) -> i32 {
    let mut info = COMBOBOXINFO {
        cbSize: mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetComboBoxInfo(combo, &mut info) != 0 && scrollbar_info(info.hwndList).is_none() {
            GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(combo))
        } else {
            0
        }
    }
}

/// Native scroll bar geometry is available only when the list overflows.
unsafe fn scrollbar_info(list: HWND) -> Option<SCROLLBARINFO> {
    let mut info = SCROLLBARINFO {
        cbSize: mem::size_of::<SCROLLBARINFO>() as u32,
        ..Default::default()
    };
    if GetScrollBarInfo(list, OBJID_VSCROLL, &mut info) == 0
        || info.rgstate[0] & STATE_SYSTEM_INVISIBLE != 0
    {
        return None;
    }
    Some(info)
}

fn corner(panel: HWND) -> i32 {
    super::physical(CORNER, super::layout_dpi(panel))
}
