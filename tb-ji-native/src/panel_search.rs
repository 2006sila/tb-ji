use super::*;
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub page: i32,
    pub section: &'static str,
    pub field: i32,
    pub title: &'static str,
}

struct Entry {
    hit: Hit,
    name: String,
    aliases: &'static str,
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn location(field: i32) -> (i32, &'static str) {
    match field {
        THEME => (pages::APPEARANCE_PAGE, "外观"),
        SQUASH | PRESS_MODE..=PRESS_COMBO_SPEED => (grid::INTERACT, "按压"),
        DRAG_ELASTIC..=IMPACT_FEEDBACK => (THROW_PAGE, "拖拽与甩抛"),
        EMOTION_ENABLED..=EMOTION_LINES => (EMOTION_PAGE, "情绪互动"),
        ROUTINE_ENABLED..=STATS_CLEAR | NAME_ON..=ANNIV_ON => (COMPANION_PAGE, "陪伴中心"),
        AUTO_ENABLED
        | AUTO_INTERVAL
        | GROUP_FIRST..=GROUP_LAST
        | AUTO_PICK..=AUTO_COOL
        | AUTO_PERIOD
        | AUTO_FESTIVAL
        | AUTO_PAIRS
        | AUTO_QUIET..=AUTO_LIVELY => (AUTO_PAGE, "自主活动"),
        bindings::AMBIENT..bindings::END => (bindings::PAGE, "动作联动"),
        grid::BATCH_SELECT_PAGE..=grid::BATCH_SPEED_200 => (grid::PAGE, "批量"),
        ACTION_PAGE..=ACTION_FILTER | ACTION_FAVORITE | ACTION_SPEED | pages::ADVANCED => {
            (ACTION_PAGE, "动作中心")
        }
        ACTION_HISTORY_OPEN => (ACTION_PAGE, "动作中心"),
        INTERACTION_EVENTS_OPEN => (grid::INTERACT, "互动行为"),
        _ => pages::setting_location(field).expect("searchable control must have a page"),
    }
}

fn aliases(field: i32) -> &'static str {
    match field {
        IDLE_ENABLED => "睡觉 入睡 休眠 睡眠 自动睡觉 睡着",
        SLEEP_DELAY => "多久睡觉 入睡时间 睡觉时间",
        IDLE_WAKE => "叫醒 醒来 唤醒",
        DREAM_TALK => "梦话 说梦话",
        SNAP => "吸附 吸边 贴边 边缘吸附 磁吸",
        PEEK => "半隐藏 自动隐藏 贴边隐藏 躲起来",
        PEEK_VISIBLE => "露出宽度 露出多少",
        PEEK_TRIGGER => "唤回距离 恢复距离",
        PROXIMITY => "靠近感应 悬停 鼠标靠近",
        THROUGH => "穿透 点击穿透",
        FOLLOW => "跟随鼠标 鼠标跟随 追鼠标",
        PIN => "置底 底部固定",
        SCALE => "大小 缩放 放大 缩小 尺寸",
        MIRROR => "翻转 左右反转",
        HIDE_GEAR => "齿轮 设置按钮",
        THEME => "深色 浅色 黑暗 夜间模式 换肤",
        AVATAR_OPEN => "头像 换图 自定义角色 gif",
        BIRTH_EDIT => "生日 生日日期 修改生日 填写生日",
        NAME_EDIT => "昵称 称呼 名字 改名",
        RETURN_ON => "欢迎回来 离开 回归",
        RICH_ON => "里程碑 场景台词",
        STATS_ENABLED => "统计 陪伴时长 天数",
        HOLIDAY_ON => "节日 农历 春节 中秋 七夕",
        ANNIV_ON => "周年 纪念日",
        EMOTION_PET => "摸头 抚摸 摸摸头 安抚",
        EMOTION_CLICKS => "连击 害羞 生气",
        DRAG_THROW => "甩抛 丢出去 扔出去",
        PRESS_MODE => "q弹 不倒翁 按压 压扁",
        CLICK_MODE => "点击 点击动画 点击反应",
        AUTO_ENABLED => "自主活动 随机播放 自动播放",
        AUTO_COOL => "冷却 cd",
        WANDER_ENABLED => "巡游 散步 走路 自动移动",
        WANDER_DISTANCE => "单段移动距离 移动距离 巡游距离 行走距离 目标位移 走多远",
        WANDER_MOVEMENT => "单段移动时长 移动时长 巡游时长",
        VIDEO_WALK => "双向行走 双向视频行走 双向走路 双向巡游 左右行走 视频行走 行走视频 走路视频 行走动画 走路动画 视频巡游 步幅 踏步 跟随踏步",
        SPEECH => "说话 台词 自言自语 随机台词",
        KEEP_SPEECH => "气泡 对话框 常驻",
        OPACITY => "透明度 气泡透明度",
        SPEECH_FOLLOW => "气泡跟随 跟随角色",
        CUSTOM_LINES => "自定义台词 随机说话",
        CLICK_LINES => "点击台词 点击回复",
        ACTION_SPEED => "倍速 速度 播放速度 快放 慢放",
        ACTION_SEAM => "接缝对比 接缝 衔接检查",
        ACTION_GROUP => "整组预览 套组",
        ACTION_PREVIEW => "试播 预览动作",
        ACTION_IMPORT => "导入视频 webm",
        pages::ADVANCED => "画面 脚点 校准 偏移 比例 禁止镜像",
        FOCUS_ENABLED => "专注 番茄钟 计时器",
        BREAK_NUDGE => "久坐 休息提醒",
        LAUNCH_AT_LOGIN => "开机启动 自启 开机自启",
        FULL_SCREEN_HIDE => "全屏 游戏 免打扰",
        BATTERY_REACTIONS => "电池 充电 低电量",
        QUIET => "静默 安静 勿扰",
        BACKUP_EXPORT => "备份 导出配置",
        BACKUP_RESTORE => "导入配置 还原配置",
        DIAGNOSTICS_EXPORT => "诊断 日志",
        PRESETS_OPEN => "预设 配置预设 保存预设 切换预设 配置方案 方案 场景",
        REMINDERS_OPEN => "提醒 自定义提醒 定时提醒 喝水 喝水提醒 久坐提醒 下班 下班提醒 每日提醒 暂停提醒",
        UPDATE_CHECK => "更新 检查更新 升级 新版本 版本更新",
        ACTION_HISTORY_OPEN => "播放历史 动作记录 播放记录 最近播放 历史记录 触发记录",
        INTERACTION_EVENTS_OPEN => "自定义互动事件 事件规则 互动记录 互动历史 事件记录",
        AUTO_PAIRS => "连续动作 动作组合 连续播放 连播 两段 三段",
        _ if HOTKEY_FIELDS.contains(&field) => "快捷键 热键",
        _ => "",
    }
}

