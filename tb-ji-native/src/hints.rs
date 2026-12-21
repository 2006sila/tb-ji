use crate::config::Settings;

#[derive(Clone, Copy)]
pub(super) enum Skill {
    Stroke,
    Combo,
    Drag,
    Edge,
    Walk,
    Auto,
    Focus,
    Routine,
    Stats,
    Nickname,
    Rich,
    Return,
    Holiday,
    Birthday,
    Anniversary,
    Search,
}

const IDLE_ORDER: [Skill; 15] = [
    Skill::Stroke,
    Skill::Combo,
    Skill::Drag,
    Skill::Edge,
    Skill::Walk,
    Skill::Auto,
    Skill::Focus,
    Skill::Routine,
    Skill::Stats,
    Skill::Nickname,
    Skill::Rich,
    Skill::Return,
    Skill::Holiday,
    Skill::Birthday,
    Skill::Anniversary,
];

impl Skill {
    const fn bit(self) -> u32 {
        // These bits are persisted in Settings::learned_tips.
        match self {
            Self::Stroke => 1 << 0,
            Self::Combo => 1 << 1,
            Self::Drag => 1 << 2,
            Self::Edge => 1 << 3,
            Self::Auto => 1 << 4,
            Self::Focus => 1 << 5,
            Self::Routine => 1 << 6,
            Self::Stats => 1 << 7,
            Self::Nickname => 1 << 8,
            Self::Rich => 1 << 9,
            Self::Return => 1 << 10,
            Self::Holiday => 1 << 11,
            Self::Birthday => 1 << 12,
            Self::Anniversary => 1 << 13,
            Self::Search => 1 << 14,
            Self::Walk => 1 << 15,
        }
    }

    fn enabled(self, s: &Settings) -> bool {
        match self {
            Self::Stroke => s.emotion_enabled && s.emotion_pet,
            Self::Combo => s.emotion_enabled && s.emotion_clicks,
            Self::Drag => s.drag_throw,
            Self::Edge => s.auto_peek_enabled,
            Self::Walk => s.wander_enabled && s.video_walk,
            Self::Auto => s.autonomy_enabled,
            Self::Focus => s.focus_timer_enabled,
            Self::Routine => s.routine_enabled && s.autonomy_enabled,
            Self::Stats => s.stats_enabled,
            Self::Nickname => s.nickname_enabled,
            Self::Rich => s.richer_lines,
            Self::Return => s.return_greeting,
            Self::Holiday => s.holiday_greetings,
            Self::Birthday => s.birthday_enabled,
            Self::Anniversary => s.anniversary_enabled,
            Self::Search => true,
        }
    }

    fn tip(self, s: &Settings, after_event: bool) -> Option<(Self, &'static str)> {
        if s.learned_tips & self.bit() != 0 {
            return None;
        }
        if matches!(self, Self::Stroke | Self::Combo | Self::Drag | Self::Edge)
            && (s.click_through || s.follow_mouse)
        {
            return None;
        }
        let text = if self.enabled(s) {
            match self {
                Self::Stroke => "不用按鼠标键，在我头顶左右划一个来回，就能摸摸头。",
                Self::Search => "找不到设置？在设置窗口按 Ctrl+F，输入关键词，点结果就能看到高亮的位置。",
                Self::Combo => "试试连续点我两三下，我会害羞；点到第四下，我可会生气哦。",
                Self::Drag => "按住我快速拖动，再顺势松手，就能把我甩出去。",
                Self::Edge => "把我拖到屏幕边缘，我会半隐藏。鼠标靠近边缘，我就会探出来。",
                Self::Walk => "开启「启用双向视频行走」且未单独绑定巡游视频时，我会按左右行走视频起步、循环和收步：距离按整步近似，到边界自动换向收步，短距离可只走起步+收步。",
                Self::Auto => "在「自主活动与分类」里，可以调活动间隔和分类权重。",
                Self::Routine => "作息开着呢，晚上十一点后，我会把自主活动的间隔拉长一倍。",
                Self::Stats => "在「陪伴中心」里，可以看看我们一起度过了多少天。",
                Self::Nickname if s.nickname.trim().is_empty() => {
                    "称呼开着，但还没填写。到「陪伴中心」填好后，台词里的 {称呼} 就会换成你的称呼。"
                }
                Self::Nickname => {
                    "自定义随机台词和点击台词里可以写 {称呼}，我会用你设的称呼说话。"
                }
                Self::Rich if s.stats_enabled => {
                    "丰富台词会结合时段、心情、点击与摸头次数、专注和电量；累计 7 天和 100 小时还会各纪念一次。"
                }
                Self::Rich => {
                    "开启丰富台词后，我会结合时段、心情、专注和电量说话；开启统计后还会记得点击和摸头次数。"
                }
                Self::Return => {
                    "离开不足 5 分钟回来我不特别打招呼；5–30 分钟约 1/3 机会；满 30 分钟和满 2 小时，欢迎会不一样。"
                }
                Self::Holiday => {
                    "元旦、春节、端午、中秋等节日我会送上一句祝福；若当天也是生日或周年，会优先祝贺更重要的纪念日。"
                }
                Self::Birthday if s.birthday.trim().is_empty() => {
                    "生日开着，但日期还没填。到「陪伴中心」填 MM-DD 公历月日，到那天我会优先祝福你。"
                }
                Self::Birthday => {
                    "到你的公历生日那天，我会优先送上祝福；同一天不会再重复周年或节日问候。"
                }
                Self::Anniversary => {
                    "周年从第一次开启「周年纪念」那天起算，下一年的同一天才首次问候，以后每年同月日再见。"
                }
                Self::Focus if after_event => {
                    "在「专注计时」里，可以选常用预设，调整专注和休息时长。"
                }
                Self::Focus => {
                    "右键点我，选择「开始专注」，我就能陪你计时；时长可以在「专注计时」里调整。"
                }
            }
        } else if after_event {
            match self {
                Self::Stroke => "想摸摸头？到「情绪互动」里打开「启用情绪互动」和「抚摸反馈」。",
                Self::Drag => "想试试甩抛？到「拖拽与甩抛」里打开「松手甩出角色」。",
                Self::Edge => "想让我贴边时藏起来？到「桌面行为」里打开「自动贴边半隐藏」。",
                Self::Auto => {
                    "想让我自己活动？到「自主活动与分类」里打开「使用电脑时也自主活动」。"
                }
                Self::Focus => "想让我陪你专注？到「专注计时」里打开「启用专注计时」。",
                Self::Nickname => {
                    "想让我叫出你的称呼？到「陪伴中心」打开称呼，再在自定义台词里写 {称呼}。"
                }
                Self::Rich => "想听更贴合此刻的台词？到「陪伴中心」打开丰富台词。",
                Self::Return => "想让我在你回来时打招呼？到「陪伴中心」打开回归问候。",
                Self::Holiday => "想过节也有祝福？到「陪伴中心」打开节日问候。",
                Self::Birthday => "想收生日祝福？到「陪伴中心」打开生日并填好公历月日。",
                Self::Anniversary => "想纪念我们相遇的日子？到「陪伴中心」打开周年纪念。",
                Self::Combo | Self::Routine | Self::Stats | Self::Walk | Self::Search => {
                    return None;
                }
            }
        } else {
            return None;
        };
        Some((self, text))
    }
}

