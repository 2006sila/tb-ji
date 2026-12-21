use super::*;
use crate::guide::ARTICLES;
use windows_sys::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH,
    TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};

pub(crate) const INLINE: i32 = 2360;
const LINKS: &[(i32, &str)] = &[
    (IDLE_ACTIONS, "区分空闲"),
    (PEEK, "摆放桌宠"),
    (BREAK_NUDGE, "休息提醒"),
    (BATTERY_REACTIONS, "接电"),
    (EMOTION_PET, "用摸头"),
    (DRAG_THROW, "拖动、"),
    (AUTO_ENABLED, "开启自主"),
    (AUTO_PAIRS, "区分空闲"),
    (ROUTINE_ENABLED, "作息如何"),
    (STATS_ENABLED, "陪伴统计如何"),
    (NAME_ON, "让台词叫出"),
    (RICH_ON, "丰富台词如何"),
    (RETURN_ON, "离开再回来"),
    (HOLIDAY_ON, "节日、生日与周年"),
    (BIRTH_ON, "节日、生日与周年"),
    (ANNIV_ON, "节日、生日与周年"),
];
pub(crate) const END: i32 = INLINE + LINKS.len() as i32;
pub(super) fn inline(field: i32) -> Option<i32> {
    LINKS
        .iter()
        .position(|&(key, _)| key == field)
        .map(|n| INLINE + n as i32)
}
fn linked(id: i32) -> usize {
    let prefix = LINKS[(id - INLINE) as usize].1;
    ARTICLES
        .iter()
        .position(|a| a.title.starts_with(prefix))
        .expect("linked tutorial")
}
pub(super) fn destination(id: i32, page: i32) -> usize {
    if id == manual::HELP {
        article(page)
    } else {
        linked(id)
    }
}

#[test]
fn inline_buttons_link_to_unique_tutorials() {
    for &(field, prefix) in LINKS {
        assert_eq!(
            ARTICLES
                .iter()
                .filter(|a| a.title.starts_with(prefix))
                .count(),
            1,
            "{field}"
        );
    }
}

pub(super) fn article(page: i32) -> usize {
    ARTICLES
        .iter()
        .position(|a| a.target == page)
        .expect("settings page must have a guide article")
}

fn tool(hwnd: HWND, id: i32, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        // The native executable uses the classic common controls (TTTOOLINFO_V2_SIZE).
        cbSize: mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd,
        uId: unsafe { GetDlgItem(hwnd, id) } as usize,
        lpszText: text.as_mut_ptr(),
        ..Default::default()
    }
}

