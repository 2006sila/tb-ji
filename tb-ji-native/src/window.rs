use std::{
    cell::Cell,
    ffi::c_void,
    io, mem, ptr,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{Duration, Instant},
};

mod notifications;

pub(crate) use notifications::{remove_production_notification_shortcut, NotificationIcon};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
        MonitorFromPoint, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BI_RGB,
        BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
            NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
        },
        WindowsAndMessaging::*,
    },
};

pub const TITLE: &str = "TB 姬原生";
pub const SHOW_PET: u32 = WM_APP + 2;
pub const TRAY: u32 = WM_APP + 3;
pub const CAPTURE_LOST: u32 = WM_APP + 4;
pub const DISPLAY_CHANGED: u32 = WM_APP + 5;
// Normalized shell event in wParam and the packed screen anchor in lParam.
pub const TRAY_EVENT: u32 = WM_APP + 11;
pub const TRAY_RESTORE: u32 = WM_APP + 12;
pub const POWER_CHANGED: u32 = WM_APP + 14;
pub const TRAY_TITLE: &str = "TB 姬桌宠";

// TrackPopupMenu returns the full command ID, separate from fixed pet commands.
pub const ACTION_BASE: u32 = 0x1_0000;
pub const TOGGLE: u32 = 2;
pub const EXIT: u32 = 3;
pub const CLICK_THROUGH: u32 = 4;
pub const MIRROR: u32 = 5;
pub const SPEECH: u32 = 6;
pub const SNAP: u32 = 7;
pub const SETTINGS: u32 = 8;
pub const WANDER: u32 = 9;
pub const FOLLOW: u32 = 10;
pub const PEEK: u32 = 17;
pub const PROXIMITY: u32 = 18;
pub const PIN: u32 = 19;
pub const QUIET: u32 = 30;
pub const RECOVER: u32 = 32;
pub const SLEEP: u32 = 28;
pub const NOTIFICATION_TEST: u32 = 33;

const TRAY_ICON_ID: u32 = 1;
const APP_ICON_ID: u16 = 1;
const MENU_TIMER: usize = 1;
/// `NOTIFYICON_VERSION_4` reports a keyboard activation as `NIN_KEYSELECT`,
/// which `windows-sys` 0.61 does not bind.
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;

/// Explorer broadcasts this registered message after recreating the taskbar.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static DRAGGING: AtomicBool = AtomicBool::new(false);

