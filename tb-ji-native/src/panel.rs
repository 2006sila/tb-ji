#[path = "panel_chrome.rs"]
mod chrome;
#[path = "panel_geometry.rs"]
mod geometry;
#[path = "panel_pages.rs"]
mod pages;
#[path = "panel_preview.rs"]
mod preview;

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    io, mem,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr,
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{CreateFontIndirectW, DeleteObject, InvalidateRect, HBRUSH, HFONT},
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_OWNERDRAW, SS_RIGHT},
    },
    UI::{
        Controls::{
            Dialogs::{
                ChooseColorW, CommDlgExtendedError, GetOpenFileNameW, CC_FULLOPEN, CC_RGBINIT,
                CHOOSECOLORW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
                OPENFILENAMEW,
            },
            InitCommonControlsEx, DRAWITEMSTRUCT, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
            TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_NOTICKS,
        },
        Input::KeyboardAndMouse::{
            EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_SHIFT, VK_TAB,
        },
        WindowsAndMessaging::*,
    },
};

use crate::{
    config::{AvatarMode, Settings, PRESS_COUNT_MAX},
    focus,
    scene::physical,
    video::Frame,
    wander::{DURATIONS, MODES},
    window,
};
use chrome::{fill, PREVIEW_BG};
use preview::Preview;

pub const FIELD_CHANGED: u32 = WM_APP + 6;
pub const CLOSE_REQUESTED: u32 = WM_APP + 7;
pub const LAYOUT_CHANGED: u32 = WM_APP + 8;
pub const BOUNDS_CHANGED: u32 = WM_APP + 9;
pub const FOCUS_ACTION: u32 = WM_APP + 10;
const WIDTH: i32 = 756;
const HEIGHT: i32 = 482;
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_APPWINDOW;
const CLOSE: i32 = IDOK;
const TBM_GETPOS: u32 = WM_USER;
const CB_GETDROPPEDSTATE: u32 = 0x0157;

pub const SCALE: i32 = 10;
pub const SQUASH: i32 = 11;
pub const OPACITY: i32 = 12;
pub const SIZE_LOCK: i32 = 20;
pub const MIRROR: i32 = 22;
pub const TURN: i32 = 23;
pub const SPEECH: i32 = 24;
pub const KEEP_SPEECH: i32 = 25;
pub const SNAP: i32 = 26;
pub const PIN: i32 = 27;
pub const THROUGH: i32 = 28;
pub const AVATAR_DIRECT: i32 = 29;
pub const AVATAR_OPEN: i32 = 30;
pub const AVATAR_RESET: i32 = 31;
pub const BACKGROUND_OPEN: i32 = 32;
pub const BACKGROUND_RESET: i32 = 33;
const MEDIA_STATUS: i32 = 34;
pub const FONT_OPEN: i32 = 35;
pub const FONT_RESET: i32 = 36;
pub const FOCUS_ENABLED: i32 = 40;
pub const FOCUS_NOTIFY: i32 = 41;
pub const FOCUS_MINUTES: i32 = 42;
pub const BREAK_MINUTES: i32 = 43;
pub const RECYCLE_ENABLED: i32 = 44;
pub const RECYCLE_DIRECT: i32 = 45;
pub const WANDER_ENABLED: i32 = 50;
pub const WANDER_MODE: i32 = 51;
pub const WANDER_EDGE: i32 = 52;
pub const WANDER_CONTINUOUS: i32 = 53;
pub const WANDER_DURATION: i32 = 54;
pub const WANDER_MIN: i32 = 55;
pub const WANDER_MAX: i32 = 56;
pub const WANDER_DISTANCE: i32 = 57;
pub const WANDER_MOVEMENT: i32 = 58;
pub const WANDER_PAUSE: i32 = 59;
pub const FOLLOW: i32 = 62;
pub const FOLLOW_INTERVAL: i32 = 63;
pub const PEEK: i32 = 64;
pub const PEEK_VISIBLE: i32 = 65;
pub const PEEK_TRIGGER: i32 = 66;
pub const PROXIMITY: i32 = 67;
pub const PROXIMITY_RADIUS: i32 = 68;
pub const PROXIMITY_AMPLITUDE: i32 = 69;
pub const PROXIMITY_MODE: i32 = 89;
pub const IDLE_ENABLED: i32 = 90;
pub const IDLE_DELAY: i32 = 91;
pub const SLEEP_DELAY: i32 = 92;
pub const IDLE_SNAP: i32 = 93;
pub const IDLE_WAKE: i32 = 94;
pub const PRESS_MODE: i32 = 95;
pub const PRESS_HOLD: i32 = 96;
pub const PRESS_RANDOM: i32 = 97;
pub const PRESS_RANDOM_COUNT: i32 = 98;
pub const PRESS_SQUASH_COUNT: i32 = 99;
pub const PRESS_SQUASH_SPEED: i32 = 100;
pub const PRESS_WOBBLE_COUNT: i32 = 101;
pub const PRESS_WOBBLE_SPEED: i32 = 102;
pub const PRESS_COMBO_SPEED: i32 = 103;
pub const SNAP_DISTANCE: i32 = 104;
pub const RETURN_EDGE: i32 = 105;
pub const SPEECH_INTERVAL: i32 = 106;
pub const CUSTOM_LINES: i32 = 107;
pub const CLICK_LINES: i32 = 108;
const CUSTOM_LINES_STATUS: i32 = 149;
const CLICK_LINES_STATUS: i32 = 150;
pub const SPEECH_WIDTH: i32 = 109;
pub const SPEECH_HEIGHT: i32 = 117;
pub const SPEECH_X: i32 = 118;
pub const SPEECH_Y: i32 = 119;
pub const SPEECH_SIZE_LOCK: i32 = 113;
pub const SPEECH_FONT: i32 = 114;
pub const SPEECH_BACKGROUND: i32 = 115;
pub const SPEECH_TEXT_COLOR: i32 = 116;
pub const SPEECH_FOLLOW: i32 = 120;
pub const SPEECH_POSITION_LOCK: i32 = 121;
pub const HIDE_GEAR: i32 = 124;
const FOCUS_STATUS: i32 = 125;
const FOCUS_BUTTONS: [i32; 3] = [126, 127, 128];
pub const LAUNCH_AT_LOGIN: i32 = 129;
const SYSTEM_STATUS: i32 = 130;

