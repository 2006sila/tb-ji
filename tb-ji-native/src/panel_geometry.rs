use std::{io, mem};

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::{
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
        WindowsAndMessaging::{
            GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, GWL_EXSTYLE,
            GWL_STYLE, MINMAXINFO, WINDOWPLACEMENT,
        },
    },
};

use crate::{config::Settings, scene::physical, window};

const MIN_WIDTH: i32 = 600;
const MIN_HEIGHT: i32 = 400;

pub fn initial(
    owner: HWND,
    settings: &Settings,
    style: u32,
    ex_style: u32,
    width_dip: i32,
    height_dip: i32,
) -> io::Result<RECT> {
    let dpi = unsafe { GetDpiForWindow(owner) };
    let mut owner_rect = RECT::default();
    if unsafe { GetWindowRect(owner, &mut owner_rect) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let saved = settings.settings_window_x.zip(settings.settings_window_y);
    let area = window::work_area(saved.map_or_else(
        || POINT {
            x: (owner_rect.left + owner_rect.right) / 2,
            y: (owner_rect.top + owner_rect.bottom) / 2,
        },
        |(x, y)| POINT { x, y },
    ))?;
    let (default_width, default_height) = frame(style, ex_style, dpi, width_dip, height_dip)?;
    let width = settings
        .settings_window_width
        .map_or(default_width, |value| value.round() as i32);
    let height = settings
        .settings_window_height
        .map_or(default_height, |value| value.round() as i32);
    let (width, height) = fitted(width, height, &area, style, ex_style, dpi)?;
    let (x, y) = match saved {
        Some((x, y)) => placed(x, y, width, height, &area),
        None => beside(&owner_rect, width, height, &area, dpi),
    };
    Ok(RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    })
}

pub fn record(hwnd: HWND, settings: &mut Settings) -> io::Result<bool> {
    let rect = unsafe {
        // An iconic window's GetWindowRect is its off-screen placeholder, and a
        // maximized window's rect is the work area, so save the restored rect.
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            let mut placement = WINDOWPLACEMENT {
                length: mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement) == 0 {
                return Err(io::Error::last_os_error());
            }
            // Placement rects use workspace coordinates; the saved values are
            // physical screen coordinates.
            let mut rect = placement.rcNormalPosition;
            // An iconic window still reports the monitor of its restored rect.
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if monitor.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info = MONITORINFO {
                cbSize: mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            let dx = info.rcWork.left - info.rcMonitor.left;
            let dy = info.rcWork.top - info.rcMonitor.top;
            rect.left += dx;
            rect.right += dx;
            rect.top += dy;
            rect.bottom += dy;
            rect
        } else {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return Err(io::Error::last_os_error());
            }
            rect
        }
    };
    let width = (rect.right - rect.left) as f64;
    let height = (rect.bottom - rect.top) as f64;
    let changed = settings.settings_window_x != Some(rect.left)
        || settings.settings_window_y != Some(rect.top)
        || settings.settings_window_width != Some(width)
        || settings.settings_window_height != Some(height);
    if changed {
        settings.settings_window_x = Some(rect.left);
        settings.settings_window_y = Some(rect.top);
        settings.settings_window_width = Some(width);
        settings.settings_window_height = Some(height);
    }
    Ok(changed)
}

pub fn track_limits(hwnd: HWND, info: &mut MINMAXINFO) -> io::Result<()> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut state = MONITORINFO {
        cbSize: mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut state) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let work = state.rcWork;
    let work_width = (work.right - work.left).max(1);
    let work_height = (work.bottom - work.top).max(1);
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let (min_width, min_height) = frame(style, ex_style, dpi, MIN_WIDTH, MIN_HEIGHT)?;
    info.ptMaxPosition = POINT {
        x: work.left - state.rcMonitor.left,
        y: work.top - state.rcMonitor.top,
    };
    info.ptMaxSize = POINT {
        x: work_width,
        y: work_height,
    };
    info.ptMinTrackSize = POINT {
        x: min_width.min(work_width),
        y: min_height.min(work_height),
    };
    info.ptMaxTrackSize = POINT {
        x: work_width,
        y: work_height,
    };
    Ok(())
}

fn frame(
    style: u32,
    ex_style: u32,
    dpi: u32,
    width_dip: i32,
    height_dip: i32,
) -> io::Result<(i32, i32)> {
    let mut rect = RECT {
        right: physical(width_dip, dpi),
        bottom: physical(height_dip, dpi),
        ..Default::default()
    };
    if unsafe { AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, dpi) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((rect.right - rect.left, rect.bottom - rect.top))
}

fn fitted(
    width: i32,
    height: i32,
    area: &RECT,
    style: u32,
    ex_style: u32,
    dpi: u32,
) -> io::Result<(i32, i32)> {
    let available_width = (area.right - area.left).max(1);
    let available_height = (area.bottom - area.top).max(1);
    let (min_width, min_height) = frame(style, ex_style, dpi, MIN_WIDTH, MIN_HEIGHT)?;
    Ok((
        width.clamp(min_width.min(available_width), available_width),
        height.clamp(min_height.min(available_height), available_height),
    ))
}

fn placed(x: i32, y: i32, width: i32, height: i32, area: &RECT) -> (i32, i32) {
    (
        x.clamp(area.left, (area.right - width).max(area.left)),
        y.clamp(area.top, (area.bottom - height).max(area.top)),
    )
}

fn beside(owner: &RECT, width: i32, height: i32, area: &RECT, dpi: u32) -> (i32, i32) {
    let gap = physical(10, dpi);
    let left = if owner.right + gap + width <= area.right {
        owner.right + gap
    } else {
        owner.left - gap - width
    };
    placed(left, owner.top, width, height, area)
}
