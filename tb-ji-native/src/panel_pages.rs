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
const WELCOME_LEAD: i32 = 146;
pub(super) const WELCOME_OVERVIEW: i32 = 147;
pub(super) const WELCOME_HINT: i32 = 148;
pub(super) const FOCUS_PAGE: i32 = NAV_FIRST + 6;
pub(super) const APPEARANCE_PAGE: i32 = NAV_FIRST;
pub(super) const SPEECH_PAGE: i32 = NAV_FIRST + 2;

pub(super) const SIDEBAR_WIDTH: i32 = 146;
pub(super) const NAV_GROUPS: [(i32, &str); 3] = [(545, "角色"), (546, "桌面"), (547, "其他")];

pub(super) const ACTION_LIBRARY_TITLE: i32 = 540;
const ACTION_LABEL_LABEL: i32 = 522;
pub(super) const ACTION_FOOT_X_LABEL: i32 = 543;
const ACTION_SCALE_LABEL: i32 = 524;
const ACTION_WEIGHT_LABEL: i32 = 525;
const ACTION_TRIGGER_LABEL: i32 = 526;
const ACTION_NEXT_LABEL: i32 = 527;
pub(super) const ACTION_FOOT_Y_LABEL: i32 = 544;
pub(super) const ACTION_EDITOR_TITLE: i32 = 541;
pub(super) const ACTION_CALIBRATION_TITLE: i32 = 542;
pub(super) const ACTION_NOTE: i32 = 548;
pub(super) const ACTION_PREVIEW_NAME: i32 = 549;
pub(super) const ACTION_PROGRESS: i32 = 550;
pub(super) const ACTION_TIME: i32 = 551;
pub(super) const ACTION_BG_WHITE: i32 = 552;
pub(super) const ACTION_BG_BLACK: i32 = 553;
pub(super) const ACTION_FOOTER: i32 = 554;

pub(super) const LABELS: [(i32, &str); 24] = [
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
    (
        WELCOME_LEAD,
        "TB 姬会在桌面上陪你工作。\n左侧选择分类，改动会立即同步到角色。",
    ),
    (
        WELCOME_OVERVIEW,
        "外观　角色图片、大小与按压反馈\n\n\
         对话　气泡样式、背景与字体\n\n\
         桌面　贴边、半隐藏与鼠标反应\n\n\
         巡游　空闲、睡眠与自主移动\n\n\
         专注　计时提醒与文件回收",
    ),
    (WELCOME_HINT, "点击「保存并关闭」结束设置。"),
    (ACTION_LIBRARY_TITLE, "动作库"),
    (ACTION_EDITOR_TITLE, "动作设置"),
    (ACTION_CALIBRATION_TITLE, "画面校准"),
    (ACTION_LABEL_LABEL, "动作名称"),
    (ACTION_FOOT_X_LABEL, "脚点 X"),
    (ACTION_FOOT_Y_LABEL, "脚点 Y"),
    (ACTION_SCALE_LABEL, "缩放 %"),
    (ACTION_WEIGHT_LABEL, "权重"),
    (ACTION_TRIGGER_LABEL, "触发方式"),
    (ACTION_NEXT_LABEL, "后续动作 ID"),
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
    (
        "按压效果",
        &[
            combo(PRESS_MODE, 100),
            slider(SQUASH, 185, 140, 286),
            control(PRESS_HOLD, 185, 191, 286, 26),
            control(PRESS_RANDOM, 185, 223, 137, 26),
            control(PRESS_RANDOM_COUNT, 334, 223, 137, 26),
            slider(PRESS_SQUASH_COUNT, 185, 258, 137),
            slider(PRESS_SQUASH_SPEED, 334, 258, 137),
            slider(PRESS_WOBBLE_COUNT, 185, 314, 137),
            slider(PRESS_WOBBLE_SPEED, 334, 314, 137),
            slider(PRESS_COMBO_SPEED, 185, 370, 286),
        ],
    ),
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
        "空闲与睡眠",
        &[
            control(IDLE_ENABLED, 185, 106, 286, 28),
            slider(IDLE_DELAY, 185, 151, 286),
            slider(SLEEP_DELAY, 185, 210, 286),
            control(IDLE_SNAP, 185, 274, 286, 28),
            control(IDLE_WAKE, 185, 308, 286, 28),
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
        ],
    ),
    (
        "专注计时",
        &[
            control(FOCUS_ENABLED, 185, 106, 286, 29),
            control(FOCUS_NOTIFY, 185, 143, 286, 29),
            slider(FOCUS_MINUTES, 185, 191, 137),
            slider(BREAK_MINUTES, 334, 191, 137),
            control(FOCUS_STATUS, 185, 262, 286, 26),
            control(FOCUS_BUTTONS[0], 185, 300, 88, 30),
            control(FOCUS_BUTTONS[1], 282, 300, 92, 30),
            control(FOCUS_BUTTONS[2], 383, 300, 88, 30),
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
            control(SPEECH, 185, 100, 286, 28),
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
            control(LAUNCH_AT_LOGIN, 185, 106, 286, 29),
            control(SYSTEM_STATUS, 185, 151, 286, 100),
        ],
    ),
];