pub(super) const SPEECH_FONTS: [(&str, &str); 6] = [
    ("Microsoft YaHei UI", "微软雅黑 UI"),
    ("Microsoft YaHei", "微软雅黑"),
    ("SimHei", "黑体"),
    ("SimSun", "宋体"),
    ("DengXian", "等线"),
    ("system-ui", "系统默认"),
];

const WANDER_CHECKS: [(i32, &str); 2] = [
    (WANDER_ENABLED, "启用自主巡游"),
    (WANDER_CONTINUOUS, "连续自主巡游"),
];
const WANDER_SLIDERS: [(i32, &str, i32, i32); 5] = [
    (WANDER_MIN, "最短间隔", 30, 3600),
    (WANDER_MAX, "最长间隔", 60, 7200),
    (WANDER_DISTANCE, "单段移动距离", 40, 500),
    (WANDER_MOVEMENT, "单段移动时长", 1, 30),
    (WANDER_PAUSE, "连续段间停留", 0, 10),
];
const WANDER_COMBOS: [(i32, &str); 3] = [
    (WANDER_MODE, "巡游档位"),
    (WANDER_EDGE, "边缘行为"),
    (WANDER_DURATION, "连续运行时长"),
];
const OTHER_COMBOS: [(i32, &str); 3] = [
    (PROXIMITY_MODE, "反应方式"),
    (PRESS_MODE, "按压模式"),
    (SPEECH_FONT, "系统字体"),
];

const MEDIA_BUTTONS: [(i32, &str); 6] = [
    (AVATAR_OPEN, "导入头像"),
    (AVATAR_RESET, "恢复默认角色"),
    (BACKGROUND_OPEN, "导入气泡背景"),
    (BACKGROUND_RESET, "清除气泡背景"),
    (FONT_OPEN, "导入气泡字体"),
    (FONT_RESET, "恢复默认字体"),
];

