use super::*;

pub(super) const NAV_FIRST: i32 = 70;
pub(super) const WELCOME: i32 = 141;
pub(super) const BRAND: i32 = 80;
pub(super) const CAPTION: i32 = 81;
pub(super) const HEADING: i32 = 82;
pub(super) const PREVIEW_LABEL: i32 = 83;
pub(super) const PREVIEW: i32 = 84;
const AVATAR_GROUP: i32 = 85;
const AMBIENT_LABEL: i32 = 86;
const CLICK_LABEL: i32 = 87;
const RECYCLE_NOTE: i32 = 88;
pub(super) const MATERIALS: i32 = 145;
pub(super) const FOCUS_PAGE: i32 = NAV_FIRST + 6;
pub(super) const APPEARANCE_PAGE: i32 = NAV_FIRST;
pub(super) const SPEECH_PAGE: i32 = NAV_FIRST + 2;

pub(super) const SIDEBAR_WIDTH: i32 = 146;
pub(super) const NAV_GROUPS: [(i32, &str); 3] = [(545, "角色"), (546, "桌面"), (547, "其他")];
const SLEEP: i32 = 74;
const WALK: i32 = 75;
const RECYCLE: i32 = 77;
const LINES: i32 = 78;
const SYSTEM: i32 = 79;
pub(super) const ADVANCED: i32 = 1705;
pub(super) const ACTION_BACK: i32 = 1706;
const VIEWS: &[(i32, &str, i32)] = &[
    (1701, "列表", ACTION_PAGE),
    (1702, "图库", gallery::PAGE),
    (1703, "批量", grid::PAGE),
    (1704, "联动", bindings::PAGE),
    (1801, "睡眠设置", SLEEP),
    (1802, "自主巡游", WALK),
    (1803, "对话框", SPEECH_PAGE),
    (1804, "台词", LINES),
    (1805, "专注计时", FOCUS_PAGE),
    (1806, "文件回收", RECYCLE),
    (1807, "系统设置", SYSTEM),
];
pub(super) fn section(page: i32) -> i32 {
    match page {
        gallery::PAGE | grid::PAGE | bindings::PAGE => ACTION_PAGE,
        AUTO_PAGE | THROW_PAGE | EMOTION_PAGE => grid::INTERACT,
        WALK => SLEEP,
        LINES => SPEECH_PAGE,
        RECYCLE => FOCUS_PAGE,
        _ => page,
    }
}
pub(super) fn view(id: i32) -> Option<i32> {
    VIEWS.iter().find(|v| v.0 == id).map(|v| v.2)
}

pub(super) const ACTION_LIBRARY_TITLE: i32 = 540;
const ACTION_LABEL_LABEL: i32 = 522;
pub(super) const ACTION_FOOT_X_LABEL: i32 = 543;
const ACTION_SCALE_LABEL: i32 = 524;
const ACTION_WEIGHT_LABEL: i32 = 525;
const ACTION_TRIGGER_LABEL: i32 = 526;
const ACTION_NEXT_LABEL: i32 = 527;
pub(super) const ACTION_FOOT_Y_LABEL: i32 = 544;
pub(super) const ACTION_EDITOR_TITLE: i32 = 541;
const SPEED_LABEL: i32 = ACTION_SPEED + 100;
const SPEED_VALUE: i32 = ACTION_SPEED + 200;
pub(super) const ACTION_NOTE: i32 = 548;
pub(super) const ACTION_PREVIEW_NAME: i32 = 549;
pub(super) const ACTION_PROGRESS: i32 = 550;
pub(super) const ACTION_TIME: i32 = 551;
pub(super) const ACTION_BG_WHITE: i32 = 552;
pub(super) const ACTION_BG_BLACK: i32 = 553;
pub(super) const ACTION_FOOTER: i32 = 554;

pub(super) const LABELS: [(i32, &str); 20] = [
    (BRAND, "TB 姬"),
    (CAPTION, "桌宠设置"),
    (HEADING, ""),
    (PREVIEW_LABEL, "即时预览"),
    (AVATAR_GROUP, "角色图片"),
    (AMBIENT_LABEL, "自定义随机台词（每行一条，最多 50 条）"),
    (CLICK_LABEL, "自定义点击台词（每行一条，最多 50 条）"),
    (
        RECYCLE_NOTE,
        "把文件或文件夹拖到角色上，送入 Windows 回收站。",
    ),
    (ACTION_LIBRARY_TITLE, "动作库"),
    (ACTION_EDITOR_TITLE, "动作设置"),
    (ACTION_LABEL_LABEL, "动作名称"),
    (ACTION_FOOT_X_LABEL, "脚点 X"),
    (ACTION_FOOT_Y_LABEL, "脚点 Y"),
    (ACTION_SCALE_LABEL, "缩放 %"),
    (ACTION_WEIGHT_LABEL, "权重"),
    (ACTION_TRIGGER_LABEL, "触发方式"),
    (ACTION_NEXT_LABEL, "后续动作"),
    (ACTION_PREVIEW_NAME, ""),
    (ACTION_NOTE, "管理内置和导入的动作，预览并调整播放设置。"),
    (ACTION_FOOTER, "TB 姬桌宠"),
];

struct Placement {
    id: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Control,
    Slider,
    Combo,
}

const fn control(id: i32, x: i32, y: i32, width: i32, height: i32) -> Placement {
    Placement {
        id,
        x,
        y,
        width,
        height,
        kind: Kind::Control,
    }
}

const fn slider(id: i32, x: i32, y: i32, width: i32) -> Placement {
    Placement {
        id,
        x,
        y,
        width,
        height: 25,
        kind: Kind::Slider,
    }
}

const fn combo(id: i32, y: i32) -> Placement {
    Placement {
        id,
        x: 185,
        y,
        width: 286,
        height: 178,
        kind: Kind::Combo,
    }
}

const INTERACTION: (&str, &[Placement]) = (
    "互动行为",
    &[
        combo(CLICK_MODE, 98),
        control(grid::CLICK_NAMES, 185, 134, 286, 37),
        control(grid::CHOOSE_CLICK, 185, 175, 286, 28),
        control(grid::MODE_HINT, 185, 145, 286, 55),
        control(IDLE_ACTIONS, 185, 216, 286, 25),
        slider(IDLE_DELAY, 185, 246, 286),
        slider(IDLE_INTERVAL, 185, 296, 286),
        control(grid::IDLE_NAMES, 185, 347, 286, 39),
        control(grid::CHOOSE_IDLE, 185, 390, 137, 28),
        control(AUTO_PAGE, 334, 390, 137, 28),
        control(THROW_PAGE, 185, 426, 90, 26),
        control(EMOTION_PAGE, 283, 426, 90, 26),
        control(INTERACTION_EVENTS_OPEN, 381, 426, 90, 26),
    ],
);
const PAGES: [(&str, &[Placement]); 10] = [
    (
        "外观",
        &[
            slider(SCALE, 185, 111, 286),
            control(SIZE_LOCK, 185, 167, 286, 29),
            control(MIRROR, 185, 200, 286, 29),
            control(TURN, 185, 233, 286, 29),
            control(HIDE_GEAR, 185, 260, 286, 23),
            control(AVATAR_GROUP, 185, 283, 286, 24),
            control(AVATAR_DIRECT, 185, 310, 286, 29),
            control(AVATAR_OPEN, 185, 348, 137, 30),
            control(AVATAR_RESET, 334, 348, 137, 30),
            control(ACTION_IMPORT, 185, 390, 286, 30),
        ],
    ),
    INTERACTION,
    (
        "对话框",
        &[
            control(KEEP_SPEECH, 185, 98, 137, 26),
            control(SPEECH_SIZE_LOCK, 334, 98, 137, 26),
            control(SPEECH_BACKGROUND, 185, 128, 137, 26),
            control(SPEECH_TEXT_COLOR, 334, 128, 137, 26),
            combo(SPEECH_FONT, 158),
            control(BACKGROUND_OPEN, 185, 187, 137, 27),
            control(BACKGROUND_RESET, 334, 187, 137, 27),
            control(FONT_OPEN, 185, 218, 137, 27),
            control(FONT_RESET, 334, 218, 137, 27),
            control(SPEECH_FOLLOW, 185, 249, 152, 24),
            control(SPEECH_POSITION_LOCK, 341, 249, 130, 24),
            slider(SPEECH_WIDTH, 185, 277, 137),
            slider(SPEECH_HEIGHT, 334, 277, 137),
            slider(SPEECH_X, 185, 328, 137),
            slider(SPEECH_Y, 334, 328, 137),
            slider(OPACITY, 185, 379, 286),
        ],
    ),
    (
        "桌面行为",
        &[
            control(PIN, 185, 99, 137, 26),
            control(SNAP, 334, 99, 137, 26),
            control(THROUGH, 185, 128, 137, 26),
            control(FOLLOW, 334, 128, 137, 26),
            control(RETURN_EDGE, 185, 166, 137, 28),
            slider(SNAP_DISTANCE, 334, 158, 137),
            slider(FOLLOW_INTERVAL, 185, 207, 286),
            control(PEEK, 185, 255, 286, 26),
            slider(PEEK_VISIBLE, 185, 282, 137),
            slider(PEEK_TRIGGER, 334, 282, 137),
            control(PROXIMITY, 185, 331, 286, 26),
            combo(PROXIMITY_MODE, 358),
            slider(PROXIMITY_RADIUS, 185, 397, 137),
            slider(PROXIMITY_AMPLITUDE, 334, 397, 137),
        ],
    ),
    (
        "睡眠设置",
        &[
            control(IDLE_ENABLED, 185, 106, 286, 28),
            slider(SLEEP_DELAY, 185, 150, 286),
            control(IDLE_SNAP, 185, 212, 286, 28),
            control(IDLE_WAKE, 185, 252, 286, 28),
            control(RANDOM_SLEEP, 185, 292, 286, 28),
            control(DREAM_TALK, 185, 332, 286, 28),
            control(grid::SLEEP_NOTE, 185, 374, 286, 78),
        ],
    ),
    (
        "自主巡游",
        &[
            control(WANDER_ENABLED, 185, 100, 286, 26),
            combo(WANDER_MODE, 137),
            combo(WANDER_EDGE, 174),
            control(WANDER_CONTINUOUS, 185, 208, 286, 26),
            combo(WANDER_DURATION, 244),
            slider(WANDER_MIN, 185, 289, 137),
            slider(WANDER_MAX, 334, 289, 137),
            slider(WANDER_DISTANCE, 185, 342, 137),
            slider(WANDER_MOVEMENT, 334, 342, 137),
            slider(WANDER_PAUSE, 185, 395, 137),
            control(VIDEO_WALK, 334, 399, 137, 28),
        ],
    ),
    (
        "专注计时",
        &[
            control(FOCUS_ENABLED, 185, 98, 286, 26),
            control(FOCUS_NOTIFY, 185, 128, 286, 26),
            slider(FOCUS_MINUTES, 185, 162, 137),
            slider(BREAK_MINUTES, 334, 162, 137),
            combo(FOCUS_PRESET, 213),
            control(FOCUS_SAVE_PRESET, 185, 243, 137, 26),
            control(FOCUS_REMINDER, 334, 243, 137, 26),
            slider(FOCUS_REMINDER_MINUTES, 185, 274, 137),
            control(FOCUS_PRESET_STATUS, 334, 274, 137, 44),
            control(FOCUS_STATUS, 185, 326, 286, 26),
            control(FOCUS_BUTTONS[0], 185, 358, 88, 30),
            control(FOCUS_BUTTONS[1], 282, 358, 92, 30),
            control(FOCUS_BUTTONS[2], 383, 358, 88, 30),
            control(BREAK_NUDGE, 185, 396, 286, 28),
            control(REMINDERS_OPEN, 185, 431, 286, 28),
        ],
    ),
    (
        "文件回收",
        &[
            control(RECYCLE_ENABLED, 185, 106, 286, 29),
            control(RECYCLE_DIRECT, 185, 143, 286, 29),
            control(RECYCLE_NOTE, 185, 193, 286, 48),
        ],
    ),
    (
        "台词",
        &[
            control(SPEECH, 185, 100, 164, 28),
            control(bindings::PAGE, 355, 100, 116, 28),
            slider(SPEECH_INTERVAL, 185, 137, 286),
            control(AMBIENT_LABEL, 185, 194, 286, 20),
            control(CUSTOM_LINES, 185, 216, 286, 78),
            control(CUSTOM_LINES_STATUS, 185, 296, 286, 28),
            control(CLICK_LABEL, 185, 326, 286, 20),
            control(CLICK_LINES, 185, 348, 286, 78),
            control(CLICK_LINES_STATUS, 185, 428, 286, 28),
        ],
    ),
    (
        "系统",
        &[
            control(LAUNCH_AT_LOGIN, 185, 97, 286, 24),
            control(FULL_SCREEN_HIDE, 185, 122, 286, 24),
            control(RESUME_GREETING, 185, 147, 286, 24),
            control(BATTERY_REACTIONS, 185, 172, 286, 24),
            control(QUIET, 185, 197, 286, 24),
            combo(HOTKEY_FIELDS[0], 224),
            combo(HOTKEY_FIELDS[1], 252),
            combo(HOTKEY_FIELDS[2], 280),
            combo(HOTKEY_FIELDS[3], 308),
            control(HOTKEY_STATUS, 185, 337, 286, 34),
            control(BACKUP_EXPORT, 185, 374, 89, 27),
            control(BACKUP_RESTORE, 283, 374, 89, 27),
            control(DIAGNOSTICS_EXPORT, 382, 374, 89, 27),
            control(PRESETS_OPEN, 185, 404, 137, 27),
            control(UPDATE_CHECK, 334, 404, 137, 27),
            control(SYSTEM_STATUS, 185, 434, 286, 34),
        ],
    ),
];