const WELCOME_PAGE: (&str, &[Placement]) = (
    "欢迎",
    &[
        control(WELCOME_LEAD, 185, 104, 286, 44),
        control(WELCOME_OVERVIEW, 185, 158, 286, 210),
        control(WELCOME_HINT, 185, 386, 286, 26),
    ],
);

const ACTION_TITLE: &str = "动作";
const ACTION_CONTROLS: &[i32] = &[
    ACTION_LIBRARY_TITLE,
    ACTION_SELECT,
    ACTION_PAGE_IMPORT,
    ACTION_PACK_IN,
    ACTION_PACK_OUT,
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
    ACTION_CALIBRATION_TITLE,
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
    ACTION_PREVIEW_NAME,
    ACTION_PROGRESS,
    ACTION_TIME,
    ACTION_NOTE,
    ACTION_FOOTER,
];

pub(super) const NAV: [i32; 12] = [
    WELCOME,
    NAV_FIRST,
    NAV_FIRST + 1,
    ACTION_PAGE,
    NAV_FIRST + 3,
    NAV_FIRST + 4,
    NAV_FIRST + 5,
    NAV_FIRST + 7,
    FOCUS_PAGE,
    SPEECH_PAGE,
    NAV_FIRST + 8,
    NAV_FIRST + 9,
];