pub(super) fn install(hwnd: HWND) -> io::Result<()> {
    let tip = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            TOOLTIPS_CLASSW,
            ptr::null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            hwnd,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        )
    };
    if tip.is_null() {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        SetWindowLongPtrW(GetDlgItem(hwnd, manual::HELP), GWLP_USERDATA, tip as isize);
        SendMessageW(
            tip,
            TTM_SETMAXTIPWIDTH,
            0,
            physical(255, layout_dpi(hwnd)) as isize,
        );
    }
    let add = |id, text: &str| -> io::Result<()> {
        let mut wide = window::wide(text);
        let info = tool(hwnd, id, &mut wide);
        if info.uId == 0
            || unsafe { SendMessageW(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize) } == 0
        {
            return Err(io::Error::other(format!("无法添加设置项 {id} 的操作提示")));
        }
        Ok(())
    };
    for (id, text) in [
        (manual::HELP, "点击查看当前页面的操作指南。"),
        (manual::SEARCH, "按 Ctrl+F 搜索设置。点结果定位对应控件，也可以切换到教程。"),
        (
            THROUGH,
            "开启后鼠标会穿过角色。可从托盘菜单解除，快捷键在系统页查看。",
        ),
        (PEEK, "把角色拖到工作区边缘，移开鼠标后自动收起。"),
        (
            PEEK_VISIBLE,
            "角色收起时留在屏幕上的宽度。数值越大，露出的部分越多。",
        ),
        (
            PEEK_TRIGGER,
            "鼠标靠近隐藏角色时的恢复距离。调大后不用靠得那么近。",
        ),
        (
            IDLE_ACTIONS,
            "电脑一段时间没有输入后才播放。使用电脑时也想看动作，可开启自主活动。",
        ),
        (AUTO_ENABLED, "按设定间隔尝试播放，不需要停止使用电脑。"),
        (
            ROUTINE_ENABLED,
            "根据电脑本地时间调整自主活动间隔和分类权重。需同时开启自主活动。",
        ),
        (
            STATS_ENABLED,
            "只在角色可见时累计。关闭后暂停记录，保留已有统计。累计与里程碑随配置和备份保存。",
        ),
        (
            NAME_ON,
            "开启并填写称呼后，自定义随机和点击台词里的 {称呼} 会替换为你的称呼；关闭或留空时显示「你」。",
        ),
        (
            NAME_EDIT,
            "最多 16 个 UTF-16 单元，一个表情可能占两个。关闭称呼或留空时显示「你」；动作联动按原文匹配。",
        ),
        (
            RICH_ON,
            "让内置随机台词结合时段、心情、点击与摸头次数、专注和电量。需开启随机台词；统计开启时，累计 7 天与 100 小时各纪念一次。",
        ),
        (
            RETURN_ON,
            "离开不足 5 分钟不问候；5–30 分钟约 1/3 机会；满 30 分钟与满 2 小时各有不同欢迎。需开启「台词」页的随机自言自语（随机台词）；静默、全屏、睡眠等期间不补播。",
        ),
        (
            HOLIDAY_ON,
            "在元旦、春节、元宵、情人节、七夕、劳动节、儿童节、端午、中秋、国庆、万圣节和圣诞送上祝福。需开启随机台词；生日和周年优先，同一天仅一条。",
        ),
        (
            BIRTH_ON,
            "到公历生日当天送上祝福，优先于周年和节日。生日可留空；需开启随机台词，同一天只问候一次。",
        ),
        (
            BIRTH_EDIT,
            "公历月-日，格式 MM-DD，例如 09-25；留空则不触发。生日优先于周年，周年优先于节日。",
        ),
        (
            ANNIV_ON,
            "从第一次开启当天起算周年，下一年起每年同一公历月日问候；关闭再开不会重算。需开启随机台词；生日优先于周年，周年优先于节日，同一天仅一条。",
        ),
        (
            CUSTOM_LINES,
            "每行一条随机台词，最多保留前 50 条非空内容。可写 {称呼}，未开启或留空时显示「你」。",
        ),
        (
            CLICK_LINES,
            "每行一条点击台词，最多保留前 50 条非空内容。可写 {称呼}，未开启或留空时显示「你」。",
        ),
        (
            STATS_CLEAR,
            "确认后清空本机统计。若开关仍打开，将从当前时间重新累计。",
        ),
        (
            AUTO_COOL,
            "这个动作随机播放后要等多久才可再次入选。手动点播不受限制。",
        ),
        (
            AUTO_PAIRS,
            "适合的自主动作可连续播放，最长三段连续行为，例如小憩后伸懒腰。",
        ),
        (
            ACTION_WEIGHT,
            "候选动作中权重越大，被抽中的机会越大。权重不是百分比。",
        ),
        (
            ACTION_NEXT,
            "播放结束后接着播放指定动作。选择待机可结束动作链。",
        ),
        (ACTION_GROUP, "按顺序预览整组动作，检查各段的衔接。"),
        (
            EMOTION_ENABLED,
            "开启后可以分别调整摸头、连点、分区和拖动回应。",
        ),
        (
            EMOTION_CLICKS,
            "相邻点击间隔不超过 3 秒，第二次开始害羞，第四次生气。",
        ),
        (
            EMOTION_PET,
            "不用按键，在头部左右来回移动鼠标。两次摸头至少间隔 5 秒。",
        ),
        (EMOTION_ZONES, "分别点击头部、身体和脚部，试试不同的回应。"),
        (EMOTION_DRAG, "10 秒内拖动 3 次，落地后可能表示不满。"),
        (
            WANDER_ENABLED,
            "角色空闲时自动走动。鼠标跟随、睡眠等状态会暂停巡游。",
        ),
        (
            WANDER_DISTANCE,
            "单段想移动的目标距离，单位为像素。双向视频行走距离按整步近似，短距离可只走起步+收步；偏好方向放不下完整起步和收步时会改走反向，两边都不够才回退原地轻快踏步。其他模式沿用原移动规则。",
        ),
        (
            WANDER_MOVEMENT,
            "普通巡游每段移动的时长。开启双向视频行走后由视频节奏决定，此滑条不生效。",
        ),
        (
            VIDEO_WALK,
            "开启后，未显式绑定单段巡游视频时，自主巡游用内置左右行走视频，每段为起步、若干完整循环（可为 0）和收步：距离按整步近似，到边界自动换向收步，短距离可只走起步+收步。片段不可用时回退原地轻快踏步；显式绑定保持原步态。",
        ),
        (
            SPEECH_FOLLOW,
            "先把气泡拖到合适的位置，再开启跟随，移动角色时保留相对位置。",
        ),
        (
            bindings::PAGE,
            "选择台词并绑定动作，出现这句台词时可一起播放。",
        ),
        (
            BATTERY_REACTIONS,
            "用电池时，首次低于 20% 和 10% 分别提醒。开启台词才能看到气泡。",
        ),
        (
            FULL_SCREEN_HIDE,
            "全屏时收起，退出全屏后恢复。普通最大化不会触发。",
        ),
        (DRAG_THROW, "按住角色快速拖动后松手。飞行中也能重新抓住。"),
        (PRESETS_OPEN, "打开配置预设，保存或切换常用配置。"),
        (REMINDERS_OPEN, "打开自定义提醒，添加和管理自己的提醒。"),
        (UPDATE_CHECK, "检查 TB 姬是否有新版本可用。"),
        (
            ACTION_HISTORY_OPEN,
            "查看动作实际开始播放的历史记录，按播放来源分类查看。未能开始的播放不会记录。",
        ),
        (
            INTERACTION_EVENTS_OPEN,
            "打开互动事件规则，为点击、摸头、专注结束和工作完成设置动作与台词。",
        ),
    ] {
        add(id, text)?;
    }
    for id in INLINE..END {
        add(id, ARTICLES[linked(id)].hint)?;
    }
    for id in GROUP_FIRST..=GROUP_LAST {
        add(
            id,
            "先按分类权重抽取类别，再从该类中选择动作。设为 0 可排除这类自主活动。",
        )?;
    }
    Ok(())
}

pub(super) fn update(hwnd: HWND, page: i32) {
    if matches!(page, pages::WELCOME | manual::SEARCH) {
        return;
    }
    let mut text = window::wide(&format!(
        "{}\n点击查看相关教程。",
        ARTICLES[article(page)].hint
    ));
    let info = tool(hwnd, manual::HELP, &mut text);
    unsafe {
        let tip = GetWindowLongPtrW(info.uId as HWND, GWLP_USERDATA) as HWND;
        SendMessageW(tip, TTM_UPDATETIPTEXTW, 0, &info as *const _ as isize);
    }
}