const CHECKBOXES: [(i32, &str); 27] = [
    (SIZE_LOCK, "锁定角色大小"),
    (MIRROR, "镜像角色"),
    (TURN, "随移动方向转身"),
    (HIDE_GEAR, "隐藏角色设置齿轮"),
    (SPEECH, "随机自言自语"),
    (KEEP_SPEECH, "气泡常驻"),
    (SNAP, "靠近边缘吸附"),
    (PIN, "贴在屏幕底部"),
    (THROUGH, "整窗鼠标穿透"),
    (AVATAR_DIRECT, "保留原图（支持动图）"),
    (FOCUS_ENABLED, "启用专注计时"),
    (FOCUS_NOTIFY, "到期时发送 Windows 通知"),
    (RECYCLE_ENABLED, "启用拖入文件回收"),
    (RECYCLE_DIRECT, "直接放入回收站"),
    (FOLLOW, "逗猫棒模式"),
    (PEEK, "自动贴边半隐藏"),
    (PROXIMITY, "鼠标靠近反应"),
    (IDLE_ENABLED, "启用空闲状态"),
    (IDLE_SNAP, "睡眠时自动贴边"),
    (IDLE_WAKE, "系统输入自动唤醒"),
    (PRESS_HOLD, "按住保持压扁"),
    (PRESS_RANDOM, "随机模式"),
    (PRESS_RANDOM_COUNT, "随机次数"),
    (RETURN_EDGE, "拖动后回贴原边"),
    (SPEECH_SIZE_LOCK, "锁定气泡尺寸"),
    (SPEECH_FOLLOW, "对话框跟随角色"),
    (SPEECH_POSITION_LOCK, "锁定对话框位置"),
];
const SCALE_MIN: i32 = 30;
const SCALE_MAX: i32 = 140;
const SLIDERS: [(i32, &str, i32, i32); 23] = [
    (SCALE, "角色大小", SCALE_MIN, SCALE_MAX),
    (SQUASH, "Q 弹强度", 0, 100),
    (OPACITY, "气泡不透明度", 35, 100),
    (FOCUS_MINUTES, "专注时长", 5, 180),
    (BREAK_MINUTES, "休息时长", 1, 60),
    (FOLLOW_INTERVAL, "逗猫棒刷新间隔", 1, 100),
    (PEEK_VISIBLE, "露出宽度", 24, 180),
    (PEEK_TRIGGER, "恢复距离", 8, 240),
    (PROXIMITY_RADIUS, "反应距离", 60, 480),
    (PROXIMITY_AMPLITUDE, "反应幅度", 0, 500),
    (IDLE_DELAY, "发呆等待时间", 30, 1800),
    (SLEEP_DELAY, "睡眠等待时间", 60, 3600),
    (PRESS_SQUASH_COUNT, "Q 弹次数", 1, PRESS_COUNT_MAX),
    (PRESS_SQUASH_SPEED, "Q 弹速率", 25, 300),
    (PRESS_WOBBLE_COUNT, "不倒翁次数", 1, PRESS_COUNT_MAX),
    (PRESS_WOBBLE_SPEED, "不倒翁速率", 25, 300),
    (PRESS_COMBO_SPEED, "组合速率", 25, 300),
    (SNAP_DISTANCE, "吸附距离", 0, 160),
    (SPEECH_INTERVAL, "台词间隔", 1, 120),
    (SPEECH_WIDTH, "宽度", 40, 414),
    (SPEECH_HEIGHT, "高度", 28, 594),
    (SPEECH_X, "文字横移", -80, 160),
    (SPEECH_Y, "文字纵移", -50, 200),
];

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
        match message {
            WM_ERASEBKGND => {
                chrome::backdrop(hwnd, wparam as _);
                1
            }
            WM_CTLCOLORSTATIC => chrome::static_color(wparam as _, lparam as HWND) as isize,
            WM_DRAWITEM => {
                let draw = &*(lparam as *const DRAWITEMSTRUCT);
                let id = draw.CtlID as i32;
                if id == pages::PREVIEW {
                    let state =
                        GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) as *const RefCell<Preview>;
                    if let Some(state) = state.as_ref() {
                        state.borrow().paint(draw);
                    } else {
                        fill(draw.hDC, &draw.rcItem, PREVIEW_BG);
                    }
                    1
                } else if id == CLOSE || pages::NAV.contains(&id) {
                    chrome::button(hwnd, draw, id);
                    1
                } else {
                    DefWindowProcW(hwnd, message, wparam, lparam)
                }
            }
            WM_CLOSE => {
                PostMessageW(owner, CLOSE_REQUESTED, hwnd as usize, 0);
                0
            }
            WM_GETMINMAXINFO if !owner.is_null() => {
                let info = &mut *(lparam as *mut MINMAXINFO);
                if let Err(error) = geometry::track_limits(hwnd, info) {
                    eprintln!("读取设置窗口尺寸限制失败：{error}");
                }
                0
            }
            WM_DPICHANGED => {
                let rect = &*(lparam as *const RECT);
                if SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) == 0
                {
                    eprintln!("调整设置窗口 DPI 失败：{}", io::Error::last_os_error());
                }
                0
            }
            WM_SIZE if !owner.is_null() && wparam != SIZE_MINIMIZED as usize => {
                PostMessageW(owner, LAYOUT_CHANGED, hwnd as usize, 0);
                0
            }
            WM_EXITSIZEMOVE => {
                PostMessageW(owner, LAYOUT_CHANGED, hwnd as usize, 0);
                PostMessageW(owner, BOUNDS_CHANGED, hwnd as usize, 0);
                0
            }
            WM_HSCROLL if lparam != 0 => {
                let control = lparam as HWND;
                PostMessageW(
                    owner,
                    FIELD_CHANGED,
                    GetDlgCtrlID(control) as usize,
                    SendMessageW(control, TBM_GETPOS, 0, 0),
                );
                0
            }
            WM_COMMAND
                if wparam >> 16 == EN_CHANGE as usize
                    && matches!((wparam & 0xffff) as i32, CUSTOM_LINES | CLICK_LINES) =>
            {
                PostMessageW(owner, FIELD_CHANGED, wparam & 0xffff, 0);
                0
            }
            WM_COMMAND if wparam >> 16 == CBN_SELCHANGE as usize => {
                let id = (wparam & 0xffff) as i32;
                let choice = SendMessageW(lparam as HWND, CB_GETCURSEL, 0, 0);
                if choice != CB_ERR as isize {
                    PostMessageW(owner, FIELD_CHANGED, id as usize, choice);
                }
                0
            }
            WM_COMMAND if wparam >> 16 == BN_CLICKED as usize => {
                let id = (wparam & 0xffff) as i32;
                if id == CLOSE || id == IDCANCEL {
                    PostMessageW(owner, CLOSE_REQUESTED, hwnd as usize, 0);
                } else if pages::NAV.contains(&id) {
                    pages::show(hwnd, id);
                    PostMessageW(owner, WM_NULL, 0, 0);
                } else if FOCUS_BUTTONS.contains(&id) {
                    let command = GetWindowLongPtrW(lparam as HWND, GWLP_USERDATA);
                    if command != 0 {
                        PostMessageW(owner, FOCUS_ACTION, command as usize, 0);
                    }
                } else if lparam != 0 {
                    let state = SendMessageW(lparam as HWND, BM_GETCHECK, 0, 0);
                    PostMessageW(owner, FIELD_CHANGED, id as usize, state);
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
pub struct Panel {
    pub hwnd: HWND,
    preview: Box<RefCell<Preview>>,
    fonts: RefCell<[Font; 3]>,
    layout_scale: Cell<u32>,
    focus_display: Cell<Option<(focus::Phase, bool, u64)>>,
}

impl Panel {
    pub(super) fn refresh_system(&self, enabled: bool, available: bool, status: &str) {
        unsafe {
            SendMessageW(
                self.item(LAUNCH_AT_LOGIN),
                BM_SETCHECK,
                usize::from(enabled),
                0,
            );
            EnableWindow(self.item(LAUNCH_AT_LOGIN), i32::from(available));
            SetWindowTextW(self.item(SYSTEM_STATUS), window::wide(status).as_ptr());
        }
    }

    pub fn open(owner: HWND, settings: &Settings, allow_size: bool) -> io::Result<Self> {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class_name = window::wide("TBJiNativeSettings");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            hIcon: unsafe { LoadIconW(instance, 1usize as *const u16) },
            cbWndExtra: mem::size_of::<isize>() as i32,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                return Err(error);
            }
        }
        let controls = INITCOMMONCONTROLSEX {
            dwSize: mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if unsafe { InitCommonControlsEx(&controls) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let bounds = geometry::initial(owner, settings, STYLE, EX_STYLE, WIDTH, HEIGHT)?;
        let hwnd = unsafe {
            CreateWindowExW(
                EX_STYLE,
                class_name.as_ptr(),
                window::wide("TB 姬设置").as_ptr(),
                STYLE,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let panel = Self {
            hwnd,
            preview: Box::default(),
            fonts: RefCell::default(),
            layout_scale: Cell::default(),
            focus_display: Cell::default(),
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner as isize);
        }
        for (id, title) in pages::titles() {
            panel.control(
                instance,
                "BUTTON",
                title,
                id,
                WS_TABSTOP | BS_OWNERDRAW as u32,
            )?;
        }
        for (id, title) in pages::LABELS {
            panel.control(instance, "STATIC", title, id, 0)?;
        }
        panel.control(instance, "STATIC", "", FOCUS_STATUS, 0)?;
        for id in FOCUS_BUTTONS {
            panel.control(instance, "BUTTON", "", id, WS_TABSTOP)?;
        }
        panel.control(instance, "STATIC", "", SYSTEM_STATUS, 0)?;
        panel.control(
            instance,
            "BUTTON",
            "登录 Windows 时启动",
            LAUNCH_AT_LOGIN,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        let view = panel.control(instance, "STATIC", "", pages::PREVIEW, SS_OWNERDRAW)?;
        unsafe {
            SetWindowLongPtrW(
                view,
                GWLP_USERDATA,
                (&*panel.preview as *const RefCell<Preview>) as isize,
            );
        }
        panel.control(instance, "STATIC", "", pages::MATERIALS, 0)?;
        for (id, label, min, max) in SLIDERS.into_iter().chain(WANDER_SLIDERS) {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            panel.control(instance, "STATIC", "", id + 200, SS_RIGHT)?;
            let slider = panel.control(
                instance,
                "msctls_trackbar32",
                "",
                id,
                WS_TABSTOP | TBS_NOTICKS,
            )?;
            unsafe {
                SendMessageW(slider, TBM_SETRANGEMIN, 0, min as isize);
                SendMessageW(slider, TBM_SETRANGEMAX, 1, max as isize);
            }
        }
        for (id, label) in CHECKBOXES.into_iter().chain(WANDER_CHECKS) {
            panel.control(
                instance,
                "BUTTON",
                label,
                id,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            )?;
        }
        for (id, label) in MEDIA_BUTTONS {
            panel.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (id, lines) in [
            (CUSTOM_LINES, &settings.custom_lines),
            (CLICK_LINES, &settings.press_squash_lines),
        ] {
            panel.control(
                instance,
                "EDIT",
                &lines.join("\r\n"),
                id,
                WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_WANTRETURN as u32,
            )?;
        }
        for status in [CUSTOM_LINES_STATUS, CLICK_LINES_STATUS] {
            panel.control(instance, "STATIC", "", status, 0)?;
        }
        for id in [SPEECH_BACKGROUND, SPEECH_TEXT_COLOR] {
            panel.control(instance, "BUTTON", "", id, WS_TABSTOP)?;
        }
        panel.control(instance, "STATIC", "", MEDIA_STATUS, 0)?;
        for (id, label) in WANDER_COMBOS.into_iter().chain(OTHER_COMBOS) {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            let combo = panel.control(
                instance,
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            )?;
            let add = |label: &str| unsafe {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    0,
                    window::wide(label).as_ptr() as isize,
                );
            };
            match id {
                PRESS_MODE => ["Q 弹", "不倒翁", "组合", "关闭点击动画"]
                    .into_iter()
                    .for_each(add),
                SPEECH_FONT => SPEECH_FONTS.iter().for_each(|(_, label)| add(label)),
                WANDER_MODE => MODES.iter().for_each(|(_, label)| add(label)),
                WANDER_EDGE => ["允许离开边缘", "喜欢贴边"].into_iter().for_each(add),
                PROXIMITY_MODE => crate::proximity::MODES
                    .iter()
                    .for_each(|(_, label)| add(label)),
                WANDER_DURATION => DURATIONS.iter().for_each(|seconds| {
                    if *seconds == 0 {
                        add("一直运行");
                    } else {
                        add(&format!("{seconds} 秒"));
                    }
                }),
                _ => unreachable!(),
            }
        }
        panel.control(
            instance,
            "BUTTON",
            "保存并关闭",
            CLOSE,
            WS_TABSTOP | BS_OWNERDRAW as u32,
        )?;
        panel.layout()?;
        panel.refresh(settings, allow_size);
        panel.set_line_count(CUSTOM_LINES, settings.custom_lines.len(), 0);
        panel.set_line_count(CLICK_LINES, settings.press_squash_lines.len(), 0);
        pages::show(hwnd, pages::WELCOME);
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(panel.item(pages::WELCOME));
        }
        Ok(panel)
    }

    fn control(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
        class: &str,
        text: &str,
        id: i32,
        style: u32,
    ) -> io::Result<HWND> {
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                window::wide(class).as_ptr(),
                window::wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                self.hwnd,
                id as usize as _,
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(hwnd)
    }

    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id) }
    }

    pub fn layout(&self) -> io::Result<()> {
        let dpi = layout_dpi(self.hwnd);
        if self.layout_scale.get() == dpi {
            return Ok(());
        }
        let fonts = [
            new_font(dpi, 13, 400)?,
            new_font(dpi, 22, 600)?,
            new_font(dpi, 14, 600)?,
        ];
        pages::layout(|id, x, y, width, height| unsafe {
            let item = self.item(id);
            SetWindowPos(
                item,
                ptr::null_mut(),
                physical(x, dpi),
                physical(y, dpi),
                physical(width, dpi),
                physical(height, dpi),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let font = match id {
                pages::BRAND | pages::HEADING => fonts[1].0,
                pages::PREVIEW_LABEL => fonts[2].0,
                _ => fonts[0].0,
            };
            SendMessageW(item, WM_SETFONT, font as usize, 0);
        });
        self.fonts.replace(fonts);
        self.layout_scale.set(dpi);
        self.preview.borrow_mut().invalidate_style();
        unsafe { InvalidateRect(self.hwnd, ptr::null(), 1) };
        Ok(())
    }

    pub(super) fn record_bounds(&self, settings: &mut Settings) -> io::Result<bool> {
        geometry::record(self.hwnd, settings)
    }

    pub(super) fn showing_focus(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, 0) == pages::FOCUS_PAGE as isize }
    }

    pub(super) fn refresh_focus(&self, settings: &Settings) {
        if !self.showing_focus() {
            return;
        }
        let now = focus::now_ms();
        let session = settings.focus_session;
        let enabled = settings.focus_timer_enabled;
        let state = (session.state, enabled, session.remaining(now));
        if self.focus_display.get() == Some(state) {
            return;
        }
        self.focus_display.set(Some(state));
        let (status, actions) = session.display(enabled, now);
        unsafe {
            SetWindowTextW(self.item(FOCUS_STATUS), window::wide(&status).as_ptr());
            for (index, id) in FOCUS_BUTTONS.into_iter().enumerate() {
                let button = self.item(id);
                if let Some(&(command, text)) = actions.get(index) {
                    if GetWindowLongPtrW(button, GWLP_USERDATA) != command as isize {
                        SetWindowLongPtrW(button, GWLP_USERDATA, command as isize);
                        SetWindowTextW(button, window::wide(text).as_ptr());
                        ShowWindow(button, SW_SHOWNA);
                    }
                } else if GetWindowLongPtrW(button, GWLP_USERDATA) != 0 {
                    SetWindowLongPtrW(button, GWLP_USERDATA, 0);
                    ShowWindow(button, SW_HIDE);
                }
            }
        }
    }

    pub(super) fn render_preview(&self, pet: &crate::Pet, now: Instant) {
        self.preview.borrow_mut().update(
            self.item(pages::PREVIEW),
            layout_dpi(self.hwnd),
            pet,
            now,
        );
    }

    pub(super) fn preview_prepared(&self, id: u64, result: Result<Frame, String>) -> bool {
        self.preview.borrow_mut().finish_still(id, result)
    }

    pub(super) fn preview_frame_changed(&self) {
        self.preview.borrow_mut().frame_changed();
    }

    pub fn bring_to_front(&self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
    }

    fn open_dropdown(&self) -> Option<HWND> {
        WANDER_COMBOS
            .iter()
            .chain(OTHER_COMBOS.iter())
            .map(|(id, _)| self.item(*id))
            .find(|combo| unsafe { SendMessageW(*combo, CB_GETDROPPEDSTATE, 0, 0) != 0 })
    }

    pub fn handles_keyboard(&self, message: &MSG) -> bool {
        unsafe {
            let inside = message.hwnd == self.hwnd || IsChild(self.hwnd, message.hwnd) != 0;
            if message.message == WM_KEYDOWN {
                if message.wParam == VK_ESCAPE as usize {
                    if let Some(combo) = self.open_dropdown() {
                        if message.hwnd == combo || IsChild(combo, message.hwnd) != 0 {
                            return false;
                        }
                        SendMessageW(combo, WM_KEYDOWN, message.wParam, message.lParam);
                        return true;
                    }
                }
                if inside {
                    if message.wParam == VK_ESCAPE as usize {
                        PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                        return true;
                    }
                    if message.wParam == VK_TAB as usize && GetKeyState(VK_CONTROL as i32) >= 0 {
                        focus_tab(self.hwnd, GetKeyState(VK_SHIFT as i32) < 0);
                        return true;
                    }
                }
            }
            IsDialogMessageW(self.hwnd, message) != 0
        }
    }

    pub fn refresh(&self, settings: &Settings, allow_size: bool) {
        self.preview.borrow_mut().invalidate_style();
        self.refresh_materials(settings);
        let percent = |value: f64| (value * 100.).round() as i32;
        for (id, value) in [
            (SCALE, percent(settings.scale)),
            (SQUASH, settings.squash_strength.round() as i32),
            (OPACITY, percent(settings.speech_opacity)),
            (
                FOCUS_MINUTES,
                settings.focus_duration_minutes.round() as i32,
            ),
            (
                BREAK_MINUTES,
                settings.break_duration_minutes.round() as i32,
            ),
            (
                FOLLOW_INTERVAL,
                settings.follow_mouse_interval_ms.round() as i32,
            ),
            (PEEK_VISIBLE, settings.peek_visible_pixels.round() as i32),
            (PEEK_TRIGGER, settings.peek_trigger_distance.round() as i32),
            (
                PROXIMITY_RADIUS,
                settings.proximity_reaction_distance.round() as i32,
            ),
            (
                PROXIMITY_AMPLITUDE,
                settings.proximity_reaction_amplitude.round() as i32,
            ),
            (IDLE_DELAY, settings.idle_delay_seconds.round() as i32),
            (SLEEP_DELAY, settings.sleep_delay_seconds.round() as i32),
            (PRESS_SQUASH_COUNT, settings.press_squash_count as i32),
            (PRESS_WOBBLE_COUNT, settings.press_wobble_count as i32),
            (PRESS_SQUASH_SPEED, percent(settings.press_squash_speed)),
            (PRESS_WOBBLE_SPEED, percent(settings.press_wobble_speed)),
            (PRESS_COMBO_SPEED, percent(settings.press_combo_speed)),
            (SNAP_DISTANCE, settings.edge_snap_distance.round() as i32),
            (
                SPEECH_INTERVAL,
                settings.speech_interval_minutes.round() as i32,
            ),
            (SPEECH_WIDTH, settings.speech_width.round() as i32),
            (SPEECH_HEIGHT, settings.speech_height.round() as i32),
            (SPEECH_X, settings.speech_text_x.round() as i32),
            (SPEECH_Y, settings.speech_text_y.round() as i32),
        ] {
            let value = slider_value(id, value);
            let label = if id == SCALE && !allow_size {
                "固定像素".to_owned()
            } else if matches!(id, FOCUS_MINUTES | BREAK_MINUTES | SPEECH_INTERVAL) {
                format!("{value} 分钟")
            } else if id == FOLLOW_INTERVAL {
                format!("{value} ms")
            } else if matches!(id, IDLE_DELAY | SLEEP_DELAY) {
                format!("{value} 秒")
            } else if matches!(
                id,
                PEEK_VISIBLE
                    | PEEK_TRIGGER
                    | PROXIMITY_RADIUS
                    | SNAP_DISTANCE
                    | SPEECH_WIDTH
                    | SPEECH_HEIGHT
                    | SPEECH_X
                    | SPEECH_Y
            ) {
                format!("{value} px")
            } else if matches!(id, PRESS_SQUASH_COUNT | PRESS_WOBBLE_COUNT) {
                format!("{value} 次")
            } else if matches!(
                id,
                PRESS_SQUASH_SPEED | PRESS_WOBBLE_SPEED | PRESS_COMBO_SPEED
            ) {
                format!("{:.2}×", f64::from(value) / 100.)
            } else {
                format!("{value}%")
            };
            unsafe {
                if SendMessageW(self.item(id), TBM_GETPOS, 0, 0) != value as isize {
                    SendMessageW(self.item(id), TBM_SETPOS, 1, value as isize);
                }
                SetWindowTextW(self.item(id + 200), window::wide(&label).as_ptr());
            }
        }
        for (id, on) in [
            (SIZE_LOCK, settings.pet_size_locked),
            (MIRROR, settings.mirrored),
            (TURN, settings.mirror_on_move),
            (HIDE_GEAR, settings.settings_button_hidden),
            (SPEECH, settings.speech_enabled),
            (KEEP_SPEECH, settings.speech_always_visible),
            (SPEECH_SIZE_LOCK, settings.speech_size_locked),
            (SPEECH_FOLLOW, settings.speech_follow_pet),
            (SPEECH_POSITION_LOCK, settings.speech_position_locked),
            (SNAP, settings.edge_snap_enabled),
            (PIN, settings.bottom_pinned),
            (THROUGH, settings.click_through),
            (FOLLOW, settings.follow_mouse),
            (PEEK, settings.auto_peek_enabled),
            (PROXIMITY, settings.proximity_reaction_enabled),
            (IDLE_ENABLED, settings.idle_state_enabled),
            (IDLE_SNAP, settings.idle_snap_enabled),
            (IDLE_WAKE, settings.idle_wake_on_input),
            (PRESS_HOLD, settings.press_squash_hold),
            (PRESS_RANDOM, settings.press_random_enabled),
            (PRESS_RANDOM_COUNT, settings.press_random_count_enabled),
            (RETURN_EDGE, settings.drag_return_to_edge_enabled),
            (
                AVATAR_DIRECT,
                settings.avatar_import_mode == AvatarMode::Direct,
            ),
            (FOCUS_ENABLED, settings.focus_timer_enabled),
            (FOCUS_NOTIFY, settings.focus_notify_windows),
            (RECYCLE_ENABLED, settings.recycle_drop_enabled),
            (RECYCLE_DIRECT, settings.recycle_drop_skip_confirmation),
        ] {
            unsafe {
                SendMessageW(self.item(id), BM_SETCHECK, usize::from(on), 0);
            }
        }
        unsafe {
            EnableWindow(
                self.item(SCALE),
                i32::from(allow_size && !settings.pet_size_locked),
            );
            let mode = settings.press_mode();
            SendMessageW(
                self.item(PRESS_MODE),
                CB_SETCURSEL,
                mode.map_or(3, |mode| mode.index()),
                0,
            );
            for id in [
                PRESS_RANDOM,
                PRESS_RANDOM_COUNT,
                PRESS_SQUASH_COUNT,
                PRESS_WOBBLE_COUNT,
                PRESS_SQUASH_SPEED,
                PRESS_WOBBLE_SPEED,
                PRESS_COMBO_SPEED,
            ] {
                EnableWindow(self.item(id), i32::from(mode.is_some()));
            }
            EnableWindow(
                self.item(SNAP_DISTANCE),
                i32::from(settings.edge_snap_enabled),
            );
            EnableWindow(
                self.item(SPEECH_INTERVAL),
                i32::from(settings.speech_enabled),
            );
            for id in [SPEECH_WIDTH, SPEECH_HEIGHT] {
                EnableWindow(self.item(id), i32::from(!settings.speech_size_locked));
            }
            for (id, label, color) in [
                (SPEECH_BACKGROUND, "背景色", &settings.speech_background),
                (SPEECH_TEXT_COLOR, "文字色", &settings.speech_text_color),
            ] {
                SetWindowTextW(
                    self.item(id),
                    window::wide(&format!("{label} {color}")).as_ptr(),
                );
            }
            self.refresh_speech_font(settings);
            for id in [PIN, THROUGH] {
                EnableWindow(self.item(id), i32::from(!settings.follow_mouse));
            }
            EnableWindow(
                self.item(SPEECH_POSITION_LOCK),
                i32::from(!settings.speech_follow_pet),
            );
            SendMessageW(
                self.item(PROXIMITY_MODE),
                CB_SETCURSEL,
                settings.proximity_reaction_mode.index(),
                0,
            );
            for id in [PEEK_VISIBLE, PEEK_TRIGGER] {
                EnableWindow(self.item(id), i32::from(settings.auto_peek_enabled));
            }
            for id in [PROXIMITY_MODE, PROXIMITY_RADIUS, PROXIMITY_AMPLITUDE] {
                EnableWindow(
                    self.item(id),
                    i32::from(settings.proximity_reaction_enabled),
                );
            }
            for id in [IDLE_DELAY, SLEEP_DELAY, IDLE_SNAP, IDLE_WAKE] {
                EnableWindow(self.item(id), i32::from(settings.idle_state_enabled));
            }
            EnableWindow(
                self.item(RECYCLE_DIRECT),
                i32::from(settings.recycle_drop_enabled),
            );
        }
        self.refresh_wander(settings);
    }

    pub(super) fn refresh_wander(&self, settings: &Settings) {
        let profile = settings.wander_profile();
        let mode = settings.wander_mode();
        let duration = DURATIONS
            .iter()
            .position(|value| *value == profile.duration)
            .unwrap();
        let active = settings.wander_enabled;
        unsafe {
            for (id, checked) in [
                (WANDER_ENABLED, active),
                (WANDER_CONTINUOUS, profile.continuous),
            ] {
                SendMessageW(self.item(id), BM_SETCHECK, usize::from(checked), 0);
            }
            for (id, index, enabled) in [
                (WANDER_MODE, mode, active),
                (WANDER_EDGE, usize::from(profile.edge), active),
                (WANDER_DURATION, duration, active && profile.continuous),
            ] {
                SendMessageW(self.item(id), CB_SETCURSEL, index, 0);
                EnableWindow(self.item(id), i32::from(enabled));
            }
            EnableWindow(self.item(WANDER_CONTINUOUS), i32::from(active));
            for (id, value, enabled, unit) in [
                (WANDER_MIN, profile.min, mode >= 3, " 秒"),
                (WANDER_MAX, profile.max, mode >= 3, " 秒"),
                (WANDER_DISTANCE, profile.distance as u64, mode >= 3, " 像素"),
                (WANDER_MOVEMENT, profile.movement, true, " 秒"),
                (WANDER_PAUSE, profile.pause, profile.continuous, " 秒"),
            ] {
                let control = self.item(id);
                if SendMessageW(control, TBM_GETPOS, 0, 0) != value as isize {
                    SendMessageW(control, TBM_SETPOS, 1, value as isize);
                }
                SetWindowTextW(
                    self.item(id + 200),
                    window::wide(&format!("{value}{unit}")).as_ptr(),
                );
                EnableWindow(control, i32::from(active && enabled));
            }
        }
    }

    pub fn media_status(
        &self,
        settings: &Settings,
        avatar_busy: bool,
        background_busy: bool,
        status: &str,
    ) {
        self.preview.borrow_mut().update_assets(settings);
        self.refresh_materials(settings);
        unsafe {
            for id in [AVATAR_DIRECT, AVATAR_OPEN] {
                EnableWindow(self.item(id), i32::from(!avatar_busy));
            }
            EnableWindow(
                self.item(AVATAR_RESET),
                i32::from(!avatar_busy && settings.avatar_path.is_some()),
            );
            EnableWindow(self.item(BACKGROUND_OPEN), i32::from(!background_busy));
            EnableWindow(
                self.item(BACKGROUND_RESET),
                i32::from(!background_busy && settings.speech_background_image.is_some()),
            );
            self.refresh_speech_font(settings);
            SetWindowTextW(self.item(MEDIA_STATUS), window::wide(status).as_ptr());
        }
    }

    fn refresh_materials(&self, settings: &Settings) {
        unsafe {
            SetWindowTextW(
                self.item(pages::MATERIALS),
                window::wide(&material_labels(settings)).as_ptr(),
            );
        }
    }

    fn refresh_speech_font(&self, settings: &Settings) {
        let family = SPEECH_FONTS
            .iter()
            .position(|(family, _)| *family == settings.speech_font_family);
        unsafe {
            SendMessageW(
                self.item(SPEECH_FONT),
                CB_SETCURSEL,
                family.unwrap_or(usize::MAX),
                0,
            );
            EnableWindow(
                self.item(SPEECH_FONT),
                i32::from(settings.speech_font_path.is_none()),
            );
            EnableWindow(
                self.item(FONT_RESET),
                i32::from(
                    settings.speech_font_path.is_some()
                        || settings.speech_font_family != crate::font::DEFAULT_FAMILY,
                ),
            );
        }
    }

    pub(super) fn read_line_edit(&self, field: i32) -> Vec<String> {
        let text = self.text(field);
        let (kept, over) = crate::speech_lines::limits(&text);
        self.set_line_count(field, kept, over);
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(kept)
            .map(str::to_owned)
            .collect()
    }

    fn text(&self, field: i32) -> String {
        let control = self.item(field);
        let size = unsafe { GetWindowTextLengthW(control) } + 1;
        let mut units = vec![0; size as usize];
        let copied = unsafe { GetWindowTextW(control, units.as_mut_ptr(), size) };
        String::from_utf16_lossy(&units[..copied as usize])
    }

    fn set_line_count(&self, field: i32, kept: usize, over: usize) {
        let status = if field == CUSTOM_LINES {
            CUSTOM_LINES_STATUS
        } else {
            CLICK_LINES_STATUS
        };
        let cap = crate::speech_lines::MAX_LINES;
        let message = if over == 0 {
            format!("当前 {kept} 条（上限 {cap} 条）。")
        } else {
            format!(
                "当前 {} 条：保留前 {cap} 条，{over} 条不会保存。",
                kept + over
            )
        };
        unsafe { SetWindowTextW(self.item(status), window::wide(&message).as_ptr()) };
    }

    pub(super) fn pick_color(&self, color: u32) -> io::Result<Option<String>> {
        let swap = |rgb: u32| ((rgb & 0xff) << 16) | (rgb & 0xff00) | (rgb >> 16);
        let mut custom = [0xffffff; 16];
        let mut picker = CHOOSECOLORW {
            lStructSize: mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: self.hwnd,
            rgbResult: swap(color),
            lpCustColors: custom.as_mut_ptr(),
            Flags: CC_FULLOPEN | CC_RGBINIT,
            ..unsafe { mem::zeroed() }
        };
        if unsafe { ChooseColorW(&mut picker) } != 0 {
            return Ok(Some(format!("#{:06x}", swap(picker.rgbResult))));
        }
        let error = unsafe { CommDlgExtendedError() };
        if error != 0 {
            return Err(io::Error::other(format!("颜色选择器错误 {error:#x}")));
        }
        Ok(None)
    }

    pub(super) fn pick_asset(&self, field: i32) -> io::Result<Option<PathBuf>> {
        let mut file = vec![0u16; 32_768];
        let (description, filter) = if field == FONT_OPEN {
            (
                "字体",
                "字体（TTF、OTF、WOFF、WOFF2）\0*.ttf;*.otf;*.woff;*.woff2\0",
            )
        } else {
            (
                "图片",
                "图片（PNG、JPEG、WebP、GIF）\0*.png;*.jpg;*.jpeg;*.webp;*.gif\0",
            )
        };
        let filter = window::wide(filter);
        let mut dialog = OPENFILENAMEW {
            lStructSize: mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: self.hwnd,
            lpstrFilter: filter.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as u32,
            Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if unsafe { GetOpenFileNameW(&mut dialog) } != 0 {
            let length = file.iter().position(|&unit| unit == 0).unwrap();
            return Ok(Some(PathBuf::from(OsString::from_wide(&file[..length]))));
        }
        let error = unsafe { CommDlgExtendedError() };
        if error == 0 {
            Ok(None)
        } else {
            Err(io::Error::other(format!(
                "无法打开{description}选择器（{error:#x}）"
            )))
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

/// Saved scales below the slider minimum still use the 180 px character floor.
fn slider_value(id: i32, value: i32) -> i32 {
    if id == SCALE {
        value.clamp(SCALE_MIN, SCALE_MAX)
    } else {
        value
    }
}

fn layout_dpi(hwnd: HWND) -> u32 {
    let mut area = RECT::default();
    unsafe { GetClientRect(hwnd, &mut area) };
    ((area.right * 96 / WIDTH).min(area.bottom * 96 / HEIGHT)).max(1) as u32
}

fn material_labels(settings: &Settings) -> String {
    let avatar = if settings.avatar_path.is_some() {
        "已使用自定义图片"
    } else {
        "使用内置角色"
    };
    let background = if settings.speech_background_image.is_some() {
        "已使用背景图片"
    } else {
        "使用纯色背景"
    };
    let font = match &settings.speech_font_path {
        Some(_) if !settings.speech_font_name.trim().is_empty() => {
            format!("已导入 {}", settings.speech_font_name.trim())
        }
        Some(_) => "已导入字体".into(),
        None => "使用系统字体".into(),
    };
    format!("头像：{avatar}\n背景：{background}\n字体：{font}")
}

unsafe fn focus_tab(panel: HWND, previous: bool) {
    let previous = i32::from(previous);
    let focus = GetFocus();
    let mut next = if focus.is_null() || IsChild(panel, focus) == 0 {
        GetNextDlgTabItem(panel, ptr::null_mut(), previous)
    } else {
        GetNextDlgTabItem(panel, focus, previous)
    };
    if next.is_null() || next == panel || next == focus {
        next = GetNextDlgTabItem(panel, ptr::null_mut(), previous);
    }
    if !next.is_null() && next != panel && next != focus {
        SetFocus(next);
    }
}

#[derive(Default)]
struct Font(HFONT);

impl Drop for Font {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DeleteObject(self.0) };
        }
    }
}