thread_local! {
    // The earliest focus, reminder or recycle deadline while the popup menu is open.
    static MENU_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Windows timer intervals are whole milliseconds, so round the wait up: a
/// truncated millisecond would let the timer fire before the deadline and
/// close the popup while the deadline has not passed yet.
fn timer_interval(wait: Duration) -> u32 {
    wait.as_micros().div_ceil(1_000).clamp(
        u128::from(USER_TIMER_MINIMUM),
        u128::from(USER_TIMER_MAXIMUM),
    ) as u32
}

pub(super) fn tray_anchor(packed: LPARAM) -> POINT {
    POINT {
        x: packed as i16 as i32,
        y: (packed >> 16) as i16 as i32,
    }
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_SETCURSOR && ((lparam as u32) & 0xFFFF) == HTCLIENT {
        let cursor = if DRAGGING.load(Ordering::Relaxed) {
            IDC_SIZEALL
        } else {
            IDC_HAND
        };
        unsafe {
            SetCursor(LoadCursorW(ptr::null_mut(), cursor));
        }
        return 1;
    }
    if message == WM_CLOSE {
        unsafe {
            PostQuitMessage(0);
        }
        return 0;
    }
    if message == WM_HOTKEY && crate::recycle::is_cancel_shortcut(wparam) {
        // TrackPopupMenu dispatches messages itself while its nested loop is open.
        unsafe {
            EndMenu();
            PostMessageW(hwnd, crate::recycle::CANCEL_REQUESTED, 0, 0);
        }
        return 0;
    }
    if message == WM_TIMER && wparam == MENU_TIMER {
        if let Some(due) = MENU_DEADLINE.get() {
            let now = Instant::now();
            if now >= due {
                unsafe { EndMenu() };
            } else {
                // A timer can be dispatched before its interval elapses. Wait
                // out only the time actually left so the popup never closes
                // early and the rearm does not restart the full interval.
                let remaining = timer_interval(due.saturating_duration_since(now));
                unsafe { SetTimer(hwnd, MENU_TIMER, remaining, None) };
            }
        }
        return 0;
    }
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created != 0 && message == taskbar_created {
        // The icon is owned by the UI loop; rebuild it there and keep the message pump responsive.
        unsafe {
            PostMessageW(hwnd, TRAY_RESTORE, 0, 0);
        }
        return 0;
    }
    // NOTIFYICON_VERSION_4 packs the event in LOWORD(lParam) and the icon ID in
    // HIWORD. In particular a right click arrives as WM_CONTEXTMENU instead of
    // WM_RBUTTONUP, which the message loop does not consume.
    if message == TRAY {
        let forwarded = match (lparam as u32) & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT => WM_LBUTTONUP,
            WM_CONTEXTMENU => WM_CONTEXTMENU,
            _ => return 0,
        };
        if forwarded == WM_CONTEXTMENU {
            // TrackPopupMenu needs the owner to be foreground. The shell grants
            // that while it hands over the click, not when the posted message runs.
            unsafe {
                SetForegroundWindow(hwnd);
            }
        }
        unsafe {
            PostMessageW(hwnd, TRAY_EVENT, forwarded as usize, wparam as isize);
        }
        return 0;
    }
    // Capture loss is sent synchronously to the procedure by the OS.
    if message == WM_CAPTURECHANGED || message == WM_CANCELMODE {
        unsafe {
            PostMessageW(hwnd, CAPTURE_LOST, usize::from(message == WM_CANCELMODE), 0);
        }
        return 0;
    }
    if message == WM_DPICHANGED
        || message == WM_DISPLAYCHANGE
        || (message == WM_SETTINGCHANGE && wparam == SPI_SETWORKAREA as usize)
    {
        // The suggested RECT has callback lifetime. Recompute geometry about the feet in the UI loop.
        unsafe {
            PostMessageW(hwnd, DISPLAY_CHANGED, 0, 0);
        }
        return 0;
    }
    if message == WM_POWERBROADCAST
        && matches!(
            wparam as u32,
            PBT_APMPOWERSTATUSCHANGE | PBT_POWERSETTINGCHANGE
        )
    {
        // Read a fresh snapshot on the UI loop. The notification pointer expires here.
        unsafe { PostMessageW(hwnd, POWER_CHANGED, PBT_APMPOWERSTATUSCHANGE as usize, 0) };
        return 1;
    }
    if message == WM_POWERBROADCAST
        && matches!(
            wparam as u32,
            PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL
        )
    {
        unsafe {
            EndMenu();
            PostMessageW(hwnd, POWER_CHANGED, wparam, 0);
        }
        return 1;
    }
    if message == WM_TIMECHANGE {
        // Wake the message loop to re-evaluate the open menu's deadline.
        if MENU_DEADLINE.get().is_some() {
            unsafe { EndMenu() };
        }
        unsafe {
            PostMessageW(hwnd, WM_NULL, 0, 0);
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

pub fn create(canvas: u32) -> io::Result<HWND> {
    let class_name = wide("TBJiNativePet");
    let title = wide(TITLE);
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let mut class: WNDCLASSW = unsafe { mem::zeroed() };
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.hCursor = unsafe { LoadCursorW(ptr::null_mut(), IDC_HAND) };
    class.hIcon = unsafe { LoadIconW(instance, usize::from(APP_ICON_ID) as *const u16) };
    if class.hIcon.is_null() {
        return Err(io::Error::last_os_error());
    }
    class.lpszClassName = class_name.as_ptr();
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    if taskbar_created == 0 {
        return Err(io::Error::other("注册 TaskbarCreated 消息失败"));
    }
    TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    let mut area = RECT::default();
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let size = canvas as i32;
    let x = area.left + (area.right - area.left - size).max(0) / 2;
    let y = area.top + (area.bottom - area.top - size).max(0) / 2;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            size,
            size,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // UIPI filters a lower-integrity Explorer's broadcast when the pet is elevated.
        let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
        let mut filter = CHANGEFILTERSTRUCT {
            cbSize: mem::size_of::<CHANGEFILTERSTRUCT>() as u32,
            ExtStatus: 0,
        };
        if unsafe { ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, &mut filter) }
            == 0
        {
            let error = io::Error::last_os_error();
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err(io::Error::other(format!(
                "允许 TaskbarCreated 消息失败：{error}"
            )));
        }
        Ok(hwnd)
    }
}

pub fn work_area(point: POINT) -> io::Result<RECT> {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.rcWork)
}