pub(super) fn learn(s: &mut Settings, skill: Skill) -> bool {
    let bit = skill.bit();
    if s.learned_tips & bit != 0 {
        return false;
    }
    s.learned_tips |= bit;
    true
}

// The caller commits both the returned skill and the day after showing the tip.
pub(super) fn pick(s: &Settings, day: u32, event: Option<Skill>) -> Option<(Skill, &'static str)> {
    if !s.daily_tips || s.last_tip_day == day {
        return None;
    }
    match event {
        // A click streak introduces a different gesture; record the skill taught.
        Some(Skill::Combo) => Skill::Stroke.tip(s, true),
        Some(skill) => skill.tip(s, true),
        None => IDLE_ORDER.into_iter().find_map(|skill| skill.tip(s, false)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u32 = 20261231;
    const TOMORROW: u32 = 20270101;

    #[test]
    fn learns_each_skill_once_without_changing_the_day_or_other_bits() {
        let mut s = Settings {
            daily_tips: false,
            learned_tips: 1 << 31,
            last_tip_day: DAY,
            ..Settings::default()
        };
        for skill in IDLE_ORDER {
            assert!(learn(&mut s, skill));
            assert!(!learn(&mut s, skill));
        }
        assert_eq!(s.learned_tips.count_ones(), 1 + IDLE_ORDER.len() as u32);
        assert_ne!(s.learned_tips & (1 << 31), 0);
        assert_eq!(s.last_tip_day, DAY);
    }

    #[test]
    fn companion_tips_respect_old_progress_and_inactive_autonomy() {
        let mut settings = Settings {
            learned_tips: 0b111111,
            routine_enabled: true,
            autonomy_enabled: false,
            ..Settings::default()
        };
        assert!(pick(&settings, DAY, None).is_none());
        settings.stats_enabled = true;
        assert!(matches!(
            pick(&settings, DAY, None),
            Some((Skill::Stats, _))
        ));
        settings.autonomy_enabled = true;
        assert!(matches!(
            pick(&settings, DAY, None),
            Some((Skill::Routine, _))
        ));
    }

    #[test]
    fn both_sources_respect_daily_opt_out_and_same_day_even_for_other_skills() {
        let mut s = Settings {
            daily_tips: false,
            ..Settings::default()
        };
        for event in [None, Some(Skill::Drag)] {
            assert!(pick(&s, DAY, event).is_none());
        }
        s.daily_tips = true;
        let (skill, _) = pick(&s, DAY, None).unwrap();
        assert!(learn(&mut s, skill));
        s.last_tip_day = DAY;
        for event in [None, Some(Skill::Drag)] {
            assert!(pick(&s, DAY, event).is_none());
            assert!(pick(&s, TOMORROW, event).is_some());
        }
    }

    #[test]
    fn combo_teaches_stroke_and_does_not_fall_back_to_an_unrelated_tip() {
        let mut s = Settings::default();
        let (skill, _) = pick(&s, DAY, Some(Skill::Combo)).unwrap();
        assert!(matches!(skill, Skill::Stroke));
        assert!(learn(&mut s, skill));
        assert!(pick(&s, TOMORROW, Some(Skill::Combo)).is_none());
        assert!(matches!(pick(&s, TOMORROW, None), Some((Skill::Combo, _))));
    }

    #[test]
    fn idle_prioritizes_stroke_and_skips_unavailable_activities() {
        let mut s = Settings {
            emotion_enabled: false,
            drag_throw: false,
            auto_peek_enabled: false,
            autonomy_enabled: false,
            focus_timer_enabled: false,
            ..Settings::default()
        };
        assert!(pick(&s, DAY, None).is_none());
        s.emotion_enabled = true;
        s.emotion_pet = true;
        s.autonomy_enabled = true;
        s.emotion_clicks = false;
        assert!(matches!(pick(&s, DAY, None), Some((Skill::Stroke, _))));
        assert!(learn(&mut s, Skill::Stroke));
        assert!(matches!(pick(&s, DAY, None), Some((Skill::Auto, _))));
        assert!(learn(&mut s, Skill::Auto));
        assert!(pick(&s, DAY, None).is_none());
    }

    #[test]
    fn disabled_event_tips_explain_how_to_enable_the_feature() {
        let mut s = Settings {
            emotion_pet: false,
            drag_throw: false,
            auto_peek_enabled: false,
            ..Settings::default()
        };
        let (skill, text) = pick(&s, DAY, Some(Skill::Combo)).unwrap();
        assert!(matches!(skill, Skill::Stroke));
        assert!(text.contains("抚摸反馈"));
        let (skill, text) = pick(&s, DAY, Some(Skill::Drag)).unwrap();
        assert!(matches!(skill, Skill::Drag));
        assert!(text.contains("松手甩出角色"));
        let (skill, text) = pick(&s, DAY, Some(Skill::Edge)).unwrap();
        assert!(matches!(skill, Skill::Edge));
        assert!(text.contains("自动贴边半隐藏"));
        s.drag_throw = true;
        assert!(matches!(
            pick(&s, DAY, Some(Skill::Drag)),
            Some((Skill::Drag, text)) if text.contains("快速拖动")
        ));
    }

    #[test]
    fn matching_events_take_priority_over_an_unlearned_stroke() {
        let s = Settings {
            autonomy_enabled: true,
            focus_timer_enabled: true,
            ..Settings::default()
        };
        assert!(matches!(
            pick(&s, DAY, Some(Skill::Auto)),
            Some((Skill::Auto, text)) if text.contains("分类权重")
        ));
        assert!(matches!(
            pick(&s, DAY, Some(Skill::Focus)),
            Some((Skill::Focus, text)) if text.contains("常用预设")
        ));
        assert!(matches!(pick(&s, DAY, None), Some((Skill::Stroke, _))));
        assert_eq!(s.learned_tips, 0);
        assert_eq!(s.last_tip_day, 0);
    }

    #[test]
    fn all_learned_skills_stay_silent_on_the_next_day() {
        let mut s = Settings {
            drag_throw: true,
            auto_peek_enabled: true,
            autonomy_enabled: true,
            last_tip_day: DAY,
            ..Settings::default()
        };
        for skill in IDLE_ORDER {
            learn(&mut s, skill);
        }
        assert!(pick(&s, TOMORROW, None).is_none());
        for skill in IDLE_ORDER {
            assert!(pick(&s, TOMORROW, Some(skill)).is_none());
        }
    }

    #[test]
    fn walk_tip_explains_bidirectional_video_only_when_enabled() {
        let mut s = Settings {
            learned_tips: u32::MAX & !Skill::Walk.bit(),
            ..Settings::default()
        };
        assert!(pick(&s, DAY, None).is_none());
        s.wander_enabled = true;
        assert!(pick(&s, DAY, None).is_none());
        s.video_walk = true;
        let (skill, text) = pick(&s, DAY, None).unwrap();
        assert!(matches!(skill, Skill::Walk));
        assert!(text.contains("双向视频行走"));
        assert!(text.contains("整步"));
        assert!(text.contains("短距离"));
    }

    #[test]
    fn pointer_modes_skip_pointer_play_but_not_focus() {
        for (click_through, follow_mouse) in [(true, false), (false, true)] {
            let s = Settings {
                click_through,
                follow_mouse,
                drag_throw: true,
                auto_peek_enabled: true,
                autonomy_enabled: false,
                focus_timer_enabled: true,
                ..Settings::default()
            };
            for event in [Skill::Stroke, Skill::Combo, Skill::Drag, Skill::Edge] {
                assert!(pick(&s, DAY, Some(event)).is_none());
            }
            assert!(matches!(pick(&s, DAY, None), Some((Skill::Focus, _))));
        }
    }
}