pub(super) fn titles() -> impl Iterator<Item = (i32, &'static str)> {
    NAV.into_iter().map(|id| {
        let title = match id {
            WELCOME => WELCOME_PAGE.0,
            ACTION_PAGE => ACTION_TITLE,
            _ => PAGES[(id - NAV_FIRST) as usize].0,
        };
        (id, title)
    })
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
                visit(id + 100, x, y, width - 57, 22);
                visit(id + 200, x + width - 57, y, 57, 22);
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
        SetWindowLongPtrW(hwnd, 0, selected as isize);
        let show = |id, visible| {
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
        show_page(hwnd, selected, WELCOME, WELCOME_PAGE, &show);
        for (index, (title, placements)) in PAGES.iter().enumerate() {
            show_page(
                hwnd,
                selected,
                NAV_FIRST + index as i32,
                (*title, *placements),
                &show,
            );
        }
        let actions = selected == ACTION_PAGE;
        for &id in ACTION_CONTROLS {
            show(id, actions);
        }
        show(MATERIALS, !actions);
        let preview_title = if actions {
            SetWindowTextW(
                GetDlgItem(hwnd, HEADING),
                window::wide(ACTION_TITLE).as_ptr(),
            );
            "动作预览"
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
const LABEL_HEIGHT: i32 = 15;
const COMBO_HEIGHT: i32 = 150;
const WIDE_CARDS: i32 = 756;
const MIN_WIDE_LIBRARY: i32 = 152;
const WIDE_INSET: i32 = 12;
const COMPACT_INSET: i32 = 10;
const FOOTER_HEIGHT: i32 = 18;
const FOOTER_GAP: i32 = 8;
const BOTTOM_MARGIN: i32 = 6;

pub(super) struct ActionCards {
    pub library: RECT,
    pub editor: RECT,
    pub preview: RECT,
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn card_inset(wide: bool) -> i32 {
    if wide {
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

pub(super) fn action_cards(width: i32, height: i32) -> ActionCards {
    let left = CONTENT_LEFT;
    let top = CONTENT_TOP;
    let right = width - CONTENT_MARGIN;
    let bottom = cards_bottom(height);
    let available = right - left;

    if width >= WIDE_CARDS {
        let usable = available - 2 * GAP;
        let library_width = (usable * 20 / 100).max(MIN_WIDE_LIBRARY);
        let editor_width = usable * 37 / 100;
        let editor_left = left + library_width + GAP;
        ActionCards {
            library: rect(left, top, left + library_width, bottom),
            editor: rect(editor_left, top, editor_left + editor_width, bottom),
            preview: rect(editor_left + editor_width + GAP, top, right, bottom),
        }
    } else {
        let split = left + ((available - GAP) * 43 / 100).min(232);
        let library_height = ((bottom - top - GAP) * 44 / 100).clamp(126, 200);
        ActionCards {
            library: rect(left, top, split, top + library_height),
            editor: rect(split + GAP, top, right, bottom),
            preview: rect(left, top + library_height + GAP, split, bottom),
        }
    }
}

pub(super) fn layout(
    width: i32,
    height: i32,
    actions: bool,
    mut place: impl FnMut(i32, i32, i32, i32, i32),
) {
    place(BRAND, 18, 20, 62, 26);
    place(CAPTION, 82, 23, 56, 20);
    let mut y = 62;
    let group_height = 17;
    let group_space = NAV_GROUPS.len() as i32 * group_height;
    let nav_bottom = if actions {
        cards_bottom(height)
    } else {
        height - 8
    };
    let nav_step = ((nav_bottom - y - group_space) / NAV.len() as i32).clamp(14, 31);
    for ((group, _), buttons) in NAV_GROUPS.into_iter().zip(NAV.chunks_exact(4)) {
        place(group, 21, y, 110, group_height);
        y += group_height;
        for &id in buttons {
            place(id, 12, y, 122, nav_step - 2);
            y += nav_step;
        }
    }

    let (close_width, theme_width, button_height) = if actions {
        (94, 66, 26)
    } else {
        (119, 100, 36)
    };
    let close_left = width - CONTENT_MARGIN - close_width;
    let theme_left = close_left - GAP - theme_width;
    let heading_left = if actions {
        CONTENT_LEFT
    } else {
        SIDEBAR_WIDTH + 21
    };
    place(
        HEADING,
        heading_left,
        if actions { 18 } else { 24 },
        theme_left - heading_left - GAP,
        35,
    );
    place(THEME, theme_left, 24, theme_width, button_height);
    place(CLOSE, close_left, 24, close_width, button_height);

    if actions {
        let wide = width >= WIDE_CARDS;
        let cards = action_cards(width, height);
        layout_library(cards.library, wide, &mut place);
        layout_editor(cards.editor, wide, &mut place);
        layout_preview(cards.preview, wide, &mut place);
        place(
            ACTION_NOTE,
            CONTENT_LEFT,
            51,
            width - CONTENT_LEFT - CONTENT_MARGIN,
            16,
        );
        let footer = footer_top(height);
        let content = width - 2 * CONTENT_MARGIN;
        let brand_width = 88;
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
        place(PREVIEW_LABEL, 518, 104, 201, 26);
        place(PREVIEW, 511, 137, 213, 246);
        place(MATERIALS, 511, 388, 213, 54);
        place(MEDIA_STATUS, 185, 430, 286, 36);
        for placement in WELCOME_PAGE.1 {
            placement.parts(&mut place);
        }
        for (_, placements) in PAGES {
            for placement in placements {
                placement.parts(&mut place);
            }
        }
    }
}

fn layout_library(card: RECT, wide: bool, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let inset = card_inset(wide);
    let x = card.left + inset;
    let y = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;
    let import_width = 67;
    let list_top = if width >= 117 {
        place(ACTION_LIBRARY_TITLE, x, y, width - import_width - 4, 20);
        place(
            ACTION_PAGE_IMPORT,
            right - import_width,
            y - 1,
            import_width,
            24,
        );
        y + 26
    } else {
        place(ACTION_LIBRARY_TITLE, x, y, width, 18);
        place(ACTION_PAGE_IMPORT, x, y + 20, width, 22);
        y + 48
    };
    let pack_top = if wide || width < 140 {
        place(ACTION_PACK_IN, x, bottom - 44, width, 20);
        place(ACTION_PACK_OUT, x, bottom - 22, width, 20);
        bottom - 44
    } else {
        let half = (width - 4) / 2;
        place(ACTION_PACK_IN, x, bottom - 22, half, 22);
        place(
            ACTION_PACK_OUT,
            x + half + 4,
            bottom - 22,
            width - half - 4,
            22,
        );
        bottom - 22
    };
    place(ACTION_SELECT, x, list_top, width, pack_top - 6 - list_top);
}

fn layout_editor(card: RECT, wide: bool, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let inset = card_inset(wide);
    let x = card.left + inset;
    let top = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;

    let badge = 62;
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
        let height = if id == ACTION_TRIGGER {
            COMBO_HEIGHT
        } else {
            FIELD_HEIGHT
        };
        place(id, x, y + LABEL_HEIGHT, width, height);
    }

    let row_height = LABEL_HEIGHT + FIELD_HEIGHT;
    let title_height = 16;
    let mirror_height = 20;
    let buttons_top = bottom - 24;
    let mirror_y = buttons_top - 8 - mirror_height;
    let first = top + 30;
    let fixed = 3 * row_height + title_height + row_height + mirror_height;
    let gap = ((buttons_top - first - fixed) / 5).clamp(6, 46);

    let mut y = first;
    field(place, ACTION_LABEL_LABEL, ACTION_LABEL, x, y, width);
    y += row_height + gap;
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
    place(ACTION_CALIBRATION_TITLE, x, y, 59, title_height);
    y += title_height + gap;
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
        place(label, x + offset, y, field_width, LABEL_HEIGHT);
        place(id, x + offset, y + LABEL_HEIGHT, field_width, FIELD_HEIGHT);
    }
    place(ACTION_NO_MIRROR, x, mirror_y, width, mirror_height);
    place(ACTION_REMOVE, x, buttons_top, 58, 24);
    place(ACTION_APPLY, right - 68, buttons_top, 68, 24);
}

fn layout_preview(card: RECT, wide: bool, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let inset = card_inset(wide);
    let x = card.left + inset;
    let top = card.top + inset;
    let right = card.right - inset;
    let bottom = card.bottom - inset;
    let width = right - x;

    let header = 22;
    let name_width = (width / 3).clamp(40, 96);
    place(PREVIEW_LABEL, x, top, width - name_width - GAP, header);
    place(
        ACTION_PREVIEW_NAME,
        right - name_width,
        top,
        name_width,
        header,
    );

    let row = 20;
    let last_row = bottom - row;
    let wrap = width < 244;
    let reference_row = if wrap { last_row - row - 4 } else { last_row };
    let transport = (if wrap { reference_row } else { last_row }) - row - 6;
    let image_top = top + header + 6;
    place(PREVIEW, x, image_top, width, transport - 6 - image_top);

    let time_width = 38;
    place(ACTION_PREVIEW, x, transport, 52, row);
    let progress_left = x + 58;
    place(
        ACTION_PROGRESS,
        progress_left,
        transport + 7,
        right - time_width - 6 - progress_left,
        6,
    );
    place(ACTION_TIME, right - time_width, transport, time_width, row);

    let checker = 58;
    let white = 46;
    let black = 46;
    place(ACTION_BG, x, last_row, checker, row);
    place(ACTION_BG_WHITE, x + checker + 4, last_row, white, row);
    place(
        ACTION_BG_BLACK,
        x + checker + 4 + white + 4,
        last_row,
        black,
        row,
    );
    place(
        ACTION_REFERENCE,
        if wrap { x } else { right - 78 },
        reference_row,
        78,
        row,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_controls_fit_their_cards_at_supported_sizes() {
        for (width, height) in [(600, 400), (735, 400), (756, 482), (960, 580)] {
            let cards = action_cards(width, height);
            let available = width - CONTENT_LEFT - CONTENT_MARGIN;
            if width >= WIDE_CARDS {
                let usable = available - 2 * GAP;
                assert_eq!(cards.library.top, CONTENT_TOP);
                assert_eq!(cards.editor.top, cards.library.top);
                assert_eq!(cards.preview.top, cards.library.top);
                assert_eq!(cards.editor.bottom, cards.library.bottom);
                assert_eq!(cards.preview.bottom, cards.library.bottom);
                assert!(cards.library.right - cards.library.left >= MIN_WIDE_LIBRARY);
                assert_eq!(cards.editor.right - cards.editor.left, usable * 37 / 100);
                assert_eq!(
                    cards.preview.right - cards.preview.left,
                    usable - (cards.library.right - cards.library.left) - usable * 37 / 100
                );
                assert!(cards.library.right < cards.editor.left);
                assert!(cards.editor.right < cards.preview.left);
            } else {
                assert_eq!(cards.preview.left, cards.library.left);
                assert!(cards.library.bottom < cards.preview.top);
                assert_eq!(cards.editor.left, cards.library.right + GAP);
                assert_eq!(cards.editor.bottom, cards.preview.bottom);
                assert_eq!(cards.editor.top, cards.library.top);
            }

            let mut controls = Vec::new();
            let mut outside = Vec::new();
            let mut image_height = 0;
            layout(width, height, true, |id, x, y, w, h| {
                let h = if id == ACTION_TRIGGER {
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
                if id == ACTION_SELECT {
                    assert!(
                        h >= if width >= WIDE_CARDS { 100 } else { 40 },
                        "list {id} at {width}x{height} is {h} high"
                    );
                    assert!(w >= 120, "list {id} at {width}x{height} is {w} wide");
                }
                if id == PREVIEW {
                    image_height = h;
                }
                if [ACTION_NOTE, ACTION_FOOTER].contains(&id) {
                    outside.push((id, x, y, w, h));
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
                        assert!(
                            x + w <= ox || ox + ow <= x || y + h <= oy || oy + oh <= y,
                            "controls {id} and {other} at {width}x{height}"
                        );
                    }
                    controls.push((id, x, y, w, h));
                }
            });
            assert!(image_height >= 24, "preview image at {width}x{height}");
            assert_eq!(outside.len(), 2);
            for (id, _, y, _, h) in outside {
                assert!(if id == ACTION_NOTE {
                    y + h <= cards.library.top
                } else {
                    y >= cards.library.bottom && y + h <= height
                });
            }
            assert_eq!(
                controls.len(),
                ACTION_CONTROLS.len(),
                "placed controls at {width}x{height}"
            );
        }
    }
}