pub struct Bitmap {
    pub(crate) dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    pixels: *mut u8,
    pub width: i32,
    pub height: i32,
}

impl Bitmap {
    pub fn new(width: i32, height: i32) -> io::Result<Self> {
        let mut info: BITMAPINFO = unsafe { mem::zeroed() };
        let header = &mut info.bmiHeader;
        header.biSize = mem::size_of_val(header) as u32;
        header.biWidth = width;
        header.biHeight = -height;
        header.biPlanes = 1;
        header.biBitCount = 32;
        header.biCompression = BI_RGB;
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut pixels: *mut c_void = ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0) };
        if bitmap.is_null() {
            let error = io::Error::last_os_error();
            unsafe {
                DeleteDC(dc);
            }
            return Err(error);
        }
        let original = unsafe { SelectObject(dc, bitmap) };
        if original.is_null() || original as isize == -1 {
            let error = io::Error::last_os_error();
            unsafe {
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
            return Err(error);
        }
        Ok(Self {
            dc,
            bitmap,
            original,
            pixels: pixels.cast(),
            width,
            height,
        })
    }

    pub fn pixels_mut(&mut self) -> &mut [[u8; 4]] {
        // CreateDIBSection owns a contiguous, top-down 32-bit buffer with no row padding.
        unsafe {
            std::slice::from_raw_parts_mut(self.pixels.cast(), (self.width * self.height) as usize)
        }
    }

    pub fn pixels(&self) -> &[[u8; 4]] {
        unsafe {
            std::slice::from_raw_parts(self.pixels.cast(), (self.width * self.height) as usize)
        }
    }

    pub fn present(&self, hwnd: HWND, rect: RECT, origin: POINT) -> io::Result<()> {
        let position = POINT {
            x: rect.left,
            y: rect.top,
        };
        let size = SIZE {
            cx: rect.right - rect.left,
            cy: rect.bottom - rect.top,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            if UpdateLayeredWindow(
                hwnd,
                ptr::null_mut(),
                &position,
                &size,
                self.dc,
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub struct Tray {
    icon: NOTIFYICONDATAW,
    identity: notifications::Identity,
    notifier: Option<notifications::Notifier>,
}

impl Tray {
    pub fn add(hwnd: HWND, production: bool, settings: std::path::PathBuf) -> Self {
        let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        data.cbSize = mem::size_of_val(&data) as u32;
        data.hWnd = hwnd;
        data.uID = TRAY_ICON_ID;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) as HICON };
        for (slot, unit) in data.szTip.iter_mut().zip(TRAY_TITLE.encode_utf16()) {
            *slot = unit;
        }
        let mut tray = Self {
            icon: data,
            identity: notifications::Identity::new(production, &settings),
            notifier: None,
        };
        if let Err(error) = tray.install() {
            eprintln!("托盘图标注册失败，等待资源管理器重建托盘：{error}");
        }
        tray
    }

    fn install(&mut self) -> io::Result<()> {
        if unsafe { Shell_NotifyIconW(NIM_ADD, &self.icon) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut version = self.icon;
        version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &version) } == 0 {
            let error = io::Error::last_os_error();
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &version);
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn restore(&mut self) -> io::Result<()> {
        // After an Explorer restart the shell no longer knows this icon, so deleting is best effort.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon);
        }
        self.install()
    }

    pub fn notify(
        &mut self,
        icon: NotificationIcon,
        title: &str,
        message: &str,
    ) -> crate::Result<()> {
        let notifier = match self.notifier.take() {
            Some(notifier) => notifier,
            None => notifications::Notifier::new(&self.identity)?,
        };
        let result = notifier.notify(icon, title, message);
        self.notifier = Some(notifier);
        result
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon);
        }
    }
}