const ACTION_TITLE: &str = "动作中心";

pub(super) fn setting_location(field: i32) -> Option<(i32, &'static str)> {
    PAGES.iter().enumerate().find_map(|(i, (name, items))| {
        items
            .iter()
            .any(|item| item.id == field)
            .then_some((NAV_FIRST + i as i32, *name))
    })
}
const ACTION_CONTROLS: &[i32] = &[
    ACTION_LIBRARY_TITLE,
    ACTION_SELECT,
    ACTION_SCROLL,
    ACTION_PAGE_IMPORT,
    ACTION_PACK_IN,
    ACTION_PACK_OUT,
    ACTION_HISTORY_OPEN,
    ACTION_EDITOR_TITLE,
    ACTION_ID,
    ACTION_LABEL_LABEL,
    ACTION_LABEL,
    ACTION_TRIGGER_LABEL,
    ACTION_TRIGGER,
    ACTION_WEIGHT_LABEL,
    ACTION_WEIGHT,
    ACTION_NEXT_LABEL,
    ACTION_NEXT,
    ACTION_ENABLED,
    SPEED_LABEL,
    ACTION_SPEED,
    SPEED_VALUE,
    ACTION_FOOT_X_LABEL,
    ACTION_FOOT_X,
    ACTION_FOOT_Y_LABEL,
    ACTION_FOOT_Y,
    ACTION_SCALE_LABEL,
    ACTION_SCALE,
    ACTION_NO_MIRROR,
    ACTION_REMOVE,
    ACTION_APPLY,
    ACTION_PREVIEW,
    ACTION_BG,
    ACTION_BG_WHITE,
    ACTION_BG_BLACK,
    ACTION_REFERENCE,
    ACTION_GROUP,
    ACTION_SEAM,
    ACTION_SEAM_PREV,
    ACTION_SEAM_NEXT,
    ACTION_QUERY_LABEL,
    ACTION_QUERY,
    ACTION_FILTER,
    ACTION_FAVORITE,
    ACTION_PREVIEW_NAME,
    ACTION_PROGRESS,
    ACTION_TIME,
    ACTION_NOTE,
    ACTION_FOOTER,
];

pub(super) const NAV: [i32; 10] = [
    APPEARANCE_PAGE,
    ACTION_PAGE,
    grid::INTERACT,
    COMPANION_PAGE,
    73,
    SLEEP,
    SPEECH_PAGE,
    FOCUS_PAGE,
    SYSTEM,
    WELCOME,
];
const NAV_GROUPS_COUNTS: [usize; 3] = [4, 3, 3];

pub(super) fn titles() -> impl Iterator<Item = (i32, &'static str)> {
    NAV.into_iter()
        .zip([
            "外观",
            ACTION_TITLE,
            "互动行为",
            "陪伴中心",
            "桌面行为",
            "生活状态",
            "对话与台词",
            "实用功能",
            "系统",
            "使用指南",
        ])
        .chain(VIEWS.iter().map(|&(id, label, _)| (id, label)))
        .chain([(ADVANCED, "画面与脚点  ›"), (ACTION_BACK, "")])
}

impl Placement {
    fn parts(&self, mut visit: impl FnMut(i32, i32, i32, i32, i32)) {
        let Self {
            id,
            x,
            y,
            width,
            height,
            kind,
        } = *self;
        match kind {
            Kind::Control => visit(id, x, y, width, height),
            Kind::Slider => {
                let value_width = if width < 135 { 42 } else { 57 };
                visit(id + 100, x, y, width - value_width, 22);
                visit(id + 200, x + width - value_width, y, value_width, 22);
                visit(id, x, y + 22, width, height);
            }
            Kind::Combo => {
                visit(id + 100, x, y + 3, 105, 25);
                visit(id, x + 105, y, width - 105, height);
            }
        }
    }
}