fn new_font(dpi: u32, size: i32, weight: i32) -> io::Result<Font> {
    let mut face = crate::scene::system_font(crate::font::DEFAULT_FAMILY);
    face.lfHeight = -physical(size, dpi).max(1);
    face.lfWeight = weight;
    let font = unsafe { CreateFontIndirectW(&face) };
    if font.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(Font(font))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        slider_value, PRESS_COUNT_MAX, PRESS_SQUASH_COUNT, PRESS_WOBBLE_COUNT, SCALE, SCALE_MAX,
        SCALE_MIN, SLIDERS, SQUASH,
    };

    #[test]
    fn legacy_scale_values_display_at_the_new_slider_floor() {
        for percent in 15..SCALE_MIN {
            assert_eq!(slider_value(SCALE, percent), SCALE_MIN);
        }
        assert_eq!(slider_value(SCALE, 72), 72);
        assert_eq!(slider_value(SCALE, SCALE_MAX + 10), SCALE_MAX);
        assert_eq!(slider_value(SQUASH, 0), 0);
    }

    #[test]
    fn manual_press_count_sliders_reach_twenty() {
        for id in [PRESS_SQUASH_COUNT, PRESS_WOBBLE_COUNT] {
            let (_, _, min, max) = SLIDERS
                .into_iter()
                .find(|(slider, ..)| *slider == id)
                .expect("press count slider");
            assert_eq!(min, 1);
            assert_eq!(max, PRESS_COUNT_MAX);
        }
    }
}