pub fn set_drag_cursor(hwnd: HWND, dragging: bool) {
    if DRAGGING.swap(dragging, Ordering::Relaxed) == dragging {
        return;
    }
    let mut point = POINT::default();
    let mut rect = RECT::default();
    let inside = unsafe { IsWindowVisible(hwnd) } != 0
        && unsafe { GetCursorPos(&mut point) } != 0
        && unsafe { GetWindowRect(hwnd, &mut rect) } != 0
        && point.x >= rect.left
        && point.x < rect.right
        && point.y >= rect.top
        && point.y < rect.bottom;
    if dragging || inside {
        let cursor = if dragging { IDC_SIZEALL } else { IDC_HAND };
        unsafe {
            SetCursor(LoadCursorW(ptr::null_mut(), cursor));
        }
    }
}

pub fn set_click_through(hwnd: HWND, enabled: bool) -> io::Result<()> {
    // The window always has layered and tool-window styles, so a previous value of zero is an error.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let transparent = WS_EX_TRANSPARENT as isize;
    let next = if enabled {
        style | transparent
    } else {
        style & !transparent
    };
    if next == style {
        return Ok(());
    }
    if unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct PopupMenu(HMENU);

impl PopupMenu {
    fn new() -> io::Result<Self> {
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(menu))
    }
}

impl Drop for PopupMenu {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.0) };
    }
}