static INDEX: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let extra = [
        (THEME, "切换主题"),
        (SPEECH_BACKGROUND, "气泡背景色"),
        (SPEECH_TEXT_COLOR, "文字颜色"),
        (CUSTOM_LINES, "自定义随机台词"),
        (CLICK_LINES, "自定义点击台词"),
        (NAME_EDIT, "填写称呼"),
        (BIRTH_EDIT, "填写生日"),
        (STATS_CLEAR, "清空统计"),
        (AUTO_INCLUDE, "参与自主活动"),
        (AUTO_QUIET, "安静档"),
        (AUTO_NORMAL, "日常档"),
        (AUTO_LIVELY, "活泼档"),
        (grid::CHOOSE_CLICK, "选择点击动作"),
        (grid::CHOOSE_IDLE, "选择空闲动作"),
        (FOCUS_SAVE_PRESET, "保存当前时长"),
        (LAUNCH_AT_LOGIN, "登录 Windows 时启动"),
        (FULL_SCREEN_HIDE, "全屏时自动隐藏"),
        (RESUME_GREETING, "系统唤醒时打招呼"),
        (BATTERY_REACTIONS, "电源与电量互动"),
        (QUIET, "静默模式"),
        (BACKUP_EXPORT, "备份配置"),
        (BACKUP_RESTORE, "恢复配置"),
        (DIAGNOSTICS_EXPORT, "导出诊断"),
        (PRESETS_OPEN, "配置预设"),
        (REMINDERS_OPEN, "自定义提醒"),
        (UPDATE_CHECK, "检查更新"),
        (ACTION_HISTORY_OPEN, "动作历史"),
        (INTERACTION_EVENTS_OPEN, "互动事件"),
        (ACTION_QUERY, "搜索动作"),
        (ACTION_FILTER, "筛选动作"),
        (ACTION_ENABLED, "启用动作"),
        (ACTION_FAVORITE, "收藏动作"),
        (ACTION_LABEL, "动作名称"),
        (ACTION_TRIGGER, "触发方式"),
        (ACTION_WEIGHT, "随机权重"),
        (ACTION_NEXT, "后续动作"),
        (pages::ADVANCED, "画面与脚点"),
        (ACTION_PACK_IN, "导入动作包"),
        (ACTION_PACK_OUT, "导出动作包"),
        (ACTION_PREVIEW, "试播动作"),
        (ACTION_REMOVE, "移除动作"),
        (ACTION_SEAM, "衔接检查"),
        (ACTION_GROUP, "动作套组"),
        (grid::BATCH_ENABLE, "批量启用"),
        (grid::BATCH_DISABLE, "批量停用"),
        (grid::BATCH_FASTER, "批量倍速"),
        (bindings::AMBIENT, "随机台词绑定"),
        (bindings::CLICK, "点击台词绑定"),
    ];
    let sliders = SLIDERS
        .into_iter()
        .chain(WANDER_SLIDERS)
        .chain([SPEED_SLIDER, COOL_SLIDER])
        .map(|(id, title, _, _)| (id, title));
    CHECKBOXES
        .into_iter()
        .chain(WANDER_CHECKS)
        .chain(WANDER_COMBOS)
        .chain(OTHER_COMBOS)
        .chain(MEDIA_BUTTONS)
        .chain(sliders)
        .chain(extra)
        .chain(HOTKEY_FIELDS.into_iter().zip(crate::hotkeys::LABELS))
        .chain(bindings::combos().skip(4))
        .map(|(field, title)| {
            let (page, section) = location(field);
            Entry {
                hit: Hit {
                    field,
                    title: match field {
                        IDLE_ENABLED => "空闲与自动睡眠",
                        BREAK_NUDGE => "50 分钟休息提醒",
                        AUTO_ENABLED => "启用自主活动",
                        EMOTION_AUTO => "心情影响自主动作",
                        FOCUS_NOTIFY => "到期系统通知",
                        LAUNCH_AT_LOGIN => "登录时启动",
                        _ => title,
                    },
                    page,
                    section,
                },
                name: normalized(title),
                aliases: aliases(field),
            }
        })
        .collect()
});

