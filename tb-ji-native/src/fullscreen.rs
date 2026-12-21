use std::mem::size_of;

use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL},
    },
    UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_STYLE, WS_CAPTION, WS_MAXIMIZE,
        WS_THICKFRAME,
    },
};

pub(super) fn foreground_fullscreen() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
            return false;
        }

        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == std::process::id() {
            return false;
        }

        if is_framed_maximized(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32) {
            return false;
        }

        // Unlike GetWindowRect, these physical screen bounds omit invisible resize margins.
        let mut bounds = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        ) < 0
        {
            return false;
        }
        let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONULL);
        if monitor.is_null() {
            return false;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 || !covers_monitor(&bounds, &info.rcMonitor) {
            return false;
        }

        if hwnd == GetDesktopWindow() || hwnd == GetShellWindow() {
            return false;
        }
        let mut class = [0; 256];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        len > 0 && !is_shell_surface(&class[..len as usize])
    }
}

fn is_framed_maximized(style: u32) -> bool {
    // With an auto-hidden taskbar even a maximized window can fill the monitor.
    // F11 can retain WS_MAXIMIZE while removing both caption and sizing frame.
    style & WS_MAXIMIZE != 0 && (style & WS_CAPTION == WS_CAPTION || style & WS_THICKFRAME != 0)
}

fn covers_monitor(window: &RECT, monitor: &RECT) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

fn is_shell_surface(class: &[u16]) -> bool {
    [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ]
    .iter()
    .any(|name| class.iter().copied().eq(name.encode_utf16()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_BORDER;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn accepts_exact_coverage_and_overscan_on_a_monitor_left_of_primary() {
        let monitor = rect(-1920, -120, 0, 960);
        assert!(covers_monitor(&monitor, &monitor));
        assert!(covers_monitor(&rect(-1920, -121, 1920, 970), &monitor));
    }

    #[test]
    fn rejects_any_uncovered_edge_even_when_only_one_pixel_is_missing() {
        let monitor = rect(-1920, -120, 0, 960);
        for window in [
            rect(-1919, -120, 1, 960),
            rect(-1920, -119, 0, 961),
            rect(-1920, -120, -1, 960),
            rect(-1920, -120, 0, 959),
        ] {
            assert!(!covers_monitor(&window, &monitor));
        }
    }

    #[test]
    fn distinguishes_auto_hide_maximization_from_f11_and_borderless_styles() {
        assert!(is_framed_maximized(WS_MAXIMIZE | WS_CAPTION));
        assert!(is_framed_maximized(WS_MAXIMIZE | WS_THICKFRAME));
        assert!(!is_framed_maximized(WS_MAXIMIZE));
        assert!(!is_framed_maximized(WS_MAXIMIZE | WS_BORDER));
        assert!(!is_framed_maximized(WS_THICKFRAME));
    }

    #[test]
    fn excludes_shell_surfaces_by_complete_class_name() {
        for name in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ] {
            assert!(is_shell_surface(&name.encode_utf16().collect::<Vec<_>>()));
        }
        for name in ["WorkerWindow", "Shell_TrayWndApp", "Chrome_WidgetWin_1"] {
            assert!(!is_shell_surface(&name.encode_utf16().collect::<Vec<_>>()));
        }
    }
}