pub(super) fn show(hwnd: HWND, selected: i32) {
    unsafe {
        let previous = SetWindowLongPtrW(hwnd, 0, selected as isize) as i32;
        let set_visible = |id, visible| {
            let control = GetDlgItem(hwnd, id);
            let shown = GetWindowLongPtrW(control, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            if shown != visible {
                SetWindowPos(
                    control,
                    ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_NOREDRAW
                        | if visible {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
            }
        };
        let show = |id, visible| {
            set_visible(id, visible);
            if let Some(button) = help::inline(id) {
                set_visible(button, visible);
            }
        };
        let browsing = matches!(selected, WELCOME | manual::SEARCH);
        show(manual::HELP, !browsing);
        show(manual::SWITCH, browsing);
        if browsing {
            let title = if selected == WELCOME {
                "使用指南"
            } else {
                "搜索设置"
            };
            SetWindowTextW(GetDlgItem(hwnd, HEADING), window::wide(title).as_ptr());
        } else if matches!(previous, WELCOME | manual::SEARCH | 0) {
            for id in manual::FIRST..manual::END {
                show(id, false);
            }
        }
        help::update(hwnd, selected);
        for (index, (title, placements)) in PAGES.iter().enumerate() {
            show_page(
                hwnd,
                selected,
                NAV_FIRST + index as i32,
                (*title, *placements),
                &show,
            );
        }
        let interaction = selected == grid::INTERACT;
        let mode = SendMessageW(GetDlgItem(hwnd, CLICK_MODE), CB_GETCURSEL, 0, 0);
        use crate::config::ClickMode;
        let press = interaction
            && (mode == ClickMode::Press as isize
                || mode == ClickMode::Mixed as isize
                || mode == ClickMode::Together as isize);
        let random = interaction
            && (mode == ClickMode::Random as isize
                || mode == ClickMode::Mixed as isize
                || mode == ClickMode::Together as isize);
        show(grid::CLICK_NAMES, random);
        show(grid::CHOOSE_CLICK, random);
        show(grid::MODE_HINT, interaction && !random);
        if interaction && !random {
            let hint = if press {
                "在右侧选择 Q 弹、不倒翁或组合，调整次数和速率。"
            } else {
                "点击动画已关闭。点击台词和拖动仍可使用。"
            };
            SetWindowTextW(
                GetDlgItem(hwnd, grid::MODE_HINT),
                window::wide(hint).as_ptr(),
            );
        }
        press_controls(MIN_LAYOUT_WIDTH, |id, _, _, _, _| show(id, press));
        let actions = selected == ACTION_PAGE;
        let table = selected == grid::PAGE;
        let gallery = selected == gallery::PAGE;
        for &(id, _, target) in VIEWS {
            show(id, section(selected) == section(target));
        }
        let expanded = GetWindowLongPtrW(GetDlgItem(hwnd, ADVANCED), GWLP_USERDATA) != 0;
        show(ADVANCED, actions);
        let back = actions && GetWindowLongPtrW(GetDlgItem(hwnd, ACTION_BACK), GWLP_USERDATA) != 0;
        show(ACTION_BACK, back);
        for &id in ACTION_CONTROLS {
            show(
                id,
                actions
                    && match id {
                        ACTION_FOOT_X_LABEL | ACTION_FOOT_Y_LABEL | ACTION_SCALE_LABEL
                        | ACTION_FOOT_X | ACTION_FOOT_Y | ACTION_SCALE | ACTION_NO_MIRROR => {
                            expanded
                        }
                        ACTION_TRIGGER_LABEL | ACTION_WEIGHT_LABEL | ACTION_TRIGGER
                        | ACTION_WEIGHT => !expanded,
                        _ => true,
                    }
                    || (table || gallery)
                        && matches!(id, ACTION_QUERY | ACTION_QUERY_LABEL | ACTION_FILTER),
            );
        }
        show(ACTION_NOTE, actions && !back);
        for id in (grid::FIRST..grid::END).chain(grid::BATCH_FIRST..grid::BATCH_END) {
            if table || previous == grid::PAGE || !grid::is_row(id) {
                show(id, table);
            }
        }
        for id in gallery::FIRST..gallery::END {
            show(id, gallery && id >= gallery::STATUS);
        }
        let linking = selected == bindings::PAGE;
        binding_controls(MIN_LAYOUT_WIDTH, |id, _, _, _, _| show(id, linking));
        if linking {
            SetWindowTextW(GetDlgItem(hwnd, HEADING), window::wide("动作联动").as_ptr());
        }
        let activity = selected == AUTO_PAGE;
        show(AUTO_GRID, table);
        activity_controls(MIN_LAYOUT_WIDTH, |id, _, _, _, _| show(id, activity));
        if activity {
            SetWindowTextW(
                GetDlgItem(hwnd, HEADING),
                window::wide("自主活动与分类").as_ptr(),
            );
        }
        let throw = selected == THROW_PAGE;
        throw_controls(MIN_LAYOUT_WIDTH, |id, _, _, _, _| show(id, throw));
        if throw {
            SetWindowTextW(
                GetDlgItem(hwnd, HEADING),
                window::wide("拖拽与甩抛").as_ptr(),
            );
        }
        let emotion = selected == EMOTION_PAGE;
        emotion_controls(MIN_LAYOUT_WIDTH, |id, _, _, _, _| show(id, emotion));
        if emotion {
            SetWindowTextW(GetDlgItem(hwnd, HEADING), window::wide("情绪互动").as_ptr());
        }
        let companion = selected == COMPANION_PAGE;
        companion_controls(MIN_LAYOUT_WIDTH, MIN_LAYOUT_HEIGHT, |id, _, _, _, _| {
            show(id, companion);
        });
        if companion {
            SetWindowTextW(GetDlgItem(hwnd, HEADING), window::wide("陪伴中心").as_ptr());
            update_birthday_error(hwnd);
        }
        let preview = !browsing
            && !gallery
            && !table
            && !press
            && !activity
            && !throw
            && !emotion
            && !companion
            && !linking;
        show(MATERIALS, preview && !actions);
        show(PREVIEW_LABEL, preview);
        show(PREVIEW, preview);
        if gallery || table {
            SetWindowTextW(
                GetDlgItem(hwnd, HEADING),
                window::wide(ACTION_TITLE).as_ptr(),
            );
        }
        let preview_title = if actions {
            SetWindowTextW(
                GetDlgItem(hwnd, HEADING),
                window::wide(ACTION_TITLE).as_ptr(),
            );
            "预览"
        } else {
            "即时预览"
        };
        SetWindowTextW(
            GetDlgItem(hwnd, PREVIEW_LABEL),
            window::wide(preview_title).as_ptr(),
        );
        show(
            MEDIA_STATUS,
            matches!(selected, APPEARANCE_PAGE | SPEECH_PAGE | ACTION_PAGE),
        );
    }
}

fn show_page(
    hwnd: HWND,
    selected: i32,
    id: i32,
    (title, placements): (&str, &[Placement]),
    show: &impl Fn(i32, bool),
) {
    let active = id == selected;
    for placement in placements {
        placement.parts(|id, _, _, _, _| {
            let available = !FOCUS_BUTTONS.contains(&id)
                || unsafe { GetWindowLongPtrW(GetDlgItem(hwnd, id), GWLP_USERDATA) != 0 };
            show(id, active && available);
        });
    }
    if active {
        unsafe { SetWindowTextW(GetDlgItem(hwnd, HEADING), window::wide(title).as_ptr()) };
    }
}

const CONTENT_LEFT: i32 = SIDEBAR_WIDTH + 12;
const CONTENT_TOP: i32 = 70;
const CONTENT_MARGIN: i32 = 12;
const GAP: i32 = 8;
const GAP_MIN: i32 = 2;
const GAP_MAX: i32 = 16;
const LABEL_HEIGHT: i32 = 15;
const COMBO_HEIGHT: i32 = FIELD_HEIGHT + 8 * COMBO_ROW_HEIGHT + 4;
const ACTION_NEXT_HEIGHT: i32 = FIELD_HEIGHT + 11 * COMBO_ROW_HEIGHT + 4;
pub(super) const MIN_LAYOUT_WIDTH: i32 = 756;
pub(super) const MIN_LAYOUT_HEIGHT: i32 = 482;
const WIDE_CARDS: i32 = MIN_LAYOUT_WIDTH;
const WIDE_INSET: i32 = 8;
const COMPACT_INSET: i32 = 8;
const PAGE_CARD_TOP: i32 = 91;
const PAGE_CARD_BOTTOM_MARGIN: i32 = 14;
const PAGE_SETTINGS_LEFT: i32 = 166;
const PAGE_SETTINGS_RIGHT: i32 = 490;
const PAGE_PREVIEW_LEFT: i32 = 500;
const PAGE_PREVIEW_INSET: i32 = 11;
const PAGE_PREVIEW_GAP: i32 = 5;
const PAGE_MATERIALS_HEIGHT: i32 = 54;
const PAGE_MEDIA_HEIGHT: i32 = 36;
const PAGE_MEDIA_BOTTOM: i32 = 38;
const FOOTER_HEIGHT: i32 = 18;
const FOOTER_GAP: i32 = 8;
const BOTTOM_MARGIN: i32 = 6;
const MIN_WIDE_LIBRARY: i32 = 152;
const MIN_WIDE_EDITOR: i32 = 244;
const MIN_SHORT_LIBRARY: i32 = 148;
const MIN_SHORT_PREVIEW: i32 = 110;
const MIN_SHORT_EDITOR: i32 = 150;
const COMPACT_LEFT_PERCENT: i32 = 43;
const LIBRARY_SPLIT_PERCENT: i32 = 42;
const LIBRARY_MIN_HEIGHT: i32 = 154;
const LIBRARY_MAX_HEIGHT: i32 = 200;
const SEARCH_LABEL_WIDTH: i32 = 58;
const SEARCH_GAP: i32 = 4;
const SEARCH_MIN_EDIT: i32 = 70;
const SEARCH_MIN_FILTER: i32 = 48;
const SEARCH_MAX_FILTER: i32 = 94;
const SEARCH_INLINE_MIN: i32 =
    SEARCH_LABEL_WIDTH + 2 * SEARCH_GAP + SEARCH_MIN_EDIT + SEARCH_MIN_FILTER;
const PREVIEW_LABEL_MIN: i32 = 58;
const PREVIEW_NAME_MIN: i32 = 36;
const PREVIEW_ROW: i32 = 20;
const PREVIEW_IMAGE_MIN: i32 = 60;
const PREVIEW_PAD: i32 = 4;
const PREVIEW_TIGHT_PAD: i32 = 2;
const PREVIEW_STEP: i32 = 48;
const PLAY_WIDTH: i32 = 60;
const TIME_WIDTH: i32 = 40;
const PROGRESS_HEIGHT: i32 = 6;
const PROGRESS_MIN: i32 = 40;
const MIRROR_HEIGHT: i32 = 20;
const BUTTON_HEIGHT: i32 = 24;
const STACK_BUTTON_HEIGHT: i32 = 22;
const EDITOR_BUTTON_STACK: i32 = 220;
const EDITOR_STACK_TOGGLE: i32 = 170;
const COMPACT_BUTTON_HEIGHT: i32 = 20;
const COMPACT_BUTTON_GAP: i32 = 3;

pub(super) fn action_row_height(width: i32) -> i32 {
    if width < WIDE_CARDS {
        32
    } else if width >= 940 {
        48
    } else {
        38
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Compact,
    Wide,
    Short,
}

pub(super) struct ActionCards {
    pub library: RECT,
    pub editor: RECT,
    pub preview: RECT,
    pub mode: Mode,
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn card_inset(mode: Mode) -> i32 {
    if mode == Mode::Wide {
        WIDE_INSET
    } else {
        COMPACT_INSET
    }
}

fn cards_bottom(height: i32) -> i32 {
    height - FOOTER_HEIGHT - FOOTER_GAP - BOTTOM_MARGIN
}

fn footer_top(height: i32) -> i32 {
    height - FOOTER_HEIGHT - BOTTOM_MARGIN
}

fn preview_header_height(width: i32) -> i32 {
    if width >= PREVIEW_LABEL_MIN + PREVIEW_PAD + PREVIEW_NAME_MIN {
        PREVIEW_ROW
    } else {
        2 * PREVIEW_ROW
    }
}

fn preview_step(width: i32) -> i32 {
    if width < 2 * (PREVIEW_STEP + 64) + 3 * PREVIEW_PAD {
        38
    } else {
        PREVIEW_STEP
    }
}

fn preview_button_rows(width: i32) -> i32 {
    if width >= 2 * (preview_step(width) + 46) + 3 * PREVIEW_PAD {
        1
    } else if width >= 2 * 46 + PREVIEW_PAD {
        2
    } else {
        4
    }
}

fn preview_transport_rows(width: i32) -> i32 {
    if width >= PLAY_WIDTH + PROGRESS_MIN + TIME_WIDTH + 2 * PREVIEW_PAD {
        1
    } else {
        3
    }
}

fn preview_background_rows(width: i32) -> i32 {
    if width >= 3 * PREVIEW_STEP + 2 * PREVIEW_PAD {
        1
    } else {
        3
    }
}

fn preview_controls_height(width: i32, pad: i32) -> i32 {
    let buttons = match preview_button_rows(width) {
        1 => PREVIEW_ROW,
        2 => 2 * PREVIEW_ROW + pad,
        _ => 4 * PREVIEW_ROW + 3 * pad,
    };
    let transport = if preview_transport_rows(width) == 1 {
        PREVIEW_ROW
    } else {
        2 * PREVIEW_ROW + PROGRESS_HEIGHT + 2 * pad
    };
    let backgrounds = if preview_background_rows(width) == 1 {
        PREVIEW_ROW
    } else {
        3 * PREVIEW_ROW + 2 * pad
    };
    buttons + transport + backgrounds + PREVIEW_ROW + 3 * pad
}

fn preview_geometry(width: i32, height: i32) -> (i32, i32, i32) {
    if width <= 0 || height <= 0 {
        return (PREVIEW_ROW, PREVIEW_PAD, 0);
    }
    let header = preview_header_height(width);
    let mut pad = PREVIEW_PAD;
    let mut image = height - header - preview_controls_height(width, pad) - 2 * pad;
    if image < PREVIEW_IMAGE_MIN {
        pad = PREVIEW_TIGHT_PAD;
        image = height - header - preview_controls_height(width, pad) - 2 * pad;
    }
    (header, pad, image.max(0))
}

fn preview_image(card: RECT, inset: i32) -> i32 {
    preview_geometry(
        card.right - card.left - 2 * inset,
        card.bottom - card.top - 2 * inset,
    )
    .2
}

fn library_list_top(card: RECT, inset: i32) -> i32 {
    let width = card.right - card.left - 2 * inset;
    let search = if width >= SEARCH_INLINE_MIN {
        FIELD_HEIGHT + SEARCH_GAP
    } else {
        2 * FIELD_HEIGHT + 2 * SEARCH_GAP
    };
    card.top + inset + 22 + search
}

fn library_list_height(card: RECT, inset: i32) -> i32 {
    let width = card.right - card.left - 2 * inset;
    let pack = if width < 140 { 40 } else { 20 };
    card.bottom - inset - pack - 4 - library_list_top(card, inset)
}

fn cards_have_two_rows(card: RECT, inset: i32, width: i32) -> bool {
    library_list_height(card, inset) >= 2 * action_row_height(width)
}

pub(super) fn action_cards(width: i32, height: i32) -> ActionCards {
    let left = CONTENT_LEFT;
    let top = CONTENT_TOP;
    let right = width - CONTENT_MARGIN;
    let bottom = cards_bottom(height);
    let available = right - left;

    if width >= WIDE_CARDS {
        let usable = available - 2 * GAP;
        let library_width = (usable * 26 / 100).max(MIN_WIDE_LIBRARY);
        let editor_width = (usable * 36 / 100).max(MIN_WIDE_EDITOR);
        let editor_left = right - editor_width;
        let library = rect(left, top, left + library_width, bottom);
        let preview = rect(library.right + GAP, top, editor_left - GAP, bottom);
        if preview_image(preview, WIDE_INSET) >= PREVIEW_IMAGE_MIN
            && cards_have_two_rows(library, WIDE_INSET, width)
        {
            return ActionCards {
                library,
                editor: rect(editor_left, top, editor_left + editor_width, bottom),
                preview,
                mode: Mode::Wide,
            };
        }
    } else {
        let content = bottom - top;
        let library_width = (available - GAP) * COMPACT_LEFT_PERCENT / 100;
        let library_height =
            (content * LIBRARY_SPLIT_PERCENT / 100).clamp(LIBRARY_MIN_HEIGHT, LIBRARY_MAX_HEIGHT);
        let library = rect(left, top, left + library_width, top + library_height);
        let preview = rect(
            left,
            top + library_height + GAP,
            left + library_width,
            bottom,
        );
        if preview_image(preview, COMPACT_INSET) >= PREVIEW_IMAGE_MIN
            && cards_have_two_rows(library, COMPACT_INSET, width)
        {
            return ActionCards {
                library,
                editor: rect(left + library_width + GAP, top, right, bottom),
                preview,
                mode: Mode::Compact,
            };
        }
    }
    short_cards(left, top, right, bottom)
}

fn short_cards(left: i32, top: i32, right: i32, bottom: i32) -> ActionCards {
    let usable = (right - left) - 2 * GAP;
    let library_width = (usable * 24 / 100).max(MIN_SHORT_LIBRARY);
    let preview_width = (usable * 28 / 100).max(MIN_SHORT_PREVIEW);
    let editor_width = (usable - library_width - preview_width).max(MIN_SHORT_EDITOR);
    let editor_left = left + library_width + GAP;
    ActionCards {
        library: rect(left, top, left + library_width, bottom),
        editor: rect(editor_left, top, editor_left + editor_width, bottom),
        preview: rect(right - preview_width, top, right, bottom),
        mode: Mode::Short,
    }
}

/// Bounds shared by the non-action pages and the cards painted behind them.
/// The preview card reaches the same right margin as the action page, so
/// widening the window grows the preview instead of leaving a blank strip.
pub(super) struct PageCards {
    pub(super) settings: RECT,
    pub(super) preview: RECT,
}

pub(super) fn page_cards(width: i32, height: i32) -> PageCards {
    let bottom = (height - PAGE_CARD_BOTTOM_MARGIN).max(PAGE_CARD_TOP + 1);
    PageCards {
        settings: rect(
            PAGE_SETTINGS_LEFT,
            PAGE_CARD_TOP,
            PAGE_SETTINGS_RIGHT.min(width - CONTENT_MARGIN),
            bottom,
        ),
        preview: rect(
            PAGE_PREVIEW_LEFT,
            PAGE_CARD_TOP,
            width - CONTENT_MARGIN,
            bottom,
        ),
    }
}

fn emotion_controls(width: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let x = PAGE_PREVIEW_LEFT + 16;
    let w = (width.max(MIN_LAYOUT_WIDTH) - CONTENT_MARGIN - x - 16).min(420);
    for item in [
        control(EMOTION_ENABLED, 185, 99, 286, 26),
        control(EMOTION_CLICKS, 185, 131, 286, 26),
        control(EMOTION_PET, 185, 163, 286, 26),
        control(EMOTION_ZONES, 185, 195, 286, 26),
        control(EMOTION_DRAG, 185, 227, 286, 26),
        control(EMOTION_AUTO, 185, 259, 286, 26),
        control(EMOTION_LINES, 185, 291, 286, 26),
        control(EMOTION_BACK, 185, 327, 137, 28),
        control(EMOTION_NOTE, x, 99, w, 104),
    ] {
        item.parts(&mut place);
    }
}

fn companion_controls(width: i32, height: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let width = width.max(MIN_LAYOUT_WIDTH);
    let height = height.max(MIN_LAYOUT_HEIGHT);
    let cards = page_cards(width, height);

    let x = 185;
    let w = 286;
    let bottom = cards.settings.bottom - 12;
    let clear_y = bottom - 28;
    let switches = [
        ROUTINE_ENABLED,
        STATS_ENABLED,
        NAME_ON,
        RICH_ON,
        RETURN_ON,
        HOLIDAY_ON,
        BIRTH_ON,
        ANNIV_ON,
    ];
    let switch_height = 26;
    let input_block = 57;
    let switch_gap = ((clear_y - 10 - 99 - (switches.len() as i32 * switch_height + input_block))
        / switches.len() as i32)
        .clamp(4, 14);
    let mut y = 99;
    for id in switches {
        place(id, x, y, w, switch_height);
        y += switch_height + switch_gap;
    }
    let half = (w - 12) / 2;
    let birth_x = x + half + 12;
    place(COMPANION_NAME_LABEL, x, y, half, 15);
    place(COMPANION_BIRTH_LABEL, birth_x, y, half, 15);
    let edit_y = y + 17;
    place(NAME_EDIT, x, edit_y, half, FIELD_HEIGHT);
    place(BIRTH_EDIT, birth_x, edit_y, half, FIELD_HEIGHT);
    place(COMPANION_BIRTH_ERROR, x, edit_y + FIELD_HEIGHT + 2, w, 16);
    place(STATS_CLEAR, x, clear_y, 137, 28);

    let rx = PAGE_PREVIEW_LEFT + 16;
    let rw = (width - CONTENT_MARGIN - rx - 16).min(420);
    let right_bottom = cards.preview.bottom - 12;
    let note_height = if rw < 300 { 72 } else { 40 };
    let note_y = right_bottom - note_height;
    place(COMPANION_ROUTINE_TITLE, rx, 99, rw, 18);
    place(COMPANION_ROUTINE, rx, 118, rw, 78);
    place(COMPANION_STATS_TITLE, rx, 200, rw, 18);
    place(COMPANION_STATS, rx, 220, rw, note_y - 6 - 220);
    place(COMPANION_NOTE, rx, note_y, rw, note_height);
}

pub(super) fn update_birthday_error(hwnd: HWND) {
    let edit = unsafe { GetDlgItem(hwnd, BIRTH_EDIT) };
    let status = unsafe { GetDlgItem(hwnd, COMPANION_BIRTH_ERROR) };
    let len = unsafe { GetWindowTextLengthW(edit) };
    let mut units = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(edit, units.as_mut_ptr(), len + 1) };
    let text = String::from_utf16_lossy(&units[..copied as usize]);
    let message = if !text.is_empty() && !crate::calendar::valid_birthday(&text) {
        "格式应为 MM-DD，尚未保存"
    } else {
        ""
    };
    unsafe { SetWindowTextW(status, window::wide(message).as_ptr()) };
}

fn throw_controls(width: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let x = PAGE_PREVIEW_LEFT + 16;
    let w = (width.max(MIN_LAYOUT_WIDTH) - CONTENT_MARGIN - x - 16).min(420);
    for item in [
        control(DRAG_ELASTIC, 185, 99, 286, 26),
        control(DRAG_THROW, 185, 129, 286, 26),
        control(THROW_GRAVITY, 185, 168, 286, 26),
        control(THROW_BOUNCE, 185, 198, 286, 26),
        control(IMPACT_FEEDBACK, 185, 228, 286, 26),
        control(THROW_BACK, 185, 268, 137, 28),
        control(THROW_NOTE, x, 98, w, 96),
    ] {
        item.parts(&mut place);
    }
}

fn binding_controls(width: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let x = PAGE_PREVIEW_LEFT + 16;
    let w = (width.max(MIN_LAYOUT_WIDTH) - CONTENT_MARGIN - x - 16).min(420);
    place(bindings::TITLE, 185, 98, 286, 24);
    place(bindings::EVENTS_TITLE, x, 98, w, 24);
    for (id, _) in bindings::combos() {
        if id < bindings::FIRST_EVENT {
            let i = id - bindings::AMBIENT;
            let y = 133 + i * 37 + (i / 2) * 15;
            place(id + 100, 185, y + 3, 74, 25);
            place(id, 259, y, 212, 178);
        } else {
            let y = 133 + (id - bindings::FIRST_EVENT) * 40;
            place(id + 100, x, y + 3, 99, 25);
            place(id, x + 99, y, w - 99, 178);
        }
    }
    place(bindings::HELP, 185, 306, 286, 108);
    place(bindings::BACK, 185, 425, 136, 28);
}

fn activity_controls(width: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let x = PAGE_PREVIEW_LEFT + 16;
    let w = (width.max(MIN_LAYOUT_WIDTH) - CONTENT_MARGIN - x - 16).min(420);
    for item in [
        control(AUTO_ENABLED, 185, 96, 286, 26),
        control(AUTO_QUIET, 185, 128, 90, 26),
        control(AUTO_NORMAL, 283, 128, 90, 26),
        control(AUTO_LIVELY, 381, 128, 90, 26),
        slider(AUTO_INTERVAL, 185, 162, 286),
        combo(AUTO_PICK, 212),
        combo(AUTO_CATEGORY, 245),
        combo(AUTO_PERIOD, 278),
        combo(AUTO_FESTIVAL, 311),
        control(AUTO_INCLUDE, 185, 344, 145, 26),
        control(AUTO_BACK, 338, 344, 133, 27),
        slider(AUTO_COOL, 185, 373, 286),
        control(AUTO_STATUS, 185, 421, 286, 42),
        control(AUTO_TITLE, x, 98, w, 24),
        control(AUTO_HELP, x, 122, w, 46),
        control(AUTO_PAIRS, x, 436, w, 26),
    ] {
        item.parts(&mut place);
    }
    for i in 0..6 {
        let mut group = slider(GROUP_FIRST + i, x, 168 + i * 44, w);
        group.height = 22;
        group.parts(&mut place);
    }
}

fn press_controls(width: i32, mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    let inset = if width < 790 { 8 } else { 12 };
    let left = PAGE_PREVIEW_LEFT + inset;
    let span = (width.max(MIN_LAYOUT_WIDTH) - CONTENT_MARGIN - left - inset).min(420);
    let half = (span - 6) / 2;
    let right = left + half + 6;
    place(PRESS_MODE + 100, left, 101, 72, 25);
    place(PRESS_MODE, left + 72, 98, span - 72, 178);
    for item in [
        slider(SQUASH, left, 140, span),
        control(PRESS_HOLD, left, 191, span, 26),
        control(PRESS_RANDOM, left, 223, half, 26),
        control(PRESS_RANDOM_COUNT, right, 223, half, 26),
        slider(PRESS_SQUASH_COUNT, left, 258, half),
        slider(PRESS_SQUASH_SPEED, right, 258, half),
        slider(PRESS_WOBBLE_COUNT, left, 314, half),
        slider(PRESS_WOBBLE_SPEED, right, 314, half),
        slider(PRESS_COMBO_SPEED, left, 370, span),
    ] {
        item.parts(&mut place);
    }
}

pub(super) fn layout_page(
    width: i32,
    height: i32,
    page: i32,
    mut place: impl FnMut(i32, i32, i32, i32, i32),
) {
    layout(width, height, page == ACTION_PAGE, |id, x, y, w, h| {
        if page != gallery::PAGE || !matches!(id, ACTION_QUERY | ACTION_QUERY_LABEL | ACTION_FILTER)
        {
            let width = if id == HEADING && section(page) != ACTION_PAGE {
                width - CONTENT_LEFT - CONTENT_MARGIN - 230
            } else {
                w
            };
            if let Some(button) = help::inline(id) {
                place(id, x, y, width - 30, h);
                place(button, x + width - 24, y + (h - 24) / 2, 24, 24);
            } else {
                place(id, x, y, width, h);
            }
        }
    });
    if page == gallery::PAGE {
        gallery::layout(width, height, &mut place);
    }
}
pub(super) fn layout(
    width: i32,
    height: i32,
    actions: bool,
    mut place: impl FnMut(i32, i32, i32, i32, i32),
) {
    place(BRAND, 18, 10, 62, 26);
    place(CAPTION, 82, 13, 56, 20);
    place(manual::SEARCH, 12, 43, 122, 30);
    let mut y = 82;
    let group_height = 17;
    let group_space = NAV_GROUPS.len() as i32 * group_height;
    // The sidebar keeps one geometry on every page; only the content area
    // changes when the action page is shown.
    let nav_bottom = cards_bottom(height);
    let nav_step = ((nav_bottom - y - group_space) / NAV.len() as i32).clamp(14, 49);
    let mut buttons = NAV.iter();
    for ((group, _), count) in NAV_GROUPS.into_iter().zip(NAV_GROUPS_COUNTS) {
        place(group, 21, y, 110, group_height);
        y += group_height;
        for &id in buttons.by_ref().take(count) {
            place(id, 12, y, 122, nav_step - 2);
            y += nav_step;
        }
    }

    let close_left = width - CONTENT_MARGIN - 98;
    let theme_left = close_left - GAP - 72;
    place(HEADING, CONTENT_LEFT, 12, 112, 34);
    place(THEME, theme_left, 16, 72, 30);
    place(CLOSE, close_left, 16, 98, 30);
    place(manual::HELP, theme_left - 38, 16, 30, 30);
    let step = ((theme_left - CONTENT_LEFT - 158) / 4).min(76);
    for (index, &(id, _, _)) in VIEWS.iter().enumerate() {
        if index < 4 {
            place(
                id,
                CONTENT_LEFT + 116 + index as i32 * step,
                16,
                step - 3,
                30,
            );
        } else if !actions {
            place(id, CONTENT_LEFT + (index as i32 % 2) * 104, 54, 98, 28);
        }
    }

    if actions {
        let cards = action_cards(width, height);
        let inset = card_inset(cards.mode);
        layout_library(cards.library, inset, &mut place);
        layout_editor(cards.editor, inset, &mut place);
        layout_preview(cards.preview, inset, &mut place);
        let history_width = 104;
        place(
            ACTION_NOTE,
            CONTENT_LEFT,
            51,
            width - CONTENT_LEFT - CONTENT_MARGIN - history_width - GAP,
            16,
        );
        place(
            ACTION_HISTORY_OPEN,
            width - CONTENT_MARGIN - history_width,
            47,
            history_width,
            22,
        );
        place(ACTION_BACK, CONTENT_LEFT, 47, 112, 22);
        let footer = footer_top(height);
        let content = width - 2 * CONTENT_MARGIN;
        let brand_width = 116;
        let hint_width = content - brand_width - GAP;
        place(
            MEDIA_STATUS,
            CONTENT_MARGIN,
            footer,
            hint_width,
            FOOTER_HEIGHT,
        );
        place(
            ACTION_FOOTER,
            width - CONTENT_MARGIN - brand_width,
            footer,
            brand_width,
            FOOTER_HEIGHT,
        );
    } else {
        let cards = page_cards(width, height);
        let preview = cards.preview;
        let preview_x = preview.left + PAGE_PREVIEW_INSET;
        let preview_width = preview.right - preview_x - PAGE_PREVIEW_INSET;
        let materials_top = preview.bottom - PAGE_PREVIEW_GAP - PAGE_MATERIALS_HEIGHT;
        place(PREVIEW_LABEL, preview_x + 7, 104, preview_width - 7, 26);
        place(
            PREVIEW,
            preview_x,
            137,
            preview_width,
            materials_top - 137 - PAGE_PREVIEW_GAP,
        );
        place(
            MATERIALS,
            preview_x,
            materials_top,
            preview_width,
            PAGE_MATERIALS_HEIGHT,
        );
        place(
            MEDIA_STATUS,
            185,
            cards.settings.bottom - PAGE_MEDIA_BOTTOM,
            286,
            PAGE_MEDIA_HEIGHT,
        );
        grid::layout(width, height, &mut place);
        press_controls(width, &mut place);
        activity_controls(width, &mut place);
        binding_controls(width, &mut place);
        throw_controls(width, &mut place);
        emotion_controls(width, &mut place);
        companion_controls(width, height, &mut place);
        manual::layout(width, height, &mut place);
        for (_, placements) in PAGES {
            for placement in placements {
                placement.parts(&mut place);
            }
        }
    }
}

fn layout_library(card: RECT, inset: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let x = card.left + inset;
    let y = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;
    let import_width = (width - 52).min(88);
    place(ACTION_LIBRARY_TITLE, x, y, width - import_width - 4, 18);
    place(
        ACTION_PAGE_IMPORT,
        right - import_width,
        y - 1,
        import_width,
        22,
    );
    let search_y = y + 22;
    if width >= SEARCH_INLINE_MIN {
        let filter_width = (width - SEARCH_LABEL_WIDTH - 2 * SEARCH_GAP - SEARCH_MIN_EDIT)
            .clamp(SEARCH_MIN_FILTER, SEARCH_MAX_FILTER);
        let query_width = width - SEARCH_LABEL_WIDTH - 2 * SEARCH_GAP - filter_width;
        place(
            ACTION_QUERY_LABEL,
            x,
            search_y,
            SEARCH_LABEL_WIDTH,
            FIELD_HEIGHT,
        );
        place(
            ACTION_QUERY,
            x + SEARCH_LABEL_WIDTH + SEARCH_GAP,
            search_y,
            query_width,
            FIELD_HEIGHT,
        );
        place(
            ACTION_FILTER,
            right - filter_width,
            search_y,
            filter_width,
            COMBO_HEIGHT,
        );
    } else {
        place(
            ACTION_QUERY_LABEL,
            x,
            search_y,
            SEARCH_LABEL_WIDTH,
            FIELD_HEIGHT,
        );
        place(
            ACTION_QUERY,
            x + SEARCH_LABEL_WIDTH + SEARCH_GAP,
            search_y,
            width - SEARCH_LABEL_WIDTH - SEARCH_GAP,
            FIELD_HEIGHT,
        );
        place(
            ACTION_FILTER,
            x,
            search_y + FIELD_HEIGHT + SEARCH_GAP,
            width,
            COMBO_HEIGHT,
        );
    }
    let list_top = library_list_top(card, inset);
    let pack_top = if width < 140 {
        place(ACTION_PACK_IN, x, bottom - 40, width, 20);
        place(ACTION_PACK_OUT, x, bottom - 20, width, 20);
        bottom - 40
    } else {
        let half = (width - 4) / 2;
        place(ACTION_PACK_IN, x, bottom - 20, half, 20);
        place(
            ACTION_PACK_OUT,
            x + half + 4,
            bottom - 20,
            width - half - 4,
            20,
        );
        bottom - 20
    };
    let height = pack_top - 4 - list_top;
    let track = 12;
    place(ACTION_SELECT, x, list_top, width - track, height);
    place(ACTION_SCROLL, right - track, list_top, track, height);
}

fn layout_editor(card: RECT, inset: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let x = card.left + inset;
    let top = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;

    let badge = (width - 74).min(132);
    place(ACTION_EDITOR_TITLE, x, top, width - badge - GAP, 22);
    place(ACTION_ID, right - badge, top + 1, badge, 20);

    fn field(
        place: &mut impl FnMut(i32, i32, i32, i32, i32),
        label: i32,
        id: i32,
        x: i32,
        y: i32,
        width: i32,
    ) {
        place(label, x, y, width, LABEL_HEIGHT);
        let height = match id {
            ACTION_NEXT => ACTION_NEXT_HEIGHT,
            ACTION_TRIGGER => COMBO_HEIGHT,
            _ => FIELD_HEIGHT,
        };
        place(id, x, y + LABEL_HEIGHT, width, height);
    }

    let stacked_buttons = width < EDITOR_BUTTON_STACK;
    let stacked_toggle = width < EDITOR_STACK_TOGGLE;
    let stack_height = if stacked_toggle {
        COMPACT_BUTTON_HEIGHT
    } else {
        STACK_BUTTON_HEIGHT
    };
    let stack_gap = if stacked_toggle {
        COMPACT_BUTTON_GAP
    } else {
        4
    };
    let buttons_height = if stacked_buttons {
        2 * stack_height + stack_gap
    } else {
        BUTTON_HEIGHT
    };
    let buttons_top = bottom - buttons_height;
    let speed_height = if stacked_toggle { 16 } else { 20 };
    let row_height = LABEL_HEIGHT + FIELD_HEIGHT;
    let flow_first = top + if stacked_toggle { 24 } else { 30 };
    let toggle_rows = if stacked_toggle { 2 } else { 1 };
    let flow_fixed = 4 * row_height + speed_height + if stacked_toggle { 16 } else { 0 };
    let space = buttons_top - 6 - MIRROR_HEIGHT - flow_first - flow_fixed;
    let gap = (space / (4 + toggle_rows)).clamp(GAP_MIN, GAP_MAX);

    let mut y = flow_first;
    field(place, ACTION_LABEL_LABEL, ACTION_LABEL, x, y, width);
    y += row_height + gap;
    let trigger_top = y;
    let trigger_width = (width - GAP) * 3 / 5;
    field(
        place,
        ACTION_TRIGGER_LABEL,
        ACTION_TRIGGER,
        x,
        y,
        trigger_width,
    );
    field(
        place,
        ACTION_WEIGHT_LABEL,
        ACTION_WEIGHT,
        x + trigger_width + GAP,
        y,
        width - trigger_width - GAP,
    );
    y += row_height + gap;
    field(place, ACTION_NEXT_LABEL, ACTION_NEXT, x, y, width);
    y += row_height + gap;
    let label_width = if width < 160 { 48 } else { 60 };
    let value_width = if width < 160 { 37 } else { 48 };
    let text_y = y + (speed_height - 16) / 2;
    place(SPEED_LABEL, x, text_y, label_width, 16);
    place(
        ACTION_SPEED,
        x + label_width,
        y,
        width - label_width - value_width,
        speed_height,
    );
    place(SPEED_VALUE, right - value_width, text_y, value_width, 16);
    y += speed_height + gap;
    if stacked_toggle {
        place(ACTION_ENABLED, x, y, width, 16);
        y += 16 + gap;
    }
    place(ADVANCED, x, y, width, row_height);
    let third = (width - 2 * GAP) / 3;
    for (index, (label, id)) in [
        (ACTION_FOOT_X_LABEL, ACTION_FOOT_X),
        (ACTION_FOOT_Y_LABEL, ACTION_FOOT_Y),
        (ACTION_SCALE_LABEL, ACTION_SCALE),
    ]
    .into_iter()
    .enumerate()
    {
        let offset = index as i32 * (third + GAP);
        let field_width = if index == 2 { width - offset } else { third };
        place(label, x + offset, trigger_top, field_width, LABEL_HEIGHT);
        place(
            id,
            x + offset,
            trigger_top + LABEL_HEIGHT,
            field_width,
            FIELD_HEIGHT,
        );
    }
    let mirror_y = y + row_height + gap;
    if stacked_toggle {
        place(ACTION_NO_MIRROR, x, mirror_y, width, MIRROR_HEIGHT);
    } else {
        place(
            ACTION_NO_MIRROR,
            x,
            mirror_y,
            (width - 106).min(116),
            MIRROR_HEIGHT,
        );
        place(ACTION_ENABLED, right - 102, mirror_y + 2, 102, 16);
    }
    if stacked_buttons {
        let half = (width - stack_gap) / 2;
        place(ACTION_REMOVE, x, buttons_top, half, stack_height);
        place(
            ACTION_FAVORITE,
            x + half + stack_gap,
            buttons_top,
            width - half - stack_gap,
            stack_height,
        );
        place(
            ACTION_APPLY,
            x,
            buttons_top + stack_height + stack_gap,
            width,
            stack_height,
        );
    } else {
        place(ACTION_REMOVE, x, buttons_top, 58, BUTTON_HEIGHT);
        place(
            ACTION_FAVORITE,
            x + 62,
            buttons_top,
            (width - 134).min(72),
            BUTTON_HEIGHT,
        );
        place(ACTION_APPLY, right - 68, buttons_top, 68, BUTTON_HEIGHT);
    }
}

fn layout_preview(card: RECT, inset: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let x = card.left + inset;
    let top = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;
    let (header, pad, image) = preview_geometry(width, bottom - top);

    if header == PREVIEW_ROW {
        let name_width = (width - PREVIEW_LABEL_MIN - PREVIEW_PAD).min(165);
        place(
            PREVIEW_LABEL,
            x,
            top,
            width - name_width - PREVIEW_PAD,
            PREVIEW_ROW,
        );
        place(
            ACTION_PREVIEW_NAME,
            right - name_width,
            top,
            name_width,
            PREVIEW_ROW,
        );
    } else {
        place(PREVIEW_LABEL, x, top, width, PREVIEW_ROW);
        place(
            ACTION_PREVIEW_NAME,
            x,
            top + PREVIEW_ROW,
            width,
            PREVIEW_ROW,
        );
    }
    place(PREVIEW, x, top + header + pad, width, image);

    let mut cursor = bottom;
    place(
        ACTION_REFERENCE,
        x,
        cursor - PREVIEW_ROW,
        width,
        PREVIEW_ROW,
    );
    cursor -= PREVIEW_ROW + pad;

    if preview_background_rows(width) == 1 {
        let segment = width / 3;
        let y = cursor - PREVIEW_ROW;
        place(ACTION_BG, x, y, segment, PREVIEW_ROW);
        place(ACTION_BG_WHITE, x + segment, y, segment, PREVIEW_ROW);
        place(
            ACTION_BG_BLACK,
            x + 2 * segment,
            y,
            width - 2 * segment,
            PREVIEW_ROW,
        );
        cursor -= PREVIEW_ROW + pad;
    } else {
        place(
            ACTION_BG,
            x,
            cursor - 3 * PREVIEW_ROW - 2 * pad,
            width,
            PREVIEW_ROW,
        );
        place(
            ACTION_BG_WHITE,
            x,
            cursor - 2 * PREVIEW_ROW - pad,
            width,
            PREVIEW_ROW,
        );
        place(ACTION_BG_BLACK, x, cursor - PREVIEW_ROW, width, PREVIEW_ROW);
        cursor -= 3 * PREVIEW_ROW + 3 * pad;
    }

    if preview_transport_rows(width) == 1 {
        let y = cursor - PREVIEW_ROW;
        let progress_width = width - PLAY_WIDTH - TIME_WIDTH - 2 * pad;
        place(ACTION_PREVIEW, x, y, PLAY_WIDTH, PREVIEW_ROW);
        place(
            ACTION_PROGRESS,
            x + PLAY_WIDTH + pad,
            y + (PREVIEW_ROW - PROGRESS_HEIGHT) / 2,
            progress_width,
            PROGRESS_HEIGHT,
        );
        place(ACTION_TIME, right - TIME_WIDTH, y, TIME_WIDTH, PREVIEW_ROW);
        cursor -= PREVIEW_ROW + pad;
    } else {
        place(ACTION_TIME, x, cursor - PREVIEW_ROW, width, PREVIEW_ROW);
        cursor -= PREVIEW_ROW + pad;
        place(
            ACTION_PROGRESS,
            x,
            cursor - PROGRESS_HEIGHT,
            width,
            PROGRESS_HEIGHT,
        );
        cursor -= PROGRESS_HEIGHT + pad;
        place(ACTION_PREVIEW, x, cursor - PREVIEW_ROW, width, PREVIEW_ROW);
        cursor -= PREVIEW_ROW + pad;
    }

    match preview_button_rows(width) {
        1 => {
            let y = cursor - PREVIEW_ROW;
            let step = preview_step(width);
            let group_area = width - 2 * step - 2 * pad;
            let half = (group_area - pad) / 2;
            place(ACTION_GROUP, x, y, half, PREVIEW_ROW);
            place(
                ACTION_SEAM,
                x + half + pad,
                y,
                group_area - half - pad,
                PREVIEW_ROW,
            );
            place(
                ACTION_SEAM_PREV,
                right - 2 * step - pad,
                y,
                step,
                PREVIEW_ROW,
            );
            place(ACTION_SEAM_NEXT, right - step, y, step, PREVIEW_ROW);
        }
        2 => {
            let mut y = cursor - PREVIEW_ROW;
            let half = (width - pad) / 2;
            place(ACTION_GROUP, x, y, half, PREVIEW_ROW);
            place(
                ACTION_SEAM,
                x + half + pad,
                y,
                width - half - pad,
                PREVIEW_ROW,
            );
            y -= PREVIEW_ROW + pad;
            place(ACTION_SEAM_PREV, x, y, half, PREVIEW_ROW);
            place(
                ACTION_SEAM_NEXT,
                x + half + pad,
                y,
                width - half - pad,
                PREVIEW_ROW,
            );
        }
        _ => {
            let mut y = cursor - PREVIEW_ROW;
            place(ACTION_GROUP, x, y, width, PREVIEW_ROW);
            y -= PREVIEW_ROW + pad;
            place(ACTION_SEAM, x, y, width, PREVIEW_ROW);
            y -= PREVIEW_ROW + pad;
            place(ACTION_SEAM_PREV, x, y, width, PREVIEW_ROW);
            y -= PREVIEW_ROW + pad;
            place(ACTION_SEAM_NEXT, x, y, width, PREVIEW_ROW);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(i32, i32); 10] = [
        (600, 400),
        (600, 480),
        (600, 540),
        (645, 449),
        (645, 450),
        (735, 460),
        (755, 460),
        (756, 460),
        (756, 400),
        (960, 580),
    ];

    #[test]
    fn action_controls_fit_their_cards_at_supported_sizes() {
        for (width, height) in SIZES {
            check(width, height);
        }
    }

    #[test]
    fn action_layout_breakpoints_stay_stable() {
        assert!(ACTION_CONTROLS.contains(&ACTION_QUERY_LABEL));
        assert_eq!(action_cards(600, 400).mode, Mode::Short);
        assert_eq!(action_cards(600, 480).mode, Mode::Short);
        assert_eq!(action_cards(600, 540).mode, Mode::Compact);
        assert_eq!(action_cards(645, 449).mode, Mode::Short);
        assert_eq!(action_cards(645, 450).mode, Mode::Compact);
        assert_eq!(action_cards(755, 460).mode, Mode::Compact);
        assert_eq!(action_cards(756, 460).mode, Mode::Wide);
        assert_eq!(action_cards(960, 580).mode, Mode::Wide);
        assert_eq!(action_row_height(600), 32);
        assert_eq!(action_row_height(755), 32);
        assert!(action_row_height(960) >= action_row_height(756));
        for height in [400, 460, 580] {
            let cards = action_cards(756, height);
            let inset = 2 * card_inset(cards.mode);
            assert!(cards.editor.right - cards.editor.left - inset >= EDITOR_BUTTON_STACK);
            assert_eq!(
                preview_transport_rows(cards.preview.right - cards.preview.left - inset),
                1
            );
        }
    }

    #[test]
    fn non_action_preview_uses_the_shared_right_margin() {
        for (width, height) in [
            (MIN_LAYOUT_WIDTH, MIN_LAYOUT_HEIGHT),
            (960, 580),
            (1440, 900),
        ] {
            let cards = page_cards(width, height);
            assert_eq!(cards.preview.right, width - CONTENT_MARGIN);
            let mut preview = None;
            let mut materials = None;
            let mut media_status = None;
            let mut label = None;
            layout(width, height, false, |id, x, y, w, h| match id {
                PREVIEW => preview = Some((x, y, w, h)),
                MATERIALS => materials = Some((x, y, w, h)),
                MEDIA_STATUS => media_status = Some((x, y, w, h)),
                PREVIEW_LABEL => label = Some((x, y, w, h)),
                _ => {}
            });
            let (x, _, w, h) = preview.unwrap();
            assert_eq!(x, cards.preview.left + PAGE_PREVIEW_INSET);
            assert_eq!(x + w, cards.preview.right - PAGE_PREVIEW_INSET);
            assert!(w > 0 && h > 0);
            let (label_x, _, label_width, _) = label.unwrap();
            assert!(label_x >= x && label_x + label_width <= x + w);
            let (materials_x, materials_y, materials_width, materials_height) = materials.unwrap();
            assert_eq!((materials_x, materials_width), (x, w));
            assert_eq!(
                materials_y + materials_height + PAGE_PREVIEW_GAP,
                cards.preview.bottom
            );
            let (_, media_y, _, media_height) = media_status.unwrap();
            assert_eq!(media_y, cards.settings.bottom - PAGE_MEDIA_BOTTOM);
            assert_eq!(media_height, PAGE_MEDIA_HEIGHT);
        }
    }

    #[test]
    fn category_tracks_leave_room_for_the_next_label_and_pair_switch() {
        let mut track_bottom = [0; 6];
        let mut next_top = [0; 6];
        activity_controls(MIN_LAYOUT_WIDTH, |id, _, y, _, h| {
            if (GROUP_FIRST..=GROUP_LAST).contains(&id) {
                track_bottom[(id - GROUP_FIRST) as usize] = y + h;
            } else if (GROUP_FIRST + 101..=GROUP_LAST + 100).contains(&id) {
                next_top[(id - GROUP_FIRST - 101) as usize] = y;
            } else if id == AUTO_PAIRS {
                next_top[5] = y;
            }
        });
        for (bottom, top) in track_bottom.into_iter().zip(next_top) {
            assert!(bottom > 0 && bottom <= top);
        }
    }

    #[test]
    fn interaction_openers_fit_the_settings_card_at_supported_sizes() {
        for (width, height) in [
            (600, MIN_LAYOUT_HEIGHT),
            (645, MIN_LAYOUT_HEIGHT),
            (MIN_LAYOUT_WIDTH, MIN_LAYOUT_HEIGHT),
            (960, 580),
        ] {
            let cards = page_cards(width, height);
            let mut openers = Vec::new();
            layout(width, height, false, |id, x, y, w, h| {
                if matches!(id, THROW_PAGE | EMOTION_PAGE | INTERACTION_EVENTS_OPEN) {
                    openers.push((id, x, y, w, h));
                }
            });
            assert_eq!(openers.len(), 3, "{width}x{height}");
            for &(id, x, y, w, h) in &openers {
                assert!(w >= 88 && h >= 24, "opener {id} at {width}x{height}");
                assert!(
                    x >= cards.settings.left
                        && y >= cards.settings.top
                        && x + w <= cards.settings.right
                        && y + h <= cards.settings.bottom,
                    "opener {id} at {width}x{height}"
                );
            }
            for (index, a) in openers.iter().enumerate() {
                for b in &openers[index + 1..] {
                    assert!(
                        a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1,
                        "openers {} and {} overlap at {width}x{height}",
                        a.0,
                        b.0
                    );
                }
            }
        }
    }

    #[test]
    fn action_history_keeps_clear_of_back_note_and_content_at_supported_sizes() {
        for (width, height) in SIZES {
            let cards = action_cards(width, height);
            let mut history = None;
            let mut back = None;
            let mut note = None;
            layout(width, height, true, |id, x, y, w, h| match id {
                ACTION_HISTORY_OPEN => history = Some((x, y, w, h)),
                ACTION_BACK => back = Some((x, y, w, h)),
                ACTION_NOTE => note = Some((x, y, w, h)),
                _ => {}
            });
            let (hx, hy, hw, hh) = history.unwrap();
            assert!(hw >= 104, "history button at {width}x{height}");
            assert!(hy >= 47 && hy + hh <= cards.library.top);
            assert_eq!(hx + hw, width - CONTENT_MARGIN);
            for (other, (ox, oy, ow, oh)) in [("back", back.unwrap()), ("note", note.unwrap())] {
                assert!(
                    hx >= ox + ow || ox >= hx + hw || hy >= oy + oh || oy >= hy + hh,
                    "history overlaps {other} at {width}x{height}"
                );
            }
        }
    }

    #[test]
    fn interaction_controls_do_not_overlap_other_pages_by_id() {
        let mut used = std::collections::HashSet::new();
        layout(960, 580, false, |id, _, _, _, _| {
            assert!(used.insert(id), "duplicate control {id}");
        });
    }

    #[test]
    fn navigation_keeps_one_geometry_on_every_page() {
        for (width, height) in [(600, 400), (756, 482), (960, 580)] {
            let mut actions = Vec::new();
            let mut pages = Vec::new();
            layout(width, height, true, |id, x, y, w, h| {
                if NAV.contains(&id) {
                    actions.push((id, x, y, w, h));
                }
            });
            layout(width, height, false, |id, x, y, w, h| {
                if NAV.contains(&id) {
                    pages.push((id, x, y, w, h));
                }
            });
            assert_eq!(actions, pages);
            assert_eq!(actions.len(), NAV.len());
        }
    }

    fn check(width: i32, height: i32) {
        let cards = action_cards(width, height);
        let inset = card_inset(cards.mode);
        assert!(cards.library.right > cards.library.left);
        assert!(cards.editor.right > cards.editor.left);
        assert!(cards.preview.right > cards.preview.left);
        match cards.mode {
            Mode::Wide => {
                for card in [cards.library, cards.editor, cards.preview] {
                    assert_eq!(card.top, CONTENT_TOP);
                    assert_eq!(card.bottom, cards_bottom(height));
                }
                assert!(cards.library.right < cards.preview.left);
                assert!(cards.preview.right < cards.editor.left);
            }
            Mode::Compact => {
                assert_eq!(cards.preview.left, cards.library.left);
                assert_eq!(cards.preview.right, cards.library.right);
                assert!(cards.library.bottom < cards.preview.top);
                assert_eq!(cards.editor.left, cards.library.right + GAP);
                assert_eq!(cards.editor.top, cards.library.top);
                assert_eq!(cards.editor.bottom, cards.preview.bottom);
            }
            Mode::Short => {
                assert_eq!(cards.library.left, CONTENT_LEFT);
                assert_eq!(cards.editor.left, cards.library.right + GAP);
                assert_eq!(cards.preview.left, cards.editor.right + GAP);
                assert_eq!(cards.preview.right, width - CONTENT_MARGIN);
                for card in [cards.library, cards.editor, cards.preview] {
                    assert_eq!(card.top, CONTENT_TOP);
                    assert_eq!(card.bottom, cards_bottom(height));
                }
            }
        }

        let mut controls = Vec::new();
        let mut note = None;
        let mut footer = None;
        let mut history = None;
        let mut image_height = 0;
        let mut label = None;
        let mut query = None;
        let mut filter = None;
        let mut list = None;
        let mut progress = None;
        let mut mirror = None;
        let mut apply = None;
        let mut preview_label_width = 0;
        let mut backgrounds = Vec::new();
        let mut editor_rows = Vec::new();
        let mut calibration = Vec::new();
        let mut calibration_labels = Vec::new();
        let mut speed = None;
        let mut enabled = None;
        let mut buttons = Vec::new();
        layout(width, height, true, |id, x, y, w, h| {
            let h = if matches!(id, ACTION_TRIGGER | ACTION_NEXT | ACTION_FILTER) {
                FIELD_HEIGHT
            } else {
                h
            };
            assert!(
                x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= width && y + h <= height,
                "control {id} at {width}x{height}"
            );
            if NAV.contains(&id) {
                assert!(
                    y + h <= footer_top(height) - 2,
                    "navigation {id} at {width}x{height}"
                );
            }
            match id {
                ACTION_QUERY_LABEL => label = Some((x, y, w)),
                ACTION_QUERY => query = Some((x, y, w)),
                ACTION_FILTER => filter = Some((x, y, w)),
                ACTION_SELECT => list = Some((x, y, w, h)),
                ACTION_PROGRESS => progress = Some((x, y, w, h)),
                ACTION_NO_MIRROR => mirror = Some((x, y, w, h)),
                ACTION_APPLY => {
                    apply = Some((x, y, w, h));
                    buttons.push((id, y, h));
                }
                PREVIEW_LABEL => preview_label_width = w,
                ACTION_BG | ACTION_BG_WHITE | ACTION_BG_BLACK => backgrounds.push((id, x, y, w, h)),
                ACTION_FOOT_X | ACTION_FOOT_Y | ACTION_SCALE => calibration.push((id, x, w)),
                ACTION_FOOT_X_LABEL => calibration_labels.push((id, x, w)),
                ADVANCED => editor_rows.push((id, y, h)),
                ACTION_FOOT_Y_LABEL | ACTION_SCALE_LABEL => calibration_labels.push((id, x, w)),
                ACTION_SPEED => {
                    speed = Some((x, y, w, h));
                    editor_rows.push((id, y, h));
                }
                ACTION_ENABLED => enabled = Some((x, y, w, h)),
                ACTION_LABEL_LABEL | ACTION_TRIGGER_LABEL | ACTION_NEXT_LABEL => {
                    editor_rows.push((id, y, h));
                }
                ACTION_REMOVE | ACTION_FAVORITE => buttons.push((id, y, h)),
                _ => {}
            }
            if id == ACTION_SELECT {
                assert!(
                    h >= 2 * action_row_height(width),
                    "list {id} at {width}x{height} is {h} high"
                );
                assert!(w >= 120, "list {id} at {width}x{height} is {w} wide");
            }
            if id == PREVIEW {
                image_height = h;
            }
            if id == ACTION_NOTE {
                note = Some((x, y, w, h));
                return;
            }
            if id == ACTION_FOOTER {
                footer = Some((x, y, w, h));
                return;
            }
            if id == ACTION_HISTORY_OPEN {
                assert!(x >= CONTENT_LEFT && y >= 47);
                assert!(x + w <= width - CONTENT_MARGIN);
                assert!(y + h <= cards.library.top);
                history = Some((x, y, w, h));
                return;
            }
            if ACTION_CONTROLS.contains(&id) || [PREVIEW, PREVIEW_LABEL].contains(&id) {
                assert!(
                    [cards.library, cards.editor, cards.preview]
                        .into_iter()
                        .any(|card| {
                            x >= card.left
                                && y >= card.top
                                && x + w <= card.right
                                && y + h <= card.bottom
                        }),
                    "control {id} at {width}x{height}"
                );
                for &(other, ox, oy, ow, oh) in &controls {
                    let rules = |v| {
                        matches!(
                            v,
                            ACTION_TRIGGER_LABEL
                                | ACTION_TRIGGER
                                | ACTION_WEIGHT_LABEL
                                | ACTION_WEIGHT
                        )
                    };
                    let calibration = |v| {
                        matches!(
                            v,
                            ACTION_FOOT_X_LABEL
                                | ACTION_FOOT_X
                                | ACTION_FOOT_Y_LABEL
                                | ACTION_FOOT_Y
                                | ACTION_SCALE_LABEL
                                | ACTION_SCALE
                        )
                    };
                    if rules(id) && calibration(other) || rules(other) && calibration(id) {
                        continue;
                    }
                    assert!(
                        x + w <= ox || ox + ow <= x || y + h <= oy || oy + oh <= y,
                        "controls {id} and {other} at {width}x{height}"
                    );
                }
                controls.push((id, x, y, w, h));
            }
        });

        let (lx, ly, lw) = label.unwrap();
        let (qx, qy, qw) = query.unwrap();
        let (fx, fy, fw) = filter.unwrap();
        assert_eq!(lw, SEARCH_LABEL_WIDTH);
        assert_eq!(ly, qy);
        assert_eq!(lx + lw + SEARCH_GAP, qx);
        assert!(qw >= SEARCH_MIN_EDIT, "search edit at {width}x{height}");
        if fy == qy {
            assert_eq!(
                fx,
                qx + qw + SEARCH_GAP,
                "inline filter at {width}x{height}"
            );
            assert_eq!(fx + fw, cards.library.right - inset);
        } else {
            assert_eq!(fx, lx, "stacked filter at {width}x{height}");
            assert_eq!(fw, qw + SEARCH_LABEL_WIDTH + SEARCH_GAP);
            assert_eq!(fy, qy + FIELD_HEIGHT + SEARCH_GAP);
        }
        let list = list.unwrap();
        assert_eq!(list.0, lx);
        assert_eq!(
            list.1,
            fy + FIELD_HEIGHT + SEARCH_GAP,
            "list top at {width}x{height}"
        );

        assert!(preview_label_width >= PREVIEW_LABEL_MIN);
        assert_eq!(
            backgrounds.iter().map(|bg| bg.0).collect::<Vec<_>>(),
            vec![ACTION_BG, ACTION_BG_WHITE, ACTION_BG_BLACK]
        );
        for &(_, x, y, w, h) in &backgrounds {
            assert!(w > 0 && h == PREVIEW_ROW);
            assert!(x >= cards.preview.left && x + w <= cards.preview.right);
            assert!(y >= cards.preview.top && y + h <= cards.preview.bottom);
        }
        assert!(progress.unwrap().2 >= PROGRESS_MIN);

        let expected_rows = [
            ACTION_LABEL_LABEL,
            ACTION_TRIGGER_LABEL,
            ACTION_NEXT_LABEL,
            ACTION_SPEED,
            ADVANCED,
        ];
        assert_eq!(
            editor_rows.iter().map(|row| row.0).collect::<Vec<_>>(),
            expected_rows.to_vec(),
            "editor rows at {width}x{height}"
        );
        for pair in editor_rows.windows(2) {
            assert!(
                pair[1].1 >= pair[0].1 + pair[0].2 + GAP_MIN,
                "editor gap after {} at {width}x{height}",
                pair[0].0
            );
        }
        let mirror = mirror.unwrap();
        let apply = apply.unwrap();
        assert!(
            mirror.1 + mirror.3 + GAP_MIN <= apply.1,
            "mirror row overlaps apply at {width}x{height}"
        );
        assert!(mirror.1 + mirror.3 <= cards.editor.bottom - inset);
        assert!(buttons
            .iter()
            .all(|&(_, y, h)| y >= mirror.1 + mirror.3 + GAP_MIN
                && y + h <= cards.editor.bottom - inset));

        assert_eq!(calibration.len(), 3);
        assert_eq!(calibration_labels.len(), 3);
        for (index, (field, label)) in calibration.iter().zip(&calibration_labels).enumerate() {
            assert_eq!(
                (label.1, label.2),
                (field.1, field.2),
                "calibration label alignment at {width}x{height}"
            );
            if index > 0 {
                assert_eq!(
                    field.1,
                    calibration[index - 1].1 + calibration[index - 1].2 + GAP
                );
            }
        }
        assert_eq!(
            calibration[2].1 + calibration[2].2,
            cards.editor.right - inset
        );

        let (_, speed_y, speed_width, speed_height) = speed.unwrap();
        let (enabled_x, enabled_y, _, enabled_height) = enabled.unwrap();
        assert!(speed_width >= 48);
        assert!(speed_y + speed_height <= enabled_y);
        assert!(speed_y + speed_height < editor_rows.last().unwrap().1);
        assert!(enabled_y + enabled_height <= apply.1);
        assert!(enabled_y + enabled_height <= mirror.1 || mirror.0 + mirror.2 <= enabled_x);

        assert!(
            image_height >= PREVIEW_IMAGE_MIN,
            "preview image at {width}x{height} is {image_height} high"
        );
        let note = note.unwrap();
        assert!(note.1 + note.3 <= cards.library.top);
        let history = history.unwrap();
        assert!(history.1 >= 0 && history.3 > 0);
        assert!(history.1 + history.3 <= cards.library.top);
        assert!(history.0 >= note.0 + note.2 + GAP_MIN);
        assert!(
            history.0 + history.2 <= width - CONTENT_MARGIN
                && history.0 + history.2 >= width - CONTENT_MARGIN - 1
        );
        let footer = footer.unwrap();
        let lowest = cards
            .library
            .bottom
            .max(cards.editor.bottom)
            .max(cards.preview.bottom);
        assert!(footer.1 >= lowest);
        assert!(footer.1 + footer.3 <= height);
        assert_eq!(
            controls.len() + 1,
            ACTION_CONTROLS.len(),
            "placed controls at {width}x{height}"
        );
    }
}
