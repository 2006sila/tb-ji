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

pub(super) const LABELS: [(i32, &str); 11] = [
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

pub(super) const NAV: [i32; 11] = [
    WELCOME,
    NAV_FIRST,
    NAV_FIRST + 1,
    NAV_FIRST + 2,
    NAV_FIRST + 3,
    NAV_FIRST + 4,
    NAV_FIRST + 5,
    NAV_FIRST + 6,
    NAV_FIRST + 7,
    NAV_FIRST + 8,
    NAV_FIRST + 9,
];

pub(super) fn titles() -> impl Iterator<Item = (i32, &'static str)> {
    std::iter::once((WELCOME, WELCOME_PAGE.0))
        .chain((NAV_FIRST..).zip(PAGES.iter().map(|(title, _)| *title)))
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
            ShowWindow(
                GetDlgItem(hwnd, id),
                if visible { SW_SHOWNA } else { SW_HIDE },
            );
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
        show(
            MEDIA_STATUS,
            selected == APPEARANCE_PAGE || selected == SPEECH_PAGE,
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
    unsafe { InvalidateRect(GetDlgItem(hwnd, id), ptr::null(), 0) };
}

pub(super) fn layout(mut place: impl FnMut(i32, i32, i32, i32, i32)) {
    place(BRAND, 23, 24, 110, 30);
    place(CAPTION, 24, 59, 110, 23);
    place(WELCOME, 12, 101, 122, 32);
    for (index, (_, _)) in PAGES.iter().enumerate() {
        place(
            NAV_FIRST + index as i32,
            12,
            135 + index as i32 * 34,
            122,
            32,
        );
    }
    place(HEADING, 167, 24, 380, 39);
    place(CLOSE, 613, 24, 119, 36);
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
