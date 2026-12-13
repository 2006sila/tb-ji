#[path = "panel_bindings.rs"]
pub(super) mod bindings;
#[path = "panel_chrome.rs"]
mod chrome;
#[path = "panel_combo_popup.rs"]
mod combo_popup;
#[path = "panel_drafts.rs"]
mod drafts;
#[path = "panel_gallery.rs"]
pub(super) mod gallery;
#[path = "panel_geometry.rs"]
mod geometry;
#[path = "panel_grid.rs"]
pub(super) mod grid;
#[path = "panel_pages.rs"]
mod pages;
#[path = "panel_preview.rs"]
pub(super) mod preview;
#[path = "panel_search_accessibility.rs"]
mod search_accessibility;
#[path = "panel_thumbnails.rs"]
mod thumbnails;

use std::{
    cell::{Cell, RefCell},
    io, mem, ptr,
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, InvalidateRect, RedrawWindow, HBRUSH, HFONT,
        RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_CENTER, SS_ENDELLIPSIS, SS_NOPREFIX, SS_OWNERDRAW, SS_RIGHT},
    },
    UI::{
        Controls::{
            Dialogs::{ChooseColorW, CommDlgExtendedError, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW},
            InitCommonControlsEx, CDDS_PREPAINT, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, EM_SETMARGINS,
            ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, MEASUREITEMSTRUCT, NMCUSTOMDRAW, NMHDR,
            NM_CUSTOMDRAW, ODT_BUTTON, ODT_COMBOBOX, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN,
            TBM_SETTHUMBLENGTH, TBS_FIXEDLENGTH, TBS_NOTICKS, TB_THUMBTRACK,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN,
            VK_SHIFT, VK_TAB,
        },
        Shell::SetWindowSubclass,
        WindowsAndMessaging::*,
    },
};

use crate::{
    config::{AvatarMode, Settings, PRESS_COUNT_MAX},
    focus,
    motion::{ActionOptions, Trigger},
    scene::physical,
    video::Frame,
    wander::{DURATIONS, MODES},
    window,
};
use chrome::{fill, PREVIEW_BG};
use preview::Preview;

pub const FIELD_CHANGED: u32 = WM_APP + 6;
pub const DRAFT_CHANGED: u32 = WM_APP + 90;
pub const CLOSE_REQUESTED: u32 = WM_APP + 7;
pub const LAYOUT_CHANGED: u32 = WM_APP + 8;
pub const BOUNDS_CHANGED: u32 = WM_APP + 9;
pub const FOCUS_ACTION: u32 = WM_APP + 10;
pub const PAGE_REQUESTED: u32 = WM_APP + 13;
const WIDTH: i32 = 960;
const HEIGHT: i32 = 580;
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_APPWINDOW | WS_EX_COMPOSITED;
const CLOSE: i32 = IDOK;
/// Close is refused while a file picker, media import, or profile job runs.
/// The heading explains why instead of opening a modal dialog.
const CLOSE_HINT: &str = "正在处理，完成后即可关闭";
pub const THEME: i32 = 531;
const TBM_GETPOS: u32 = WM_USER;
const CB_GETDROPPEDSTATE: u32 = 0x0157;
const EDIT_INSET_X: i32 = 5;
const EDIT_INSET_Y: i32 = 2;
const FIELD_HEIGHT: i32 = 22;
const COMBO_ROW_HEIGHT: i32 = 24;
const DROPDOWN_SELECTION: i32 = 2 * mem::size_of::<isize>() as i32;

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
pub const ACTION_IMPORT: i32 = 37;
pub const FOCUS_ENABLED: i32 = 40;
pub const FOCUS_NOTIFY: i32 = 41;
pub const FOCUS_MINUTES: i32 = 42;
pub const BREAK_MINUTES: i32 = 43;
pub const RECYCLE_ENABLED: i32 = 44;
pub const RECYCLE_DIRECT: i32 = 45;
const FOCUS_PRESET_STATUS: i32 = 47;
pub const FOCUS_SAVE_PRESET: i32 = 48;
pub const FOCUS_REMINDER: i32 = 49;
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
pub const FOCUS_REMINDER_MINUTES: i32 = 60;
pub const FOCUS_PRESET: i32 = 61;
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
pub const CLICK_MODE: i32 = 131;
pub const IDLE_INTERVAL: i32 = 133;
pub const AUTO_PAGE: i32 = 1100;
pub const AUTO_ENABLED: i32 = 1101;
pub const AUTO_INTERVAL: i32 = 1102;
pub const VIDEO_WALK: i32 = 1103;
pub const GROUP_FIRST: i32 = 1110;
pub const GROUP_LAST: i32 = GROUP_FIRST + 5;
pub const AUTO_PICK: i32 = 1120;
pub const AUTO_CATEGORY: i32 = 1121;
pub const AUTO_INCLUDE: i32 = 1122;
pub const AUTO_COOL: i32 = 1123;
const AUTO_STATUS: i32 = 1124;
const AUTO_BACK: i32 = 1125;
const AUTO_TITLE: i32 = 1126;
const AUTO_HELP: i32 = 1127;
pub const AUTO_GRID: i32 = 1128;
pub const AUTO_QUIET: i32 = 1130;
pub const AUTO_NORMAL: i32 = 1131;
pub const AUTO_LIVELY: i32 = 1132;
const COOL_SLIDER: (i32, &str, i32, i32) = (AUTO_COOL, "随机冷却", 0, 3600);
/// 拖拽与甩抛 sub-page. It opens from 互动行为 like the autonomy page instead
/// of taking a sidebar slot.
pub const THROW_PAGE: i32 = 1140;
pub const DRAG_ELASTIC: i32 = 1141;
pub const DRAG_THROW: i32 = 1142;
pub const THROW_GRAVITY: i32 = 1143;
pub const THROW_BOUNCE: i32 = 1144;
pub const IMPACT_FEEDBACK: i32 = 1145;
const THROW_BACK: i32 = 1146;
const THROW_NOTE: i32 = 1147;
pub const RANDOM_SLEEP: i32 = 1150;
pub const DREAM_TALK: i32 = 1151;
pub const AUTO_PERIOD: i32 = 1152;
pub const AUTO_FESTIVAL: i32 = 1153;
pub const IDLE_ACTIONS: i32 = 132;
pub const QUIET: i32 = 601;
pub const HOTKEY_FIELDS: [i32; 4] = [602, 603, 604, 605];
const HOTKEY_STATUS: i32 = 606;
pub const BACKUP_EXPORT: i32 = 607;
pub const BACKUP_RESTORE: i32 = 608;
pub const DIAGNOSTICS_EXPORT: i32 = 609;

pub const ACTION_PAGE: i32 = 500;
pub const ACTION_SELECT: i32 = 501;
const ACTION_SCROLL: i32 = 1707;
pub const ACTION_PREVIEW: i32 = 502;
pub const ACTION_APPLY: i32 = 503;
pub const ACTION_PACK_IN: i32 = 504;
pub const ACTION_PACK_OUT: i32 = 505;
pub const ACTION_REMOVE: i32 = 506;
pub const ACTION_BG: i32 = 507;
pub const ACTION_REFERENCE: i32 = 508;
pub const ACTION_PAGE_IMPORT: i32 = 509;
const ACTION_ID: i32 = 510;
const ACTION_LABEL: i32 = 511;
const ACTION_FOOT_X: i32 = 512;
const ACTION_FOOT_Y: i32 = 513;
const ACTION_SCALE: i32 = 514;
const ACTION_WEIGHT: i32 = 515;
pub(super) const ACTION_SPEED: i32 = 790;
const SPEED_SLIDER: (i32, &str, i32, i32) = (ACTION_SPEED, "播放倍速", 50, 200);
const ACTION_NO_MIRROR: i32 = 516;
pub(super) const ACTION_TRIGGER: i32 = 517;
pub(super) const ACTION_NEXT: i32 = 518;
pub(super) const ACTION_ENABLED: i32 = 519;
pub const ACTION_GROUP: i32 = 560;
pub const ACTION_SEAM: i32 = 561;
pub const ACTION_SEAM_PREV: i32 = 562;
pub const ACTION_SEAM_NEXT: i32 = 563;
pub const ACTION_QUERY: i32 = 580;
pub const ACTION_FILTER: i32 = 581;
pub const ACTION_FAVORITE: i32 = 582;
const ACTION_QUERY_LABEL: i32 = 583;

const ACTION_TRIGGERS: [(Trigger, &str); 7] = [
    (Trigger::ClickIdle, "点击＋空闲"),
    (Trigger::Manual, "手动"),
    (Trigger::Click, "点击"),
    (Trigger::Idle, "空闲"),
    (Trigger::SleepStart, "入睡"),
    (Trigger::SleepLoop, "睡眠循环"),
    (Trigger::SleepEnd, "醒来"),
];
pub(super) const ACTION_BACKGROUNDS: [(i32, &str); 3] = [
    (ACTION_BG, "棋盘格"),
    (pages::ACTION_BG_WHITE, "白底"),
    (pages::ACTION_BG_BLACK, "黑底"),
];
const ACTION_EDITS: [i32; 5] = [
    ACTION_LABEL,
    ACTION_FOOT_X,
    ACTION_FOOT_Y,
    ACTION_SCALE,
    ACTION_WEIGHT,
];
const ACTION_FIELDS: [i32; 12] = [
    ACTION_LABEL,
    ACTION_FOOT_X,
    ACTION_FOOT_Y,
    ACTION_SCALE,
    ACTION_WEIGHT,
    ACTION_TRIGGER,
    ACTION_NEXT,
    ACTION_NO_MIRROR,
    ACTION_PREVIEW,
    ACTION_APPLY,
    ACTION_GROUP,
    ACTION_SEAM,
];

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
const OTHER_COMBOS: [(i32, &str); 9] = [
    (AUTO_PERIOD, "自动时段"),
    (AUTO_FESTIVAL, "限定节日"),
    (AUTO_PICK, "选择动作"),
    (AUTO_CATEGORY, "内容分类"),
    (CLICK_MODE, "点击角色时"),
    (PROXIMITY_MODE, "反应方式"),
    (PRESS_MODE, "按压模式"),
    (SPEECH_FONT, "系统字体"),
    (FOCUS_PRESET, "常用预设"),
];

const MEDIA_BUTTONS: [(i32, &str); 7] = [
    (AVATAR_OPEN, "导入头像"),
    (AVATAR_RESET, "恢复默认角色"),
    (BACKGROUND_OPEN, "导入气泡背景"),
    (BACKGROUND_RESET, "清除气泡背景"),
    (FONT_OPEN, "导入气泡字体"),
    (FONT_RESET, "恢复默认字体"),
    (ACTION_IMPORT, "导入动作视频"),
];