pub(super) fn find(query: &str) -> Vec<Hit> {
    let q = normalized(query);
    let entries = INDEX.as_slice();
    if q.is_empty() {
        return [
            SCALE,
            SNAP,
            IDLE_ENABLED,
            ACTION_SPEED,
            BIRTH_EDIT,
            BACKUP_EXPORT,
        ]
        .into_iter()
        .map(|field| entries.iter().find(|e| e.hit.field == field).unwrap().hit)
        .collect();
    }
    let mut matches = Vec::new();
    for e in entries {
        let rank = if e.name == q || e.aliases.split_ascii_whitespace().any(|s| s == q) {
            0
        } else if e.name.contains(&q) || e.hit.title.contains(&q) {
            1
        } else if e.aliases.contains(&q) {
            2
        } else if e.hit.section.contains(&q) {
            3
        } else {
            continue;
        };
        matches.push((rank, e.hit));
    }
    matches.sort_by_key(|(rank, _)| *rank);
    matches.into_iter().map(|(_, hit)| hit).collect()
}

#[test]
fn colloquial_queries_open_the_primary_control_before_related_options() {
    for (word, field) in [
        (" 睡觉 ", IDLE_ENABLED),
        ("喝水", REMINDERS_OPEN),
        ("配置预设", PRESETS_OPEN),
        ("动作历史", ACTION_HISTORY_OPEN),
        ("播放历史", ACTION_HISTORY_OPEN),
        ("互动事件", INTERACTION_EVENTS_OPEN),
        ("自定义互动事件", INTERACTION_EVENTS_OPEN),
        ("互动记录", INTERACTION_EVENTS_OPEN),
        ("三段", AUTO_PAIRS),
        ("检查更新", UPDATE_CHECK),
        ("双向行走", VIDEO_WALK),
        ("双向视频行走", VIDEO_WALK),
        ("走路视频", VIDEO_WALK),
        ("单段移动距离", WANDER_DISTANCE),
        ("吸附", SNAP),
        ("生日", BIRTH_EDIT),
        ("q 弹", PRESS_MODE),
        ("摸头", EMOTION_PET),
        ("倍速", ACTION_SPEED),
    ] {
        assert_eq!(find(word)[0].field, field, "{word}");
    }
    assert!(find("不存在的功能xyz").is_empty());
}