fn append_menu(menu: HMENU, flags: u32, id: usize, label: &str) -> io::Result<()> {
    if unsafe { AppendMenuW(menu, flags, id, wide(label).as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn append_submenu(parent: HMENU, label: &str) -> io::Result<HMENU> {
    let child = PopupMenu::new()?;
    append_menu(parent, MF_POPUP, child.0 as usize, label)?;
    let menu = child.0;
    // DestroyMenu on the parent now destroys the child as well.
    mem::forget(child);
    Ok(menu)
}

pub fn menu<'a>(
    hwnd: HWND,
    anchor: Option<POINT>,
    visible: bool,
    quiet: bool,
    toggles: [bool; 9],
    actions: (
        impl Iterator<Item = (u32, &'a str, bool)>,
        impl Iterator<Item = (crate::motion::Category, (u32, &'a str, bool))> + Clone,
    ),
    focus: &[(u32, String, bool)],
    modes: Option<&crate::presets::Modes>,
    deadline: Option<Instant>,
) -> io::Result<u32> {
    let root = PopupMenu::new()?;
    let popup = root.0;
    let mut cursor = anchor.unwrap_or_default();
    let mut choice = 0;
    if anchor.is_some() || unsafe { GetCursorPos(&mut cursor) } != 0 {
        let toggle = if visible {
            "隐藏桌宠"
        } else {
            "显示桌宠"
        };
        let (mut common, mut other) = (actions.0.peekable(), actions.1.peekable());
        let has_common = common.peek().is_some();
        let has_other = other.peek().is_some();
        if has_common || has_other {
            let all = append_submenu(popup, "全部动作")?;
            let append_action = |menu, (id, label, enabled): (u32, &str, bool)| {
                let label = if label.contains('&') {
                    std::borrow::Cow::Owned(label.replace('&', "&&"))
                } else {
                    std::borrow::Cow::Borrowed(label)
                };
                let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
                append_menu(menu, flags, id as usize, &label)
            };
            if has_common {
                append_menu(all, MF_STRING | MF_GRAYED, 0, "常用动作")?;
                common.try_for_each(|row| append_action(all, row))?;
                if has_other {
                    append_menu(all, MF_SEPARATOR, 0, "")?;
                }
            }
            for category in crate::motion::Category::ALL {
                let mut entries = other.clone().filter(|(group, _)| *group == category);
                if let Some((_, first)) = entries.next() {
                    let submenu = append_submenu(all, category.label())?;
                    append_action(submenu, first)?;
                    entries.try_for_each(|(_, row)| append_action(submenu, row))?;
                }
            }
        }
        for (id, label, enabled) in focus {
            let flags = MF_STRING | if *enabled { 0 } else { MF_GRAYED };
            append_menu(popup, flags, *id as usize, label)?;
        }
        let check = |checked| if checked { MF_CHECKED } else { MF_UNCHECKED };
        let [through, mirror, speech, snap, wander, follow, peek, proximity, pin] = toggles;
        if has_common || has_other || !focus.is_empty() {
            append_menu(popup, MF_SEPARATOR, 0, "")?;
        }
        append_menu(popup, MF_STRING, TOGGLE as usize, toggle)?;
        let through_flags = check(through) | if follow { MF_GRAYED } else { 0 };
        append_menu(
            popup,
            MF_STRING | through_flags,
            CLICK_THROUGH as usize,
            "整窗鼠标穿透",
        )?;
        if let Some(modes) = modes {
            let presets = append_submenu(popup, "配置预设")?;
            for (id, label) in [(100, "工作"), (101, "娱乐"), (102, "安静")] {
                append_menu(presets, MF_STRING, id, label)?;
            }
            for (i, label) in ["自定义 1", "自定义 2", "自定义 3"].into_iter().enumerate()
            {
                if modes.has_slot(i) {
                    append_menu(presets, MF_STRING, 103 + i, label)?;
                }
            }
            append_menu(presets, MF_SEPARATOR, 0, "")?;
            let flags = if modes.can_restore() {
                MF_STRING
            } else {
                MF_GRAYED
            };
            append_menu(presets, flags, 106, "恢复上次设置")?;
            append_menu(presets, MF_STRING, 107, "管理预设…")?;
        }
        let options = append_submenu(popup, "桌宠选项")?;
        for (id, label, flags) in [
            (MIRROR, "镜像角色", check(mirror)),
            (SPEECH, "随机自言自语", check(speech)),
            (SNAP, "贴近边缘时吸附", check(snap)),
            (PIN, "贴底", check(pin) | if follow { MF_GRAYED } else { 0 }),
            (WANDER, "自主巡游", check(wander)),
            (FOLLOW, "逗猫棒模式：追随鼠标", check(follow)),
            (PEEK, "自动贴边半隐藏", check(peek)),
            (PROXIMITY, "鼠标靠近反应", check(proximity)),
            (QUIET, "静默模式", check(quiet)),
            (RECOVER, "找回角色", 0),
            (NOTIFICATION_TEST, "测试 Windows 通知", 0),
        ] {
            append_menu(options, MF_STRING | flags, id as usize, label)?;
        }
        append_menu(popup, MF_SEPARATOR, 0, "")?;
        append_menu(popup, MF_STRING, SETTINGS as usize, "打开设置")?;
        append_menu(popup, MF_STRING, EXIT as usize, "退出")?;
        if let Some(deadline) = deadline {
            let wait = deadline.saturating_duration_since(Instant::now());
            if unsafe { SetTimer(hwnd, MENU_TIMER, timer_interval(wait), None) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // TrackPopupMenu runs its own message loop. End it at the earliest
            // focus or recycle deadline so the main loop can act on whichever
            // expired and refresh the menu commands.
            MENU_DEADLINE.set(Some(deadline));
        }
        unsafe {
            SetForegroundWindow(hwnd);
            choice = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                cursor.x,
                cursor.y,
                0,
                hwnd,
                ptr::null(),
            ) as u32;
            PostMessageW(hwnd, WM_NULL, 0, 0);
        }
        if deadline.is_some() {
            MENU_DEADLINE.set(None);
            unsafe { KillTimer(hwnd, MENU_TIMER) };
        }
    }
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_intervals_round_up_and_stay_within_limits() {
        assert_eq!(
            u128::from(timer_interval(Duration::ZERO)),
            u128::from(USER_TIMER_MINIMUM)
        );
        assert_eq!(timer_interval(Duration::from_micros(10_001)), 11);
        assert_eq!(
            u128::from(timer_interval(Duration::from_millis(
                u64::from(USER_TIMER_MAXIMUM) + 1
            ))),
            u128::from(USER_TIMER_MAXIMUM)
        );
    }
}