const CHECKBOXES: [(i32, &str); 38] = [
    (RANDOM_SLEEP, "随机选择睡眠套组"),
    (DREAM_TALK, "睡着后说梦话"),
    (AUTO_ENABLED, "使用电脑时也自主活动"),
    (VIDEO_WALK, "跟随踏步视频"),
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
    (FOCUS_REMINDER, "结束前轻提醒"),
    (RECYCLE_ENABLED, "启用拖入文件回收"),
    (RECYCLE_DIRECT, "直接放入回收站"),
    (FOLLOW, "逗猫棒模式"),
    (PEEK, "自动贴边半隐藏"),
    (PROXIMITY, "鼠标靠近反应"),
    (IDLE_ENABLED, "启用空闲状态与自动睡眠"),
    (IDLE_ACTIONS, "空闲随机动作"),
    (IDLE_SNAP, "睡眠时自动贴边"),
    (IDLE_WAKE, "系统输入自动唤醒"),
    (PRESS_HOLD, "按住保持压扁"),
    (PRESS_RANDOM, "随机模式"),
    (PRESS_RANDOM_COUNT, "随机次数"),
    (RETURN_EDGE, "拖动后回贴原边"),
    (SPEECH_SIZE_LOCK, "锁定气泡尺寸"),
    (SPEECH_FOLLOW, "对话框跟随角色"),
    (SPEECH_POSITION_LOCK, "锁定对话框位置"),
    (DRAG_ELASTIC, "拖动时弹性跟随"),
    (DRAG_THROW, "松手甩出角色"),
    (THROW_GRAVITY, "重力下坠"),
    (THROW_BOUNCE, "落地反弹"),
    (IMPACT_FEEDBACK, "撞击反馈"),
];
const SCALE_MIN: i32 = 30;
const SCALE_MAX: i32 = 140;
const SLIDERS: [(i32, &str, i32, i32); 32] = [
    (AUTO_INTERVAL, "自主活动间隔", 15, 600),
    (GROUP_FIRST, "日常", 0, 100),
    (GROUP_FIRST + 1, "玩耍", 0, 100),
    (GROUP_FIRST + 2, "饮食", 0, 100),
    (GROUP_FIRST + 3, "心情", 0, 100),
    (GROUP_FIRST + 4, "工作", 0, 100),
    (GROUP_LAST, "季节", 0, 100),
    (IDLE_INTERVAL, "再次播放间隔", 30, 600),
    (SCALE, "角色大小", SCALE_MIN, SCALE_MAX),
    (SQUASH, "Q 弹强度", 0, 100),
    (OPACITY, "气泡不透明度", 35, 100),
    (FOCUS_MINUTES, "专注时长", 5, 180),
    (BREAK_MINUTES, "休息时长", 1, 60),
    (FOCUS_REMINDER_MINUTES, "提前提醒", 1, 15),
    (FOLLOW_INTERVAL, "逗猫棒刷新间隔", 1, 100),
    (PEEK_VISIBLE, "露出宽度", 24, 180),
    (PEEK_TRIGGER, "恢复距离", 8, 240),
    (PROXIMITY_RADIUS, "反应距离", 60, 480),
    (PROXIMITY_AMPLITUDE, "反应幅度", 0, 500),
    (IDLE_DELAY, "无操作多久后进入空闲", 30, 1800),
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

fn show_cooldown(hwnd: HWND, value: isize) {
    let label = if value == 0 {
        "关闭".into()
    } else {
        format!("{value} 秒")
    };
    unsafe {
        SetWindowTextW(
            GetDlgItem(hwnd, AUTO_COOL + 200),
            window::wide(&label).as_ptr(),
        );
    }
}

fn speed_label(hwnd: HWND, value: isize) {
    let text = format!("{:.2}×", value as f64 / 100.);
    unsafe {
        SetWindowTextW(
            GetDlgItem(hwnd, ACTION_SPEED + 200),
            window::wide(&text).as_ptr(),
        );
    }
}

fn action_page(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, 0) == ACTION_PAGE as isize }
}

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
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                chrome::control_color(hwnd, wparam as _, lparam as HWND, message) as isize
            }
            WM_MEASUREITEM => {
                let item = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                item.itemHeight = physical(24, layout_dpi(hwnd)) as u32;
                1
            }
            WM_NOTIFY if (*(lparam as *const NMHDR)).code == NM_CUSTOMDRAW => {
                let draw = &*(lparam as *const NMCUSTOMDRAW);
                if draw.dwDrawStage == CDDS_PREPAINT && chrome::is_slider(draw.hdr.idFrom as i32) {
                    chrome::slider(hwnd, draw.hdr.hwndFrom, draw.hdc);
                    CDRF_SKIPDEFAULT as LRESULT
                } else {
                    0
                }
            }
            WM_DRAWITEM => {
                let draw = &*(lparam as *const DRAWITEMSTRUCT);
                let id = draw.CtlID as i32;
                if id == pages::PREVIEW {
                    let state =
                        GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA) as *const RefCell<Preview>;
                    if let Some(state) = state.as_ref() {
                        let list = GetDlgItem(hwnd, ACTION_SELECT);
                        let thumbnails =
                            GetWindowLongPtrW(list, GWLP_USERDATA) as *const thumbnails::Thumbnails;
                        state.borrow().paint(draw, hwnd, thumbnails.as_ref());
                    } else {
                        fill(draw.hDC, &draw.rcItem, PREVIEW_BG);
                    }
                    1
                } else if (gallery::FIRST..gallery::END).contains(&id)
                    && gallery::draw(
                        hwnd,
                        draw,
                        (GetWindowLongPtrW(GetDlgItem(hwnd, ACTION_SELECT), GWLP_USERDATA)
                            as *const thumbnails::Thumbnails)
                            .as_ref(),
                    )
                {
                    1
                } else if id == ACTION_SELECT {
                    let thumbnails = GetWindowLongPtrW(draw.hwndItem, GWLP_USERDATA)
                        as *const thumbnails::Thumbnails;
                    chrome::action_item(hwnd, draw, thumbnails.as_ref());
                    1
                } else if id == pages::ACTION_PROGRESS {
                    chrome::action_progress(hwnd, draw);
                    1
                } else if id == ACTION_ID {
                    chrome::action_badge(hwnd, draw);
                    1
                } else if draw.CtlType == ODT_COMBOBOX {
                    chrome::combo(hwnd, draw);
                    1
                } else if draw.CtlType == ODT_BUTTON {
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
                let id = GetDlgCtrlID(control);
                let value = SendMessageW(control, TBM_GETPOS, 0, 0);
                if id == ACTION_SPEED {
                    speed_label(hwnd, value);
                }
                if id == AUTO_COOL {
                    show_cooldown(hwnd, value);
                    if wparam & 0xffff == TB_THUMBTRACK as usize {
                        return 0;
                    }
                }
                PostMessageW(owner, FIELD_CHANGED, id as usize, value);
                0
            }
            WM_COMMAND
                if wparam >> 16 == EN_CHANGE as usize
                    && ACTION_EDITS.contains(&((wparam & 0xffff) as i32)) =>
            {
                PostMessageW(owner, DRAFT_CHANGED, hwnd as usize, 0);
                0
            }
            WM_COMMAND
                if wparam >> 16 == EN_CHANGE as usize
                    && matches!(
                        (wparam & 0xffff) as i32,
                        CUSTOM_LINES | CLICK_LINES | ACTION_QUERY
                    ) =>
            {
                PostMessageW(owner, FIELD_CHANGED, wparam & 0xffff, 0);
                0
            }
            WM_COMMAND
                if wparam & 0xffff == ACTION_SELECT as usize
                    && wparam >> 16 == LBN_SELCHANGE as usize =>
            {
                PostMessageW(owner, FIELD_CHANGED, ACTION_SELECT as usize, 0);
                0
            }
            WM_COMMAND if wparam >> 16 == CBN_DROPDOWN as usize => {
                let combo = lparam as HWND;
                // Offset by two to represent both no selection (-1) and no open list (0).
                let choice = SendMessageW(combo, CB_GETCURSEL, 0, 0);
                SetWindowLongPtrW(hwnd, DROPDOWN_SELECTION, choice + 2);
                combo_popup::style(combo);
                InvalidateRect(combo, ptr::null(), 0);
                0
            }
            WM_COMMAND if wparam >> 16 == CBN_SELENDCANCEL as usize => {
                let original = GetWindowLongPtrW(hwnd, DROPDOWN_SELECTION);
                SetWindowLongPtrW(hwnd, DROPDOWN_SELECTION, -original.abs());
                0
            }
            WM_COMMAND if wparam >> 16 == CBN_CLOSEUP as usize => {
                let combo = lparam as HWND;
                let original = SetWindowLongPtrW(hwnd, DROPDOWN_SELECTION, 0);
                let choice = SendMessageW(combo, CB_GETCURSEL, 0, 0);
                let id = wparam & 0xffff;
                if original < 0 {
                    SendMessageW(combo, CB_SETCURSEL, (-original - 2) as usize, 0);
                } else if original != 0 && original != choice + 2 && choice != CB_ERR as isize {
                    PostMessageW(owner, FIELD_CHANGED, id, choice);
                }
                InvalidateRect(combo, ptr::null(), 0);
                0
            }
            WM_COMMAND if wparam >> 16 == CBN_SELCHANGE as usize => {
                let id = (wparam & 0xffff) as i32;
                let choice = SendMessageW(lparam as HWND, CB_GETCURSEL, 0, 0);
                if GetWindowLongPtrW(hwnd, DROPDOWN_SELECTION) == 0 && choice != CB_ERR as isize {
                    PostMessageW(owner, FIELD_CHANGED, id as usize, choice);
                }
                0
            }
            WM_COMMAND if wparam >> 16 == BN_CLICKED as usize => {
                let id = (wparam & 0xffff) as i32;
                if id == CLOSE || id == IDCANCEL {
                    PostMessageW(owner, CLOSE_REQUESTED, hwnd as usize, 0);
                } else if id == pages::ADVANCED {
                    let expanded = GetWindowLongPtrW(lparam as HWND, GWLP_USERDATA) == 0;
                    SetWindowLongPtrW(lparam as HWND, GWLP_USERDATA, expanded as isize);
                    SetWindowTextW(
                        lparam as HWND,
                        window::wide(if expanded {
                            "返回播放规则"
                        } else {
                            "画面与脚点  ›"
                        })
                        .as_ptr(),
                    );
                    pages::show(hwnd, ACTION_PAGE);
                    RedrawWindow(
                        hwnd,
                        ptr::null(),
                        ptr::null_mut(),
                        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                    );
                } else if id == ACTION_NO_MIRROR {
                    PostMessageW(owner, DRAFT_CHANGED, hwnd as usize, 0);
                } else if pages::NAV.contains(&id)
                    || pages::view(id).is_some()
                    || matches!(
                        id,
                        pages::ACTION_BACK
                            | grid::CHOOSE_CLICK
                            | grid::CHOOSE_IDLE
                            | AUTO_PAGE
                            | AUTO_GRID
                            | AUTO_BACK
                            | bindings::PAGE
                            | bindings::BACK
                            | THROW_PAGE
                            | THROW_BACK
                    )
                {
                    let target = match id {
                        pages::ACTION_BACK => {
                            GetWindowLongPtrW(lparam as HWND, GWLP_USERDATA) as i32
                        }
                        AUTO_BACK | THROW_BACK => grid::INTERACT,
                        AUTO_GRID => AUTO_PAGE,
                        bindings::BACK => pages::NAV_FIRST + 8,
                        _ => pages::view(id).unwrap_or(id),
                    };
                    PostMessageW(owner, PAGE_REQUESTED, hwnd as usize, target as isize);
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

fn combo_fields() -> impl Iterator<Item = i32> {
    WANDER_COMBOS
        .iter()
        .chain(OTHER_COMBOS.iter())
        .map(|(id, _)| *id)
        .chain(bindings::AMBIENT..bindings::END)
        .chain([ACTION_TRIGGER, ACTION_NEXT, ACTION_FILTER])
        .chain(HOTKEY_FIELDS)
}

/// The catalog values an action-library row was built from.
struct ActionRow {
    label: String,
    imported: bool,
    segments: usize,
    trigger: Trigger,
    disabled: bool,
}

/// Raw, not-yet-applied editor values for one action. Text fields keep the
/// user's exact input, including empty and invalid numbers.
#[derive(Clone)]
struct ActionDraft {
    label: String,
    foot_x: String,
    foot_y: String,
    scale: String,
    weight: String,
    speed_percent: u16,
    trigger: Option<usize>,
    no_mirror: bool,
    successor: Option<String>,
}

pub struct Panel {
    pub hwnd: HWND,
    pub(super) preview: Box<RefCell<Preview>>,
    action_busy: Cell<bool>,
    grid_offset: Cell<usize>,
    grid_search: RefCell<(String, usize)>,
    gallery_offset: Cell<usize>,
    gallery_search: RefCell<(String, usize)>,
    batch_selection: RefCell<Vec<usize>>,
    action_rows: RefCell<Vec<ActionRow>>,
    thumbnails: Box<thumbnails::Thumbnails>,
    action_imported: Cell<(bool, bool)>,
    action_editable: Cell<bool>,
    action_successors: RefCell<Vec<Option<String>>>,
    action_drafts: RefCell<Vec<(String, ActionDraft)>>,
    pub(crate) paused_lines: [std::collections::BTreeMap<String, String>; 2],
    action_clips: RefCell<Vec<usize>>,
    preview_playing: Cell<bool>,
    preview_seconds: Cell<u64>,
    preview_modes: Cell<(bool, bool)>,
    fonts: RefCell<[Font; 6]>,
    layout_shape: Cell<Option<(u32, i32, i32, bool, i32)>>,
    focus_display: Cell<Option<(focus::Phase, bool, u64)>>,
    close_hint_previous: RefCell<Option<String>>,
    _rounded_paint: chrome::RoundedPaint,
}

impl Panel {
    /// Explains why the settings window stayed open while a picker, import, or
    /// profile job is still running. The page heading doubles as a status line,
    /// so closing stays guarded without a blocking dialog.
    pub(super) fn show_close_blocked(&self) {
        let current = self.text(pages::HEADING);
        {
            let mut previous = self.close_hint_previous.borrow_mut();
            if current != CLOSE_HINT {
                *previous = Some(current);
            }
        }
        unsafe {
            SetWindowTextW(self.item(pages::HEADING), window::wide(CLOSE_HINT).as_ptr());
        }
    }

    /// Restores the page heading once the blocking work has finished. A page
    /// switch has already replaced the heading, so only undo our own hint.
    pub(super) fn clear_close_blocked(&self) {
        let Some(previous) = self.close_hint_previous.borrow_mut().take() else {
            return;
        };
        if self.text(pages::HEADING) == CLOSE_HINT {
            unsafe {
                SetWindowTextW(self.item(pages::HEADING), window::wide(&previous).as_ptr());
            }
        }
    }

    pub(super) fn set_profile_busy(&self, busy: bool) {
        for id in [BACKUP_EXPORT, BACKUP_RESTORE] {
            unsafe { EnableWindow(self.item(id), i32::from(!busy)) };
        }
    }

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
            cbWndExtra: chrome::EXTRA,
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
        let thumbnails = Box::new(
            thumbnails::Thumbnails::new().map_err(|error| io::Error::other(error.to_string()))?,
        );
        let rounded_paint = chrome::RoundedPaint::start()?;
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
        chrome::round_window(hwnd);
        let panel = Self {
            hwnd,
            preview: Box::default(),
            thumbnails,
            action_busy: Cell::default(),
            grid_offset: Cell::default(),
            grid_search: RefCell::default(),
            gallery_offset: Cell::default(),
            gallery_search: RefCell::default(),
            batch_selection: RefCell::default(),
            action_rows: RefCell::default(),
            action_clips: RefCell::default(),
            action_imported: Cell::default(),
            action_editable: Cell::default(),
            action_successors: RefCell::default(),
            action_drafts: RefCell::default(),
            paused_lines: Default::default(),
            preview_playing: Cell::default(),
            preview_seconds: Cell::default(),
            preview_modes: Cell::default(),
            fonts: RefCell::default(),
            layout_shape: Cell::default(),
            _rounded_paint: rounded_paint,
            focus_display: Cell::default(),
            close_hint_previous: RefCell::default(),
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
            let style = match id {
                pages::ACTION_PREVIEW_NAME => SS_RIGHT | SS_ENDELLIPSIS,
                pages::ACTION_FOOTER => SS_RIGHT,
                _ => SS_NOPREFIX,
            };
            panel.control(instance, "STATIC", title, id, style)?;
        }
        for (id, title) in pages::NAV_GROUPS {
            panel.control(instance, "STATIC", title, id, 0)?;
        }
        panel.control(instance, "STATIC", "", FOCUS_STATUS, 0)?;
        for id in FOCUS_BUTTONS {
            panel.control(instance, "BUTTON", "", id, WS_TABSTOP)?;
        }
        panel.control(
            instance,
            "BUTTON",
            "保存当前时长",
            FOCUS_SAVE_PRESET,
            WS_TABSTOP,
        )?;
        panel.control(instance, "STATIC", "", FOCUS_PRESET_STATUS, SS_NOPREFIX)?;
        panel.control(instance, "STATIC", "", SYSTEM_STATUS, 0)?;
        panel.control(
            instance,
            "BUTTON",
            "登录 Windows 时启动",
            LAUNCH_AT_LOGIN,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        panel.control(
            instance,
            "BUTTON",
            "静默模式",
            QUIET,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        for (id, title) in [
            (BACKUP_EXPORT, "备份配置"),
            (BACKUP_RESTORE, "恢复配置"),
            (DIAGNOSTICS_EXPORT, "导出诊断"),
        ] {
            panel.control(instance, "BUTTON", title, id, WS_TABSTOP)?;
        }
        panel.control(instance, "STATIC", "", HOTKEY_STATUS, SS_NOPREFIX)?;
        for (id, title) in HOTKEY_FIELDS.into_iter().zip(crate::hotkeys::LABELS) {
            panel.control(instance, "STATIC", title, id + 100, SS_NOPREFIX)?;
            let combo = panel.control(
                instance,
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP
                    | CBS_DROPDOWNLIST as u32
                    | CBS_OWNERDRAWFIXED as u32
                    | CBS_HASSTRINGS as u32
                    | WS_VSCROLL,
            )?;
            add_combo_text(combo, "停用");
            for key in 1..=11 {
                add_combo_text(combo, &format!("Ctrl + Alt + F{key}"));
            }
        }
        let view = panel.control(instance, "STATIC", "", pages::PREVIEW, SS_OWNERDRAW)?;
        unsafe {
            SetWindowLongPtrW(
                view,
                GWLP_USERDATA,
                (&*panel.preview as *const RefCell<Preview>) as isize,
            );
        }
        panel.control(instance, "STATIC", "", pages::MATERIALS, 0)?;
        for (id, label, min, max) in SLIDERS
            .into_iter()
            .chain(WANDER_SLIDERS)
            .chain([SPEED_SLIDER, COOL_SLIDER])
        {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            panel.control(instance, "STATIC", "", id + 200, SS_RIGHT)?;
            let slider = panel.control(
                instance,
                "msctls_trackbar32",
                "",
                id,
                WS_TABSTOP | TBS_NOTICKS | TBS_FIXEDLENGTH,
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
        panel.control(instance, "STATIC", "", MEDIA_STATUS, SS_NOPREFIX)?;
        for (id, label) in WANDER_COMBOS
            .into_iter()
            .chain(OTHER_COMBOS)
            .chain(bindings::combos())
        {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            let combo = panel.control(
                instance,
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP
                    | CBS_DROPDOWNLIST as u32
                    | CBS_OWNERDRAWFIXED as u32
                    | CBS_HASSTRINGS as u32
                    | WS_VSCROLL,
            )?;
            let add = |label: &str| add_combo_text(combo, label);
            match id {
                AUTO_PICK => (),
                _ if (bindings::AMBIENT..bindings::END).contains(&id) => (),
                AUTO_PERIOD => crate::motion::Period::ALL
                    .iter()
                    .for_each(|p| add(p.label())),
                AUTO_FESTIVAL => crate::motion::Festival::ALL
                    .iter()
                    .for_each(|f| add(f.label())),
                AUTO_CATEGORY => crate::motion::Category::ALL
                    .iter()
                    .for_each(|c| add(c.label())),
                CLICK_MODE => ["随机动作", "按压效果", "随机混合", "关闭动画", "动作＋按压"]
                    .into_iter()
                    .for_each(add),
                PRESS_MODE => ["Q 弹", "不倒翁", "组合", "关闭按压动画"]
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
                FOCUS_PRESET => {}
                _ => unreachable!(),
            }
        }
        panel.create_action_controls(instance)?;
        panel.create_grid(instance)?;
        panel.create_gallery(instance)?;
        for (id, label) in [
            (bindings::PAGE, "动作联动"),
            (bindings::BACK, "返回台词"),
            (AUTO_PAGE, "自主活动与分类"),
            (AUTO_GRID, "分类与冷却"),
            (AUTO_BACK, "返回互动行为"),
            (AUTO_QUIET, "安静"),
            (AUTO_NORMAL, "日常"),
            (AUTO_LIVELY, "活泼"),
            (THROW_PAGE, "拖拽与甩抛"),
            (THROW_BACK, "返回互动行为"),
        ] {
            panel.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        panel.control(
            instance,
            "STATIC",
            "拖动角色时弹性跟随；松手后可把角色甩出去，并受重力下坠、落地反弹。\n\n\
             重力、反弹与撞击反馈只在「松手甩出角色」开启时可用。",
            THROW_NOTE,
            SS_NOPREFIX,
        )?;
        panel.control(
            instance,
            "BUTTON",
            "参与自主活动",
            AUTO_INCLUDE,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        for (id, label) in [
            (AUTO_STATUS, ""),
            (bindings::TITLE,"台词动作"),
            (bindings::EVENTS_TITLE,"事件动作"),
            (bindings::HELP,"先选台词，再选她说这句话时的动作。相同台词共用一个绑定。\n\n点击动作遵循「互动行为」中的点击模式。睡眠或播放其他动作时跳过联动。"),
            (AUTO_TITLE, "自主活动 · 分类权重"),
            (
                AUTO_HELP,
                "权重越大越常出现，0 表示不自动抽取。只计算有可用动作的分类。",
            ),
        ] {
            panel.control(instance, "STATIC", label, id, SS_NOPREFIX)?;
        }
        panel.control(
            instance,
            "BUTTON",
            "保存并关闭",
            CLOSE,
            WS_TABSTOP | BS_OWNERDRAW as u32,
        )?;
        panel.control(instance, "BUTTON", "", THEME, WS_TABSTOP)?;
        panel.set_theme(settings.settings_studio)?;
        panel.refresh(settings, allow_size);
        panel.populate_focus_presets(settings, "");
        panel.set_line_count(CUSTOM_LINES, settings.custom_lines.len(), 0);
        panel.set_line_count(CLICK_LINES, settings.press_squash_lines.len(), 0);
        pages::show(hwnd, pages::APPEARANCE_PAGE);
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(panel.item(pages::APPEARANCE_PAGE));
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
        let style = if class == "BUTTON" && style & BS_TYPEMASK as u32 == BS_PUSHBUTTON as u32 {
            style | BS_OWNERDRAW as u32
        } else {
            style
        };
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
        let combo = class == "COMBOBOX";
        let kind = style & BS_TYPEMASK as u32;
        let check = class == "BUTTON"
            && [BS_AUTOCHECKBOX as u32, BS_AUTORADIOBUTTON as u32].contains(&kind);
        if combo || class == "BUTTON" || class == "msctls_trackbar32" {
            if unsafe {
                SetWindowSubclass(
                    hwnd,
                    Some(chrome::control_proc),
                    id as usize,
                    if combo {
                        1
                    } else if check {
                        0
                    } else {
                        2
                    },
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        } else if chrome::is_editor(id)
            && unsafe { SetWindowSubclass(hwnd, Some(chrome::edit_proc), id as usize, 0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(hwnd)
    }

    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id) }
    }

    fn create_action_controls(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<()> {
        let combo_style = WS_TABSTOP
            | CBS_DROPDOWNLIST as u32
            | CBS_OWNERDRAWFIXED as u32
            | CBS_HASSTRINGS as u32
            | WS_VSCROLL;
        let list = self.control(
            instance,
            "LISTBOX",
            "动作库",
            ACTION_SELECT,
            WS_TABSTOP
                | LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | LBS_NOINTEGRALHEIGHT as u32,
        )?;
        let scroll = self.control(
            instance,
            "STATIC",
            "",
            ACTION_SCROLL,
            windows_sys::Win32::System::SystemServices::SS_NOTIFY,
        )?;
        unsafe {
            if SetWindowSubclass(
                list,
                Some(chrome::list_proc),
                ACTION_SELECT as usize,
                scroll as usize,
            ) == 0
                || SetWindowSubclass(
                    scroll,
                    Some(chrome::scroll_proc),
                    ACTION_SCROLL as usize,
                    list as usize,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            SetWindowLongPtrW(
                list,
                GWLP_USERDATA,
                (&*self.thumbnails as *const _) as isize,
            );
        }
        self.control(instance, "STATIC", "", ACTION_ID, SS_OWNERDRAW)?;
        self.control(instance, "STATIC", "", pages::ACTION_PROGRESS, SS_OWNERDRAW)?;
        self.control(instance, "STATIC", "0:00", pages::ACTION_TIME, SS_RIGHT)?;
        for id in ACTION_EDITS {
            let numeric = matches!(
                id,
                ACTION_FOOT_X | ACTION_FOOT_Y | ACTION_SCALE | ACTION_WEIGHT
            );
            let style = if numeric { ES_NUMBER as u32 } else { 0 };
            self.control(
                instance,
                "EDIT",
                "",
                id,
                WS_TABSTOP | ES_AUTOHSCROLL as u32 | style,
            )?;
        }
        let trigger = self.control(instance, "COMBOBOX", "", ACTION_TRIGGER, combo_style)?;
        for (_, label) in ACTION_TRIGGERS {
            add_combo_text(trigger, label);
        }
        self.control(instance, "COMBOBOX", "", ACTION_NEXT, combo_style)?;
        self.control(
            instance,
            "STATIC",
            search_accessibility::NAME,
            ACTION_QUERY_LABEL,
            SS_NOPREFIX,
        )?;
        self.control(
            instance,
            "EDIT",
            "",
            ACTION_QUERY,
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
        )?;
        let filter = self.control(instance, "COMBOBOX", "", ACTION_FILTER, combo_style)?;
        for filter_type in crate::action_library::FILTERS {
            add_combo_text(filter, filter_type.label());
        }
        unsafe { SendMessageW(filter, CB_SETCURSEL, 0, 0) };
        self.control(
            instance,
            "BUTTON",
            "禁止镜像",
            ACTION_NO_MIRROR,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        self.control(
            instance,
            "BUTTON",
            "启用此动作",
            ACTION_ENABLED,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        for (id, label) in [
            (ACTION_PREVIEW, "试播"),
            (ACTION_APPLY, "应用修改"),
            (ACTION_REMOVE, "移除动作"),
            (ACTION_PAGE_IMPORT, "导入视频"),
            (ACTION_PACK_IN, "导入动作包"),
            (ACTION_PACK_OUT, "导出动作包"),
            (ACTION_GROUP, "整组预览"),
            (ACTION_SEAM, "接缝对比"),
            (ACTION_SEAM_PREV, "上一帧"),
            (ACTION_SEAM_NEXT, "下一帧"),
            (ACTION_FAVORITE, "收藏"),
        ] {
            self.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (id, label) in ACTION_BACKGROUNDS {
            let style = BS_AUTORADIOBUTTON as u32
                | if id == ACTION_BG {
                    WS_GROUP | WS_TABSTOP
                } else {
                    0
                };
            let button = self.control(instance, "BUTTON", label, id, style)?;
            if id == ACTION_BG {
                unsafe { SendMessageW(button, BM_SETCHECK, 1, 0) };
            }
        }
        self.control(
            instance,
            "BUTTON",
            "待机参考",
            ACTION_REFERENCE,
            WS_GROUP | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        self.action_busy(false);
        Ok(())
    }

    pub(super) fn action_query(&self) -> String {
        self.text(ACTION_QUERY)
    }

    fn search_changed(&self, previous: &RefCell<(String, usize)>) -> bool {
        let search = (
            self.action_query(),
            self.combo_index(ACTION_FILTER).unwrap(),
        );
        let mut saved = previous.borrow_mut();
        let changed = *saved != search;
        *saved = search;
        changed
    }

    pub(super) fn action_filter(&self) -> crate::action_library::Filter {
        crate::action_library::Filter::from_index(self.combo_index(ACTION_FILTER).unwrap_or(0))
    }

    pub(super) fn set_library_clips(&self, clips: Vec<usize>) {
        let mut old = self.action_clips.borrow_mut();
        if *old != clips {
            *old = clips;
            unsafe { InvalidateRect(self.item(ACTION_SELECT), ptr::null(), 0) };
        }
    }

    pub(super) fn action_clip(&self, row: usize) -> Option<usize> {
        self.action_clips.borrow().get(row).copied()
    }

    pub(super) fn set_action_favorite(&self, favorite: bool) {
        let label = if favorite { "取消收藏" } else { "收藏" };
        let button = self.item(ACTION_FAVORITE);
        unsafe {
            SetWindowTextW(button, window::wide(label).as_ptr());
            InvalidateRect(button, ptr::null(), 0);
        }
    }

    pub(super) fn schedule_thumbnails(&self, worker: &crate::video::Worker) {
        let gallery = self.current_page() == gallery::PAGE;
        if !(gallery || self.showing_actions()) || unsafe { IsIconic(self.hwnd) } != 0 {
            return;
        }
        let list = self.item(ACTION_SELECT);
        let range = if gallery {
            self.gallery_range()
        } else {
            unsafe {
                let count = SendMessageW(list, LB_GETCOUNT, 0, 0).max(0) as usize;
                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
                let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as u32;
                let mut rc = RECT::default();
                GetClientRect(list, &mut rc);
                top..count.min(top + (rc.bottom.max(0) as u32).div_ceil(height) as usize)
            }
        };
        for path in self.thumbnails.visible_requests(range, gallery) {
            if !worker.thumbnail(path.clone()) {
                eprintln!("缩略图解码线程已停止");
                self.thumbnails.mark_failed(&path);
            }
        }
    }

    pub(super) fn store_library_thumbnail(
        &self,
        path: &std::path::Path,
        result: Result<crate::video::ClipThumbnail, String>,
    ) {
        match result {
            Ok(thumb)
                if self.thumbnails.store(
                    path,
                    thumb.frame.canvas,
                    &thumb.frame.pixels,
                    thumb.size,
                    thumb.duration,
                ) =>
            {
                if self.current_page() == gallery::PAGE {
                    for id in gallery::FIRST..gallery::STATUS {
                        unsafe { InvalidateRect(self.item(id), ptr::null(), 0) };
                    }
                } else {
                    unsafe { InvalidateRect(self.item(ACTION_SELECT), ptr::null(), 0) };
                }
            }
            Ok(_) => self.thumbnails.mark_failed(path),
            Err(error) => {
                eprintln!("无法解码动作缩略图：{error}");
                self.thumbnails.mark_failed(path);
            }
        }
    }

    pub(super) fn set_action_details(&self, action: Option<&crate::motion::Action>) {
        let details = action.map(|action| {
            let path = &action.source.path;
            let duration = self.thumbnails.duration(path);
            let speed = self.action_speed();
            if let Some(original) = duration.filter(|_| speed != 100) {
                return crate::action_library::format_duration(crate::motion::playback_duration(
                    original, speed,
                ));
            }
            crate::action_library::format_clip(
                self.thumbnails.size(path).unwrap_or(action.source.canvas),
                duration,
            )
        });
        unsafe {
            SetWindowTextW(
                self.item(pages::ACTION_PREVIEW_NAME),
                window::wide(details.as_deref().unwrap_or("")).as_ptr(),
            );
        }
    }

    pub(super) fn action_editor_id(&self) -> String {
        self.text(ACTION_ID)
    }

    pub fn action_index(&self) -> Option<usize> {
        usize::try_from(unsafe { SendMessageW(self.item(ACTION_SELECT), LB_GETCURSEL, 0, 0) }).ok()
    }

    pub fn refresh_actions(
        &self,
        actions: &[(&crate::motion::Action, usize)],
        selected: Option<usize>,
        preserve_editor: bool,
        has_imported: bool,
    ) {
        let list = self.item(ACTION_SELECT);
        self.thumbnails.sync_actions(actions);
        self.sync_action_rows(list, actions, selected);
        let action = selected.map(|index| actions[index].0);
        self.show_action(action, has_imported, preserve_editor);
    }

    /// Moves the action selection and reloads the editor's target without
    /// touching the list rows or their scroll position.
    pub(super) fn select_action(
        &self,
        action: Option<&crate::motion::Action>,
        selected: Option<usize>,
        preserve_editor: bool,
    ) {
        select_action_row(self.item(ACTION_SELECT), selected);
        let (_, has_imported) = self.action_imported.get();
        self.show_action(action, has_imported, preserve_editor);
    }

    fn show_action(
        &self,
        action: Option<&crate::motion::Action>,
        has_imported: bool,
        preserve_editor: bool,
    ) {
        self.preview
            .borrow_mut()
            .set_poster(action.and_then(thumbnails::bundled_of));
        self.action_imported
            .set((action.is_some_and(|action| action.imported), has_imported));
        self.action_editable
            .set(action.is_some_and(crate::motion::Action::editable));
        self.set_action_enabled(action.is_some_and(crate::motion::Action::enabled));
        let id = action.map(|action| action.id.as_str());
        let current_id = self.text(ACTION_ID);
        let same_target = id.is_some_and(|id| current_id == id);
        if preserve_editor && same_target {
            self.action_busy(self.action_busy.get());
            return;
        }
        if !current_id.is_empty() && !same_target {
            self.capture_action_draft(&current_id);
        }
        if same_target {
            if let Some(id) = id {
                self.action_drafts
                    .borrow_mut()
                    .retain(|(draft_id, _)| draft_id.as_str() != id);
            }
        }
        let draft = id.and_then(|id| self.action_draft(id));
        if let (Some(id), Some(draft)) = (id, draft) {
            unsafe { SetWindowTextW(self.item(ACTION_ID), window::wide(id).as_ptr()) };
            self.restore_action_draft(&draft);
            self.action_busy(self.action_busy.get());
            return;
        }
        let options = action.map(|action| &action.options);
        let label = action.and_then(|action| {
            if action.imported {
                action.options.label.as_deref()
            } else {
                Some(action.label.as_str())
            }
        });
        let foot = options.and_then(|options| options.foot);
        let scale = options.map(|options| options.scale.to_string());
        let weight = options.map(|options| options.weight.to_string());
        self.set_action_speed(options.map_or(100, |o| o.speed_percent));
        let foot_x = foot.map(|[x, _]| x.to_string());
        let foot_y = foot.map(|[_, y]| y.to_string());
        let trigger = options.and_then(|options| {
            ACTION_TRIGGERS
                .iter()
                .position(|(trigger, _)| *trigger == options.trigger)
        });
        unsafe {
            for (field, value) in [
                (ACTION_ID, id),
                (ACTION_LABEL, label),
                (ACTION_FOOT_X, foot_x.as_deref()),
                (ACTION_FOOT_Y, foot_y.as_deref()),
                (ACTION_SCALE, scale.as_deref()),
                (ACTION_WEIGHT, weight.as_deref()),
            ] {
                SetWindowTextW(self.item(field), window::wide(value.unwrap_or("")).as_ptr());
            }
            SendMessageW(
                self.item(ACTION_TRIGGER),
                CB_SETCURSEL,
                trigger.unwrap_or(usize::MAX),
                0,
            );
            SendMessageW(
                self.item(ACTION_NO_MIRROR),
                BM_SETCHECK,
                usize::from(options.is_some_and(|options| options.no_mirror)),
                0,
            );
        }
        self.action_busy(self.action_busy.get());
    }

    /// Mirrors the catalog into the owner-draw list box. A pure selection change
    /// touches no rows; a renamed row is replaced at its index; only a changed
    /// row count resets the content. The scroll offset survives a rebuild unless
    /// the selected row would be left off the visible page.
    fn sync_action_rows(
        &self,
        list: HWND,
        actions: &[(&crate::motion::Action, usize)],
        selected: Option<usize>,
    ) {
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) }.max(0) as usize;
        let cached_len = self.action_rows.borrow().len();
        if count == actions.len() && cached_len == actions.len() {
            let mut cached = self.action_rows.borrow_mut();
            let mut changed = false;
            for (index, &(action, segments)) in actions.iter().enumerate() {
                let old = &cached[index];
                let relabel = old.label != action.label
                    || old.imported != action.imported
                    || old.segments != segments
                    || old.trigger != action.options.trigger
                    || old.disabled != action.options.disabled;
                if !relabel {
                    continue;
                }
                changed = true;
                replace_action_row(list, index, &action_label(action, segments));
                let old = &mut cached[index];
                old.label = action.label.clone();
                old.imported = action.imported;
                old.segments = segments;
                old.trigger = action.options.trigger;
                old.disabled = action.options.disabled;
            }
            drop(cached);
            if changed {
                unsafe { InvalidateRect(list, ptr::null(), 0) };
            }
            select_action_row(list, selected);
            return;
        }
        unsafe {
            let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for &(action, segments) in actions {
                let label = window::wide(&action_label(action, segments));
                SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
            }
            SendMessageW(list, LB_SETCURSEL, selected.unwrap_or(usize::MAX), 0);
            let mut area = RECT::default();
            GetClientRect(list, &mut area);
            let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
            let visible = ((area.bottom - area.top) / height).max(1) as usize;
            SendMessageW(
                list,
                LB_SETTOPINDEX,
                restored_top(top, selected, actions.len(), visible),
                0,
            );
        }
        *self.action_rows.borrow_mut() = actions
            .iter()
            .map(|&(action, segments)| ActionRow {
                label: action.label.clone(),
                imported: action.imported,
                segments,
                trigger: action.options.trigger,
                disabled: action.options.disabled,
            })
            .collect();
    }

    pub(super) fn set_action_successors(
        &self,
        choices: &[(Option<String>, String)],
        selected: Option<&str>,
    ) {
        let combo = self.item(ACTION_NEXT);
        let mut ids = self.action_successors.borrow_mut();
        ids.clear();
        unsafe { SendMessageW(combo, CB_RESETCONTENT, 0, 0) };
        for (id, label) in choices {
            add_combo_text(combo, label);
            ids.push(id.clone());
        }
        let row = ids
            .iter()
            .position(|id| id.as_deref() == selected)
            .unwrap_or(0);
        unsafe { SendMessageW(combo, CB_SETCURSEL, row, 0) };
    }

    pub(super) fn action_successor(&self) -> Option<String> {
        let row = self.combo_index(ACTION_NEXT)?;
        self.action_successors.borrow()[row].clone()
    }

    fn action_draft(&self, id: &str) -> Option<ActionDraft> {
        self.action_drafts
            .borrow()
            .iter()
            .find(|entry| entry.0.as_str() == id)
            .map(|(_, draft)| draft.clone())
    }

    fn editor_draft(&self) -> ActionDraft {
        ActionDraft {
            label: self.text(ACTION_LABEL),
            foot_x: self.text(ACTION_FOOT_X),
            foot_y: self.text(ACTION_FOOT_Y),
            scale: self.text(ACTION_SCALE),
            weight: self.text(ACTION_WEIGHT),
            speed_percent: self.action_speed(),
            trigger: self.combo_index(ACTION_TRIGGER),
            no_mirror: unsafe { SendMessageW(self.item(ACTION_NO_MIRROR), BM_GETCHECK, 0, 0) != 0 },
            successor: self.action_successor(),
        }
    }

    fn capture_action_draft(&self, id: &str) {
        let draft = self.editor_draft();
        let mut drafts = self.action_drafts.borrow_mut();
        if let Some(index) = drafts.iter().position(|entry| entry.0.as_str() == id) {
            drafts[index].1 = draft;
        } else {
            drafts.push((id.to_owned(), draft));
        }
    }

    /// Restores a captured draft. The successor picker still holds the previous
    /// action's choices, so its row is only advisory; the owner rebuilds it.
    fn restore_action_draft(&self, draft: &ActionDraft) {
        self.set_action_speed(draft.speed_percent);
        unsafe {
            for (field, value) in [
                (ACTION_LABEL, draft.label.as_str()),
                (ACTION_FOOT_X, draft.foot_x.as_str()),
                (ACTION_FOOT_Y, draft.foot_y.as_str()),
                (ACTION_SCALE, draft.scale.as_str()),
                (ACTION_WEIGHT, draft.weight.as_str()),
            ] {
                SetWindowTextW(self.item(field), window::wide(value).as_ptr());
            }
            SendMessageW(
                self.item(ACTION_TRIGGER),
                CB_SETCURSEL,
                draft.trigger.unwrap_or(usize::MAX),
                0,
            );
            SendMessageW(
                self.item(ACTION_NO_MIRROR),
                BM_SETCHECK,
                usize::from(draft.no_mirror),
                0,
            );
        }
        let row = self
            .action_successors
            .borrow()
            .iter()
            .position(|next| next.as_deref() == draft.successor.as_deref());
        unsafe {
            SendMessageW(
                self.item(ACTION_NEXT),
                CB_SETCURSEL,
                row.unwrap_or(usize::MAX),
                0,
            );
        }
    }

    pub fn discard_action_draft(&self, id: &str) {
        self.action_drafts
            .borrow_mut()
            .retain(|(draft_id, _)| draft_id.as_str() != id);
    }

    pub fn draft_action_successor(&self, id: &str) -> Option<Option<String>> {
        self.action_drafts
            .borrow()
            .iter()
            .find(|entry| entry.0.as_str() == id)
            .map(|(_, draft)| draft.successor.clone())
    }

    pub(super) fn refresh_seam_nav(&self) {
        self.apply_seam_navigation();
    }

    fn apply_seam_navigation(&self) {
        let ready = self.preview.borrow().seam_ready();
        let enabled = ready && !self.action_busy.get() && self.action_index().is_some();
        for id in [ACTION_SEAM_PREV, ACTION_SEAM_NEXT] {
            unsafe { EnableWindow(self.item(id), i32::from(enabled)) };
        }
    }

    pub fn action_options(&self, saved: &ActionOptions) -> Result<ActionOptions, String> {
        if self.action_index().is_none() {
            return Err("请选择要编辑的动作。".into());
        }
        drafts::draft_options(&self.editor_draft(), saved)
    }

    fn set_action_speed(&self, value: u16) {
        unsafe {
            SendMessageW(self.item(ACTION_SPEED), TBM_SETPOS, 1, value as isize);
        }
        speed_label(self.hwnd, value as isize);
    }

    fn action_speed(&self) -> u16 {
        unsafe { SendMessageW(self.item(ACTION_SPEED), TBM_GETPOS, 0, 0) as u16 }
    }

    pub(super) fn action_enabled(&self) -> bool {
        unsafe { SendMessageW(self.item(ACTION_ENABLED), BM_GETCHECK, 0, 0) != 0 }
    }

    pub(super) fn set_action_enabled(&self, enabled: bool) {
        unsafe {
            SendMessageW(
                self.item(ACTION_ENABLED),
                BM_SETCHECK,
                usize::from(enabled),
                0,
            )
        };
    }

    pub fn action_preview_style(&self) -> (u8, bool) {
        let bg = ACTION_BACKGROUNDS
            .iter()
            .position(|(id, _)| unsafe { SendMessageW(self.item(*id), BM_GETCHECK, 0, 0) != 0 })
            .expect("one preview background is selected") as u8;
        let reference =
            unsafe { SendMessageW(self.item(ACTION_REFERENCE), BM_GETCHECK, 0, 0) != 0 };
        (bg, reference)
    }

    pub(super) fn select_action_background(&self, selected: i32) {
        for (id, _) in ACTION_BACKGROUNDS {
            unsafe { SendMessageW(self.item(id), BM_SETCHECK, usize::from(id == selected), 0) };
        }
    }

    pub fn showing_actions(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, 0) == ACTION_PAGE as isize }
    }

    pub(super) fn action_preview_target(&self) -> (HWND, u32) {
        (self.item(pages::PREVIEW), layout_dpi(self.hwnd))
    }

    pub(super) fn confirm_action_removal(&self, pending: bool) {
        for (id, label) in if pending {
            [(ACTION_REMOVE, "取消移除"), (ACTION_APPLY, "确认移除")]
        } else {
            [(ACTION_REMOVE, "移除动作"), (ACTION_APPLY, "应用修改")]
        } {
            let button = self.item(id);
            unsafe {
                SetWindowTextW(button, window::wide(label).as_ptr());
                InvalidateRect(button, ptr::null(), 0);
            }
        }
    }

    pub fn action_busy(&self, busy: bool) {
        self.action_busy.set(busy);
        let list = self.item(ACTION_SELECT);
        let has_actions = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) > 0 };
        let selected = !busy && self.action_index().is_some();
        let editable = selected && self.action_editable.get();
        let (selected_imported, has_imported) = self.action_imported.get();
        unsafe {
            for id in [ACTION_IMPORT, ACTION_PAGE_IMPORT, ACTION_PACK_IN] {
                EnableWindow(self.item(id), i32::from(!busy));
            }
            EnableWindow(self.item(ACTION_SELECT), i32::from(!busy && has_actions));
            EnableWindow(self.item(ACTION_SCROLL), i32::from(!busy && has_actions));
            for id in [ACTION_QUERY, ACTION_FILTER] {
                EnableWindow(self.item(id), i32::from(!busy));
            }
            EnableWindow(self.item(ACTION_FAVORITE), i32::from(selected));
            EnableWindow(self.item(ACTION_PACK_OUT), i32::from(!busy && has_imported));
            EnableWindow(
                self.item(ACTION_REMOVE),
                i32::from(editable && selected_imported),
            );
            for id in ACTION_FIELDS {
                let enabled =
                    if [ACTION_PREVIEW, ACTION_GROUP, ACTION_SEAM, ACTION_APPLY].contains(&id) {
                        selected
                    } else {
                        editable
                    };
                EnableWindow(self.item(id), i32::from(enabled));
            }
            for id in ACTION_BACKGROUNDS.map(|(id, _)| id).into_iter().chain([
                ACTION_REFERENCE,
                ACTION_ENABLED,
                ACTION_SPEED,
            ]) {
                EnableWindow(self.item(id), i32::from(selected));
            }
        }
        self.apply_seam_navigation();
    }

    fn combo_index(&self, id: i32) -> Option<usize> {
        usize::try_from(unsafe { SendMessageW(self.item(id), CB_GETCURSEL, 0, 0) }).ok()
    }

    pub(super) fn update_save_hint(&self, catalog: &crate::motion::Catalog) {
        let label = if self.has_action_drafts(catalog) {
            "有未保存的修改"
        } else {
            "TB 姬桌宠"
        };
        if self.text(pages::ACTION_FOOTER) != label {
            unsafe {
                SetWindowTextW(
                    self.item(pages::ACTION_FOOTER),
                    window::wide(label).as_ptr(),
                );
            }
        }
    }
    pub(super) fn select_page(&self, id: i32) -> io::Result<bool> {
        if unsafe { GetWindowLongPtrW(self.hwnd, 0) } == id as isize {
            return Ok(false);
        }
        let was_actions = self.showing_actions();
        unsafe { SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0) };
        if id == ACTION_PAGE {
            let button = self.item(pages::ACTION_BACK);
            let origin = self.current_page();
            let label = match origin {
                gallery::PAGE => Some("‹  返回图库"),
                grid::PAGE => Some("‹  返回批量管理"),
                _ => None,
            };
            unsafe {
                SetWindowLongPtrW(
                    button,
                    GWLP_USERDATA,
                    if label.is_some() { origin as isize } else { 0 },
                );
                if let Some(label) = label {
                    SetWindowTextW(button, window::wide(label).as_ptr());
                }
            }
        }
        pages::show(self.hwnd, id);
        let layout = self.layout_controls();
        unsafe { SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0) };
        self.redraw();
        layout?;
        Ok(was_actions != self.showing_actions())
    }

    fn redraw(&self) {
        unsafe {
            RedrawWindow(
                self.hwnd,
                ptr::null(),
                ptr::null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    pub fn layout(&self) -> io::Result<()> {
        if self.layout_controls()? {
            self.redraw();
        }
        Ok(())
    }

    fn layout_controls(&self) -> io::Result<bool> {
        let dpi = layout_dpi(self.hwnd);
        let (width, height) = chrome::client_dips(self.hwnd, dpi);
        let studio = chrome::studio(self.hwnd);
        let actions = self.showing_actions();
        let layout_page = match self.current_page() {
            id @ (ACTION_PAGE | gallery::PAGE) => id,
            grid::PAGE | bindings::PAGE => grid::PAGE,
            _ => 0,
        };
        let shape = (dpi, width, height, studio, layout_page);
        let previous = self.layout_shape.get();
        if previous == Some(shape) {
            return Ok(false);
        }
        let mut old_fonts: Option<[Font; 6]> = None;
        let compact = width < 900;
        if previous.is_none_or(|(old, _, _, _, _)| old != dpi) {
            let fonts = [
                new_font(dpi, 13, 400)?,
                new_font(dpi, 24, 650)?,
                new_font(dpi, 14, 600)?,
                new_font(dpi, 11, 400)?,
                named_font(dpi, 13, 400, "Segoe MDL2 Assets")?,
                new_font(dpi, 13, 600)?,
            ];
            unsafe { EnumChildWindows(self.hwnd, Some(set_control_font), fonts[0].0 as isize) };
            old_fonts = Some(self.fonts.replace(fonts));
        }
        let fonts = self.fonts.borrow();
        pages::layout_page(
            width,
            height,
            self.current_page(),
            |id, x, y, width, height| unsafe {
                let item = self.item(id);
                let (x, y, width, height) = if chrome::is_editor(id) {
                    (
                        x + EDIT_INSET_X,
                        y + EDIT_INSET_Y,
                        width - 2 * EDIT_INSET_X,
                        height - 2 * EDIT_INSET_Y,
                    )
                } else {
                    (x, y, width, height)
                };
                SetWindowPos(
                    item,
                    ptr::null_mut(),
                    physical(x, dpi),
                    physical(y, dpi),
                    physical(x + width, dpi) - physical(x, dpi),
                    physical(y + height, dpi) - physical(y, dpi),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
                );
                let font = match id {
                    pages::BRAND => fonts[5].0,
                    pages::HEADING => fonts[1].0,
                    pages::PREVIEW_LABEL
                    | pages::ACTION_LIBRARY_TITLE
                    | pages::ACTION_EDITOR_TITLE => fonts[2].0,
                    ACTION_ID
                    | pages::ACTION_TIME
                    | pages::ACTION_PREVIEW_NAME
                    | pages::ACTION_FOOTER => fonts[3].0,
                    _ if actions
                        && !pages::NAV.contains(&id)
                        && compact
                        && pages::view(id).is_none() =>
                    {
                        fonts[3].0
                    }
                    _ if pages::NAV_GROUPS.iter().any(|(group, _)| id == *group) => fonts[3].0,
                    _ => fonts[0].0,
                };
                SendMessageW(item, WM_SETFONT, font as usize, 0);
                if chrome::is_slider(id) {
                    SendMessageW(item, TBM_SETTHUMBLENGTH, physical(18, dpi) as usize, 0);
                } else if combo_fields().any(|combo| combo == id) {
                    SendMessageW(
                        item,
                        CB_SETITEMHEIGHT,
                        0,
                        physical(COMBO_ROW_HEIGHT, dpi) as isize,
                    );
                    if matches!(id, ACTION_TRIGGER | ACTION_NEXT | ACTION_FILTER) {
                        // An owner-drawn dropdown sizes its closed face from the selection item.
                        // The popup rows use their own height (index 0 above).
                        let mut client = RECT::default();
                        GetClientRect(item, &mut client);
                        let old = SendMessageW(item, CB_GETITEMHEIGHT, usize::MAX, 0) as i32;
                        let padding = client.bottom - old;
                        let face = physical(y + FIELD_HEIGHT, dpi) - physical(y, dpi);
                        SendMessageW(
                            item,
                            CB_SETITEMHEIGHT,
                            usize::MAX,
                            (face - padding).max(1) as isize,
                        );
                    }
                    if id == ACTION_FILTER {
                        SendMessageW(item, CB_SETDROPPEDWIDTH, physical(118, dpi) as usize, 0);
                    }
                }
                if pages::NAV.contains(&id)
                    || matches!(
                        id,
                        ACTION_PREVIEW
                            | CLOSE
                            | THEME
                            | ACTION_PAGE_IMPORT
                            | ACTION_PACK_IN
                            | ACTION_PACK_OUT
                    )
                {
                    SetWindowLongPtrW(item, GWLP_USERDATA, fonts[4].0 as isize);
                }
                if chrome::is_editor(id) {
                    let pad = physical(4, dpi) as isize;
                    SendMessageW(
                        item,
                        EM_SETMARGINS,
                        (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                        pad | (pad << 16),
                    );
                }
            },
        );
        drop(old_fonts);
        if actions {
            self.size_action_list(dpi, width);
        }
        self.layout_shape.set(Some(shape));
        self.preview.borrow_mut().invalidate_style();
        Ok(true)
    }

    fn size_action_list(&self, dpi: u32, width: i32) {
        let list = self.item(ACTION_SELECT);
        unsafe {
            let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
            SendMessageW(
                list,
                LB_SETITEMHEIGHT,
                0,
                physical(pages::action_row_height(width), dpi) as isize,
            );
            let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
            SendMessageW(list, LB_SETCURSEL, selected as usize, 0);
            SendMessageW(list, LB_SETTOPINDEX, top.max(0) as usize, 0);
        }
    }

    pub(super) fn set_theme(&self, studio: bool) -> io::Result<()> {
        chrome::set_theme(self.hwnd, studio);
        let label = if studio {
            "浅色主题"
        } else {
            "深色主题"
        };
        unsafe { SetWindowTextW(self.item(THEME), window::wide(label).as_ptr()) };
        self.layout()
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
        let (view, dpi) = self.action_preview_target();
        let mut preview = self.preview.borrow_mut();
        preview.update(view, dpi, pet, now, self.showing_actions());
        let playing = preview.action_playing();
        if self.preview_playing.replace(playing) != playing {
            let caption = if playing { "停止" } else { "试播" };
            unsafe { SetWindowTextW(self.item(ACTION_PREVIEW), window::wide(caption).as_ptr()) };
        }
        if self.showing_actions() {
            let modes = (preview.action_group_playing(), preview.seam_active());
            if self.preview_modes.replace(modes) != modes {
                for (id, caption) in [
                    (
                        ACTION_GROUP,
                        if modes.0 {
                            "停止整组"
                        } else {
                            "整组预览"
                        },
                    ),
                    (
                        ACTION_SEAM,
                        if modes.1 {
                            "停止对比"
                        } else {
                            "接缝对比"
                        },
                    ),
                ] {
                    let button = self.item(id);
                    unsafe {
                        SetWindowTextW(button, window::wide(caption).as_ptr());
                        InvalidateRect(button, ptr::null(), 0);
                    }
                }
            }
            let (elapsed, total) = preview.action_progress().unwrap_or_default();
            let progress = total.filter(|total| !total.is_zero()).map_or(0, |total| {
                (elapsed.as_nanos() * 1000 / total.as_nanos()).min(1000) as isize
            });
            let bar = self.item(pages::ACTION_PROGRESS);
            unsafe {
                if GetWindowLongPtrW(bar, GWLP_USERDATA) != progress {
                    SetWindowLongPtrW(bar, GWLP_USERDATA, progress);
                    InvalidateRect(bar, ptr::null(), 0);
                }
                let seconds = elapsed.as_secs();
                if self.preview_seconds.replace(seconds) != seconds {
                    let time = format!("{}:{:02}", seconds / 60, seconds % 60);
                    SetWindowTextW(self.item(pages::ACTION_TIME), window::wide(&time).as_ptr());
                }
            }
        }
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
        combo_fields()
            .map(|id| self.item(id))
            .find(|combo| unsafe { SendMessageW(*combo, CB_GETDROPPEDSTATE, 0, 0) != 0 })
    }

    pub fn handles_keyboard(&self, message: &MSG) -> bool {
        unsafe {
            let inside = message.hwnd == self.hwnd || IsChild(self.hwnd, message.hwnd) != 0;
            if message.message == WM_KEYDOWN {
                if message.wParam == VK_ESCAPE as usize {
                    if let Some(combo) = self.open_dropdown() {
                        let original = GetWindowLongPtrW(self.hwnd, DROPDOWN_SELECTION);
                        SetWindowLongPtrW(self.hwnd, DROPDOWN_SELECTION, -original.abs());
                        SendMessageW(combo, CB_SHOWDROPDOWN, 0, 0);
                        return true;
                    }
                }
                if inside {
                    if message.wParam == VK_RETURN as usize {
                        let control = message.hwnd;
                        let id = GetDlgCtrlID(control);
                        if combo_fields().any(|combo| combo == id)
                            && SendMessageW(control, CB_GETDROPPEDSTATE, 0, 0) == 0
                        {
                            SendMessageW(control, CB_SHOWDROPDOWN, 1, 0);
                            return true;
                        }
                        if id == ACTION_SELECT || id == ACTION_QUERY || ACTION_EDITS.contains(&id) {
                            return true;
                        }
                    }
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

    pub(super) fn refresh_focus_presets(&self, settings: &Settings, status: &str) {
        self.populate_focus_presets(settings, status);
        for id in [FOCUS_MINUTES, BREAK_MINUTES] {
            self.set_slider(settings, true, id);
        }
    }

    fn populate_focus_presets(&self, settings: &Settings, status: &str) {
        let combo = self.item(FOCUS_PRESET);
        unsafe { SendMessageW(combo, CB_RESETCONTENT, 0, 0) };
        for preset in &settings.focus_presets {
            add_combo_text(combo, &preset.label());
        }
        unsafe {
            SendMessageW(combo, CB_SETCURSEL, settings.focus_preset, 0);
            SetWindowTextW(
                self.item(FOCUS_SAVE_PRESET),
                window::wide(crate::focus_presets::save_label(&settings.focus_presets)).as_ptr(),
            );
            SetWindowTextW(
                self.item(FOCUS_PRESET_STATUS),
                window::wide(status).as_ptr(),
            );
        }
    }

    pub(super) fn activity_list(&self, catalog: &crate::motion::Catalog) {
        let list = self.item(AUTO_PICK);
        let previous = self.activity_selection();
        let mut selection = 0;
        unsafe {
            SendMessageW(list, CB_RESETCONTENT, 0, 0);
            for (i, a) in catalog
                .actions
                .iter()
                .enumerate()
                .filter(|(_, a)| a.editable() && !a.options.trigger.is_sleep())
            {
                let row = SendMessageW(
                    list,
                    CB_ADDSTRING,
                    0,
                    window::wide(&a.label).as_ptr() as isize,
                ) as usize;
                SendMessageW(list, CB_SETITEMDATA, row, i as isize);
                if previous == Some(i) {
                    selection = row;
                }
            }
            SendMessageW(list, CB_SETCURSEL, selection, 0);
        }
        self.activity_details(catalog, None);
    }

    pub(super) fn activity_selection(&self) -> Option<usize> {
        self.combo_index(AUTO_PICK).map(|row| unsafe {
            SendMessageW(self.item(AUTO_PICK), CB_GETITEMDATA, row, 0) as usize
        })
    }

    pub(super) fn activity_details(&self, catalog: &crate::motion::Catalog, error: Option<&str>) {
        let action = self.activity_selection().map(|i| &catalog.actions[i]);
        unsafe {
            for id in [
                AUTO_INCLUDE,
                AUTO_COOL,
                AUTO_CATEGORY,
                AUTO_PERIOD,
                AUTO_FESTIVAL,
            ] {
                EnableWindow(self.item(id), action.is_some() as i32);
            }
            if let Some(a) = action {
                SendMessageW(
                    self.item(AUTO_CATEGORY),
                    CB_SETCURSEL,
                    a.options.category as usize,
                    0,
                );
                SendMessageW(
                    self.item(AUTO_INCLUDE),
                    BM_SETCHECK,
                    a.options.autonomous as usize,
                    0,
                );
                SendMessageW(
                    self.item(AUTO_COOL),
                    TBM_SETPOS,
                    1,
                    a.options.cooldown_seconds as isize,
                );
                show_cooldown(self.hwnd, a.options.cooldown_seconds as isize);
                SendMessageW(
                    self.item(AUTO_PERIOD),
                    CB_SETCURSEL,
                    a.options.period as usize,
                    0,
                );
                SendMessageW(
                    self.item(AUTO_FESTIVAL),
                    CB_SETCURSEL,
                    a.options.festival as usize,
                    0,
                );
            }
            let message = error.unwrap_or(match action {
                None => "暂无可编辑的普通动作",
                Some(a) if !a.enabled() => "此动作已停用。可在动作中心中启用。",
                _ => "时段和节日仅限自主与空闲动作。点击也受冷却限制，手动点播不限。",
            });
            SetWindowTextW(self.item(AUTO_STATUS), window::wide(message).as_ptr());
        }
    }

    pub fn refresh(&self, settings: &Settings, allow_size: bool) {
        self.preview.borrow_mut().invalidate_style();
        self.refresh_materials(settings);
        for (id, ..) in SLIDERS {
            self.set_slider(settings, allow_size, id);
        }
        for (id, _) in CHECKBOXES {
            self.set_checkbox(settings, allow_size, id);
        }
        for id in [CLICK_MODE, PRESS_MODE, PROXIMITY_MODE, SPEECH_FONT] {
            self.set_combo(settings, id);
        }
        for id in [SPEECH_BACKGROUND, SPEECH_TEXT_COLOR] {
            self.set_color(settings, id);
        }
        self.refresh_wander(settings);
    }

    /// Refreshes only the controls one changed field owns: its slider, combo or
    /// checkbox plus the controls that field enables or rewrites. Main calls
    /// this for single-value edits; `refresh` still covers opening the panel.
    pub fn refresh_field(&self, settings: &Settings, allow_size: bool, field: i32) {
        if bubble_style_field(field) {
            self.preview.borrow_mut().invalidate_style();
        } else if preview_layout_field(field) {
            self.preview.borrow_mut().invalidate_frame();
        }
        if SLIDERS.iter().any(|(id, ..)| *id == field) {
            self.set_slider(settings, allow_size, field);
        } else if CHECKBOXES.iter().any(|(id, _)| *id == field) {
            self.set_checkbox(settings, allow_size, field);
            if field == VIDEO_WALK {
                self.refresh_wander(settings);
            }
        } else if (WANDER_ENABLED..=WANDER_PAUSE).contains(&field) {
            self.refresh_wander(settings);
        } else if matches!(field, SPEECH_BACKGROUND | SPEECH_TEXT_COLOR) {
            self.set_color(settings, field);
        } else if matches!(
            field,
            CLICK_MODE | PRESS_MODE | PROXIMITY_MODE | SPEECH_FONT
        ) {
            self.set_combo(settings, field);
        }
    }

    fn set_slider(&self, settings: &Settings, allow_size: bool, id: i32) {
        let value = slider_value(id, slider_raw(settings, id));
        let label = slider_label(id, value, allow_size);
        let slider = self.item(id);
        unsafe {
            if SendMessageW(slider, TBM_GETPOS, 0, 0) != value as isize {
                SendMessageW(slider, TBM_SETPOS, 1, value as isize);
            }
            SetWindowTextW(self.item(id + 200), window::wide(&label).as_ptr());
            EnableWindow(slider, i32::from(slider_enabled(settings, allow_size, id)));
        }
    }

    fn set_checkbox(&self, settings: &Settings, allow_size: bool, id: i32) {
        let on = checkbox_value(settings, id);
        unsafe {
            SendMessageW(self.item(id), BM_SETCHECK, usize::from(on), 0);
            match id {
                SIZE_LOCK => {
                    EnableWindow(self.item(SCALE), i32::from(allow_size && !on));
                }
                SPEECH => {
                    EnableWindow(self.item(SPEECH_INTERVAL), i32::from(on));
                }
                SPEECH_SIZE_LOCK => {
                    for id in [SPEECH_WIDTH, SPEECH_HEIGHT] {
                        EnableWindow(self.item(id), i32::from(!on));
                    }
                }
                SPEECH_FOLLOW => {
                    EnableWindow(self.item(SPEECH_POSITION_LOCK), i32::from(!on));
                }
                SNAP => {
                    EnableWindow(self.item(SNAP_DISTANCE), i32::from(on));
                }
                PEEK => {
                    for id in [PEEK_VISIBLE, PEEK_TRIGGER] {
                        EnableWindow(self.item(id), i32::from(on));
                    }
                }
                PROXIMITY => {
                    for id in [PROXIMITY_MODE, PROXIMITY_RADIUS, PROXIMITY_AMPLITUDE] {
                        EnableWindow(self.item(id), i32::from(on));
                    }
                }
                IDLE_ENABLED => {
                    for id in [SLEEP_DELAY, IDLE_SNAP, IDLE_WAKE, RANDOM_SLEEP, DREAM_TALK] {
                        EnableWindow(self.item(id), i32::from(on));
                    }
                    self.set_idle_delay_enabled(settings, allow_size);
                }
                IDLE_ACTIONS => {
                    self.set_idle_delay_enabled(settings, allow_size);
                    EnableWindow(self.item(IDLE_INTERVAL), i32::from(on));
                }
                FOCUS_REMINDER => {
                    EnableWindow(self.item(FOCUS_REMINDER_MINUTES), i32::from(on));
                }
                RECYCLE_ENABLED => {
                    EnableWindow(self.item(RECYCLE_DIRECT), i32::from(on));
                }
                DRAG_THROW | THROW_GRAVITY | THROW_BOUNCE | IMPACT_FEEDBACK => {
                    for id in [THROW_GRAVITY, THROW_BOUNCE, IMPACT_FEEDBACK] {
                        EnableWindow(self.item(id), i32::from(settings.drag_throw));
                    }
                }
                PIN | THROUGH | FOLLOW => self.set_follow_checks(settings),
                _ => {}
            }
        }
    }

    /// The idle delay drives the idle state and idle random actions, so either
    /// switch keeps it editable.
    fn set_idle_delay_enabled(&self, settings: &Settings, allow_size: bool) {
        unsafe {
            EnableWindow(
                self.item(IDLE_DELAY),
                i32::from(slider_enabled(settings, allow_size, IDLE_DELAY)),
            );
        }
    }

    /// `follow_mouse` owns `bottom_pinned` and `click_through` in the model, so
    /// those switches and the refresh interval follow it together.
    fn set_follow_checks(&self, settings: &Settings) {
        unsafe {
            for (id, on) in [
                (PIN, settings.bottom_pinned),
                (THROUGH, settings.click_through),
            ] {
                SendMessageW(self.item(id), BM_SETCHECK, usize::from(on), 0);
                EnableWindow(self.item(id), i32::from(!settings.follow_mouse));
            }
            EnableWindow(self.item(FOLLOW_INTERVAL), i32::from(settings.follow_mouse));
        }
    }

    fn set_combo(&self, settings: &Settings, id: i32) {
        unsafe {
            match id {
                CLICK_MODE => {
                    SendMessageW(self.item(id), CB_SETCURSEL, settings.click_mode as usize, 0);
                    if self.current_page() == grid::INTERACT {
                        SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
                        pages::show(self.hwnd, grid::INTERACT);
                        SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
                        self.redraw();
                    }
                }
                PRESS_MODE => {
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
                }
                PROXIMITY_MODE => {
                    SendMessageW(
                        self.item(PROXIMITY_MODE),
                        CB_SETCURSEL,
                        settings.proximity_reaction_mode.index(),
                        0,
                    );
                }
                SPEECH_FONT => self.refresh_speech_font(settings),
                _ => unreachable!("combo field"),
            }
        }
    }

    fn set_color(&self, settings: &Settings, id: i32) {
        let (label, color) = match id {
            SPEECH_BACKGROUND => ("背景色", &settings.speech_background),
            SPEECH_TEXT_COLOR => ("文字色", &settings.speech_text_color),
            _ => unreachable!("color field"),
        };
        unsafe {
            SetWindowTextW(
                self.item(id),
                window::wide(&format!("{label} {color}")).as_ptr(),
            );
        }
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
                (
                    WANDER_MOVEMENT,
                    profile.movement,
                    !settings.video_walk,
                    " 秒",
                ),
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

    pub(super) fn refresh_desktop_options(
        &self,
        settings: &Settings,
        quiet: bool,
        status: Option<&str>,
    ) {
        unsafe {
            SendMessageW(self.item(QUIET), BM_SETCHECK, usize::from(quiet), 0);
            for (id, key) in HOTKEY_FIELDS.into_iter().zip(settings.hotkeys) {
                SendMessageW(self.item(id), CB_SETCURSEL, usize::from(key), 0);
            }
            SetWindowTextW(
                self.item(HOTKEY_STATUS),
                window::wide(status.unwrap_or("")).as_ptr(),
            );
        }
    }

    pub fn media_status(
        &self,
        settings: &Settings,
        avatar_busy: bool,
        background_busy: bool,
        action_busy: bool,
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
            let status = if self.showing_actions() && status.is_empty() {
                "修改后可先试播，再应用到当前配置。"
            } else {
                status
            };
            SetWindowTextW(self.item(MEDIA_STATUS), window::wide(status).as_ptr());
        }
        self.action_busy(action_busy);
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
}

unsafe extern "system" fn set_control_font(hwnd: HWND, font: LPARAM) -> i32 {
    SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
    1
}

fn add_combo_text(combo: HWND, text: &str) {
    unsafe { SendMessageW(combo, CB_ADDSTRING, 0, window::wide(text).as_ptr() as isize) };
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

fn action_detail(imported: bool, segments: usize) -> String {
    match (imported, segments) {
        (true, _) => "导入动作".to_owned(),
        (false, 1) => "内置动作".to_owned(),
        (false, 3) => "内置·三段接力".to_owned(),
        (false, count) => format!("内置·{count}段接力"),
    }
}

fn action_label(action: &crate::motion::Action, segments: usize) -> String {
    let trigger = if action.options.disabled {
        "已停用"
    } else {
        crate::action_library::Filter::Trigger(action.options.trigger).label()
    };
    format!(
        "{}\n{} · {}",
        action.label,
        trigger,
        action_detail(action.imported, segments)
    )
}

/// Replaces one owner-draw row in place, keeping the selection and scroll offset.
fn replace_action_row(list: HWND, index: usize, label: &str) {
    unsafe {
        let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
        let cursor = SendMessageW(list, LB_GETCURSEL, 0, 0);
        SendMessageW(list, LB_DELETESTRING, index, 0);
        let text = window::wide(label);
        SendMessageW(list, LB_INSERTSTRING, index, text.as_ptr() as isize);
        SendMessageW(list, LB_SETCURSEL, cursor as usize, 0);
        SendMessageW(list, LB_SETTOPINDEX, top, 0);
    }
}

fn select_action_row(list: HWND, selected: Option<usize>) {
    let target = selected.map_or(-1, |index| index as isize);
    if unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) } != target {
        unsafe { SendMessageW(list, LB_SETCURSEL, target as usize, 0) };
    }
}

/// Scroll offset after a rebuild: keep the old offset while the selected row is
/// on the visible page, otherwise move just enough to bring it into view.
fn restored_top(top: usize, selected: Option<usize>, count: usize, visible: usize) -> usize {
    let last = count.saturating_sub(1);
    let top = top.min(last);
    let visible = visible.max(1);
    let Some(selected) = selected else {
        return top;
    };
    if selected < top {
        selected
    } else if selected >= top + visible {
        (selected + 1 - visible).min(last)
    } else {
        top
    }
}

/// Settings fields the cached bubble sprite is drawn from.
fn bubble_style_field(field: i32) -> bool {
    matches!(
        field,
        OPACITY
            | SPEECH_WIDTH
            | SPEECH_HEIGHT
            | SPEECH_X
            | SPEECH_Y
            | SPEECH_FONT
            | SPEECH_BACKGROUND
            | SPEECH_TEXT_COLOR
    )
}

/// Settings fields that recompose the preview without redrawing the bubble sprite.
fn preview_layout_field(field: i32) -> bool {
    matches!(
        field,
        SCALE | MIRROR | TURN | SQUASH | PRESS_MODE | PRESS_HOLD | SPEECH_FOLLOW
    )
}

fn slider_raw(settings: &Settings, id: i32) -> i32 {
    let percent = |value: f64| (value * 100.).round() as i32;
    match id {
        SCALE => percent(settings.scale),
        SQUASH => settings.squash_strength.round() as i32,
        OPACITY => percent(settings.speech_opacity),
        FOCUS_MINUTES => settings.focus_duration_minutes.round() as i32,
        BREAK_MINUTES => settings.break_duration_minutes.round() as i32,
        FOCUS_REMINDER_MINUTES => settings.focus_ending_reminder_minutes.round() as i32,
        FOLLOW_INTERVAL => settings.follow_mouse_interval_ms.round() as i32,
        PEEK_VISIBLE => settings.peek_visible_pixels.round() as i32,
        PEEK_TRIGGER => settings.peek_trigger_distance.round() as i32,
        PROXIMITY_RADIUS => settings.proximity_reaction_distance.round() as i32,
        PROXIMITY_AMPLITUDE => settings.proximity_reaction_amplitude.round() as i32,
        IDLE_DELAY => settings.idle_delay_seconds.round() as i32,
        IDLE_INTERVAL => settings.idle_interval_seconds.round() as i32,
        AUTO_INTERVAL => settings.autonomy_interval_seconds as i32,
        GROUP_FIRST..=GROUP_LAST => settings.category_weights[(id - GROUP_FIRST) as usize] as i32,
        SLEEP_DELAY => settings.sleep_delay_seconds.round() as i32,
        PRESS_SQUASH_COUNT => settings.press_squash_count as i32,
        PRESS_WOBBLE_COUNT => settings.press_wobble_count as i32,
        PRESS_SQUASH_SPEED => percent(settings.press_squash_speed),
        PRESS_WOBBLE_SPEED => percent(settings.press_wobble_speed),
        PRESS_COMBO_SPEED => percent(settings.press_combo_speed),
        SNAP_DISTANCE => settings.edge_snap_distance.round() as i32,
        SPEECH_INTERVAL => settings.speech_interval_minutes.round() as i32,
        SPEECH_WIDTH => settings.speech_width.round() as i32,
        SPEECH_HEIGHT => settings.speech_height.round() as i32,
        SPEECH_X => settings.speech_text_x.round() as i32,
        SPEECH_Y => settings.speech_text_y.round() as i32,
        _ => unreachable!("slider field"),
    }
}

fn slider_label(id: i32, value: i32, allow_size: bool) -> String {
    if id == SCALE && !allow_size {
        "固定像素".to_owned()
    } else if matches!(
        id,
        FOCUS_MINUTES | BREAK_MINUTES | SPEECH_INTERVAL | FOCUS_REMINDER_MINUTES
    ) {
        format!("{value} 分钟")
    } else if id == FOLLOW_INTERVAL {
        format!("{value} ms")
    } else if (GROUP_FIRST..=GROUP_LAST).contains(&id) {
        value.to_string()
    } else if matches!(id, IDLE_DELAY | IDLE_INTERVAL | SLEEP_DELAY | AUTO_INTERVAL) {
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
    }
}

fn slider_enabled(settings: &Settings, allow_size: bool, id: i32) -> bool {
    match id {
        SCALE => allow_size && !settings.pet_size_locked,
        PRESS_SQUASH_COUNT | PRESS_WOBBLE_COUNT | PRESS_SQUASH_SPEED | PRESS_WOBBLE_SPEED
        | PRESS_COMBO_SPEED => settings.press_mode().is_some(),
        SNAP_DISTANCE => settings.edge_snap_enabled,
        FOLLOW_INTERVAL => settings.follow_mouse,
        SPEECH_INTERVAL => settings.speech_enabled,
        FOCUS_REMINDER_MINUTES => settings.focus_ending_reminder_enabled,
        SPEECH_WIDTH | SPEECH_HEIGHT => !settings.speech_size_locked,
        PEEK_VISIBLE | PEEK_TRIGGER => settings.auto_peek_enabled,
        PROXIMITY_RADIUS | PROXIMITY_AMPLITUDE => settings.proximity_reaction_enabled,
        IDLE_DELAY => settings.idle_state_enabled || settings.idle_actions_enabled,
        IDLE_INTERVAL => settings.idle_actions_enabled,
        SLEEP_DELAY => settings.idle_state_enabled,
        _ => true,
    }
}

fn checkbox_value(settings: &Settings, id: i32) -> bool {
    match id {
        SIZE_LOCK => settings.pet_size_locked,
        MIRROR => settings.mirrored,
        TURN => settings.mirror_on_move,
        HIDE_GEAR => settings.settings_button_hidden,
        SPEECH => settings.speech_enabled,
        KEEP_SPEECH => settings.speech_always_visible,
        SPEECH_SIZE_LOCK => settings.speech_size_locked,
        SPEECH_FOLLOW => settings.speech_follow_pet,
        SPEECH_POSITION_LOCK => settings.speech_position_locked,
        SNAP => settings.edge_snap_enabled,
        PIN => settings.bottom_pinned,
        THROUGH => settings.click_through,
        FOLLOW => settings.follow_mouse,
        PEEK => settings.auto_peek_enabled,
        PROXIMITY => settings.proximity_reaction_enabled,
        IDLE_ENABLED => settings.idle_state_enabled,
        IDLE_ACTIONS => settings.idle_actions_enabled,
        AUTO_ENABLED => settings.autonomy_enabled,
        VIDEO_WALK => settings.video_walk,
        IDLE_SNAP => settings.idle_snap_enabled,
        IDLE_WAKE => settings.idle_wake_on_input,
        RANDOM_SLEEP => settings.random_sleep,
        DREAM_TALK => settings.dream_talk,
        PRESS_HOLD => settings.press_squash_hold,
        PRESS_RANDOM => settings.press_random_enabled,
        PRESS_RANDOM_COUNT => settings.press_random_count_enabled,
        RETURN_EDGE => settings.drag_return_to_edge_enabled,
        DRAG_ELASTIC => settings.drag_elastic,
        DRAG_THROW => settings.drag_throw,
        THROW_GRAVITY => settings.throw_gravity,
        THROW_BOUNCE => settings.throw_bounce,
        IMPACT_FEEDBACK => settings.impact_feedback,
        AVATAR_DIRECT => settings.avatar_import_mode == AvatarMode::Direct,
        FOCUS_ENABLED => settings.focus_timer_enabled,
        FOCUS_NOTIFY => settings.focus_notify_windows,
        FOCUS_REMINDER => settings.focus_ending_reminder_enabled,
        RECYCLE_ENABLED => settings.recycle_drop_enabled,
        RECYCLE_DIRECT => settings.recycle_drop_skip_confirmation,
        _ => unreachable!("checkbox field"),
    }
}

fn layout_dpi(hwnd: HWND) -> u32 {
    let mut area = RECT::default();
    unsafe { GetClientRect(hwnd, &mut area) };
    // One effective scale for every page: switching pages must not resize the
    // whole window's controls. The shared minimum is the non-action layout.
    let fit = (area.right * 96 / pages::MIN_LAYOUT_WIDTH)
        .min(area.bottom * 96 / pages::MIN_LAYOUT_HEIGHT)
        .max(1) as u32;
    fit.min(unsafe { GetDpiForWindow(hwnd) }.max(1))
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
    named_font(dpi, size, weight, crate::font::DEFAULT_FAMILY)
}

fn named_font(dpi: u32, size: i32, weight: i32, name: &str) -> io::Result<Font> {
    let mut face = crate::scene::system_font(name);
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
        bubble_style_field, preview_layout_field, restored_top, slider_enabled, slider_value,
        FOLLOW_INTERVAL, IDLE_DELAY, MIRROR, PRESS_COUNT_MAX, PRESS_MODE, PRESS_SQUASH_COUNT,
        PRESS_SQUASH_SPEED, PRESS_WOBBLE_COUNT, RECYCLE_ENABLED, SCALE, SCALE_MAX, SCALE_MIN,
        SLIDERS, SNAP_DISTANCE, SPEECH_FOLLOW, SPEECH_INTERVAL, SPEECH_TEXT_COLOR, SPEECH_WIDTH,
        SQUASH, WANDER_MIN,
    };
    use crate::config::Settings;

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
    fn field_refresh_enables_sliders_from_their_toggles() {
        let mut settings = Settings::default();
        assert!(slider_enabled(&settings, true, SCALE));
        assert!(!slider_enabled(&settings, false, SCALE));
        settings.pet_size_locked = true;
        assert!(!slider_enabled(&settings, true, SCALE));
        assert!(slider_enabled(&settings, true, SPEECH_WIDTH));
        settings.speech_size_locked = true;
        assert!(!slider_enabled(&settings, true, SPEECH_WIDTH));
        assert!(!slider_enabled(&settings, true, SNAP_DISTANCE));
        settings.edge_snap_enabled = true;
        assert!(slider_enabled(&settings, true, SNAP_DISTANCE));
        assert!(slider_enabled(&settings, true, PRESS_SQUASH_SPEED));
        settings.press_squash_enabled = false;
        assert!(!slider_enabled(&settings, true, PRESS_SQUASH_SPEED));
        assert!(!slider_enabled(&settings, true, FOLLOW_INTERVAL));
        settings.follow_mouse = true;
        assert!(slider_enabled(&settings, true, FOLLOW_INTERVAL));
    }

    #[test]
    fn field_refresh_leaves_unrelated_previews_alone() {
        assert!(bubble_style_field(SPEECH_WIDTH));
        assert!(bubble_style_field(SPEECH_TEXT_COLOR));
        assert!(preview_layout_field(SCALE));
        assert!(preview_layout_field(MIRROR));
        assert!(preview_layout_field(PRESS_MODE));
        assert!(preview_layout_field(SPEECH_FOLLOW));
        for field in [
            SNAP_DISTANCE,
            RECYCLE_ENABLED,
            WANDER_MIN,
            IDLE_DELAY,
            SPEECH_INTERVAL,
        ] {
            assert!(!bubble_style_field(field));
            assert!(!preview_layout_field(field));
        }
    }

    #[test]
    fn list_rebuild_keeps_viewport_and_reveals_selection() {
        assert_eq!(restored_top(4, Some(6), 20, 5), 4);
        assert_eq!(restored_top(4, Some(2), 20, 5), 2);
        assert_eq!(restored_top(4, Some(12), 20, 5), 8);
        assert_eq!(restored_top(30, None, 20, 5), 19);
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
