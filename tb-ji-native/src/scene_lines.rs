//! Scene-aware companion lines: time of day, mood, accumulated interactions,
//! milestones and a few one-off situations.
//!
//! Callers handle custom-line priority and speech switches, and prefix the
//! nickname when appropriate; every line here is the bare sentence.

use crate::{config::Settings, emotion::Mood};

const MORNING_LINES: [&str; 4] = [
    "早晨的空气很轻，今天也慢慢开始吧。",
    "天亮啦，先喝口温水再忙也不迟。",
    "新的一天，从小小的伸懒腰开始。",
    "早上好，我在这儿陪你醒醒神。",
];

const DAYTIME_LINES: [&str; 4] = [
    "白天的时间走得快，记得停下来歇一会儿。",
    "忙到一半啦，起来动动肩膀吧。",
    "午饭吃了吗？别饿着肚子忙呀。",
    "窗边有风，抬头看看远处吧。",
];

const EVENING_LINES: [&str; 4] = [
    "傍晚的光软下来了，今天也辛苦了。",
    "天色暗了，手边的事可以慢慢收尾啦。",
    "傍晚啦，记得吃顿热乎的晚饭。",
    "晚风正好，出门走两步也不错。",
];

const LATE_NIGHT_LINES: [&str; 4] = [
    "夜深了，周围都安静下来了。",
    "这个点还醒着呀？我陪你一会儿。",
    "夜里凉，记得添件衣服。",
    "灯关小一点吧，眼睛也要休息。",
];

const NORMAL_LINES: [&str; 4] = [
    "嗯，我在呢，有事随时叫我。",
    "今天也平平常常的，就很好。",
    "发会儿呆也没关系，我陪你。",
    "轻轻松松的，才是好日子呀。",
];

const HAPPY_LINES: [&str; 4] = [
    "今天心情亮晶晶的，做什么都起劲！",
    "嘿嘿，一想到你在，我就很开心。",
    "心里像揣了颗小太阳，暖乎乎的。",
    "好心情要分你一半，接住啦！",
];

const SHY_LINES: [&str; 4] = [
    "别、别一直看着我呀，我会不好意思的。",
    "被你这样惦记着，脸都要红啦。",
    "我没事，就是心跳有点快……",
    "再夸我，我可就不知道怎么接话啦。",
];

const ANGRY_LINES: [&str; 4] = [
    "哼，我还在生气呢，不过……你哄哄我也行。",
    "先让我鼓一会儿腮帮子嘛。",
    "今天的我有点气鼓鼓的，别逗我啦。",
    "哼，别以为戳一下我就会消气。",
];

const EARLY_INTERACTION_LINES: [&str; 3] = [
    "你已经来找我玩过啦，我很开心。",
    "每一次点击和摸头，我都悄悄记着呢。",
    "以后也请多多指教呀。",
];

const FAMILIAR_INTERACTION_LINES: [&str; 3] = [
    "我们互动好多次啦，我越来越习惯你在身边了。",
    "这么多次点击和摸头，早就把你记熟啦。",
    "有你在旁边，普通的一天也变热闹了。",
];

const CLOSE_INTERACTION_LINES: [&str; 3] = [
    "数不清的点击和摸头，都变成我赖着你的理由啦。",
    "这么多回互动下来，你早就是我重要的人啦。",
    "每次你点我摸我，我都觉得好安心。",
];

const EARLY_INTERACTION_MAX: u64 = 29;
const FAMILIAR_INTERACTION_MAX: u64 = 199;

const SEVEN_DAYS_LINE: &str = "不知不觉，我们已经相伴满 7 天啦。";
const HUNDRED_HOURS_LINE: &str = "累计陪伴满 100 小时啦，谢谢你把这些时光分给我。";

/// Bit for the 7-day milestone in [`Settings::milestones`].
pub(crate) const MILESTONE_SEVEN_DAYS: u8 = 1 << 0;
/// Bit for the 100-hour milestone in [`Settings::milestones`].
pub(crate) const MILESTONE_HUNDRED_HOURS: u8 = 1 << 1;

const FOCUS_DONE_LINES: [&str; 6] = [
    "这一轮专注完成啦，辛苦你了！",
    "叮——专注时间到，起来伸个懒腰吧。",
    "又坚持完一轮，你真的好棒。",
    "认真了这么久，先喝口水歇一歇吧。",
    "专注结束！给自己一点小奖励吧。",
    "这一轮稳稳地完成了，我替你开心。",
];

const LOW_POWER_LINES: [&str; 6] = [
    "电量快见底啦，先找充电器好不好？",
    "我有点没力气了……你快插上电源吧。",
    "低电量提醒：先保存手头的事，再充个电。",
    "快没电啦，别让我在最后一格电时担心你。",
    "电量红红的了，歇一下，顺手把我接上电源吧。",
    "撑不住啦……充上电我再陪你继续玩。",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Period {
    Morning,
    Daytime,
    Evening,
    LateNight,
}

fn period(hour: u16) -> Period {
    match hour {
        5..=10 => Period::Morning,
        11..=17 => Period::Daytime,
        18..=22 => Period::Evening,
        _ => Period::LateNight,
    }
}

fn period_lines(period: Period) -> &'static [&'static str] {
    match period {
        Period::Morning => &MORNING_LINES,
        Period::Daytime => &DAYTIME_LINES,
        Period::Evening => &EVENING_LINES,
        Period::LateNight => &LATE_NIGHT_LINES,
    }
}

fn mood_lines(mood: Mood) -> &'static [&'static str] {
    match mood {
        Mood::Normal => &NORMAL_LINES,
        Mood::Happy => &HAPPY_LINES,
        Mood::Shy => &SHY_LINES,
        Mood::Angry => &ANGRY_LINES,
    }
}

fn stats_lines(interactions: u64) -> &'static [&'static str] {
    if interactions == 0 {
        &[]
    } else if interactions <= EARLY_INTERACTION_MAX {
        &EARLY_INTERACTION_LINES
    } else if interactions <= FAMILIAR_INTERACTION_MAX {
        &FAMILIAR_INTERACTION_LINES
    } else {
        &CLOSE_INTERACTION_LINES
    }
}

/// Picks an ambient line by the four daily periods, the pet's mood and the
/// recorded click/pet count.
///
/// The caller must already have ruled out custom lines and checked the
/// speech/richer-line switches. Interaction counts only contribute while
/// `stats_enabled` is on. `roll` is a normalized `0..=1` draw covering every
/// candidate; when it lands on `previous`, the next candidate is used so the
/// same ambient line is not spoken twice in a row.
pub(crate) fn ambient(
    s: &Settings,
    hour: u16,
    mood: Mood,
    roll: f64,
    previous: Option<&str>,
) -> &'static str {
    let interactions = if s.stats_enabled {
        s.companion.interactions()
    } else {
        0
    };
    let groups: [&'static [&'static str]; 3] = [
        period_lines(period(hour)),
        mood_lines(mood),
        stats_lines(interactions),
    ];
    let total = groups.iter().map(|group| group.len()).sum::<usize>();
    let mut index = pick_index(total, roll);
    let mut chosen = line_at(&groups, index);
    if previous == Some(chosen) {
        index = (index + 1) % total;
        chosen = line_at(&groups, index);
    }
    chosen
}

fn line_at(groups: &[&'static [&'static str]], mut index: usize) -> &'static str {
    for group in groups {
        if index < group.len() {
            return group[index];
        }
        index -= group.len();
    }
    unreachable!("candidate index is within the combined pool")
}

/// Maps a normalized `0..=1` draw onto `0..len`; `1.0` and larger select the
/// final entry, and negative or NaN draws select the first.
fn pick_index(len: usize, roll: f64) -> usize {
    ((roll * len as f64).floor() as usize).min(len - 1)
}

/// Reports a reached milestone once per bit:
/// [`MILESTONE_SEVEN_DAYS`] for seven accompanied days and
/// [`MILESTONE_HUNDRED_HOURS`] for one hundred active hours.
///
/// Only fires while statistics are enabled and the corresponding
/// [`Settings::milestones`] bit is still clear. When both are newly reached,
/// the 7-day milestone is reported first; the caller records the returned bit
/// and may call again for the other.
pub(crate) fn milestone(s: &Settings) -> Option<(u8, &'static str)> {
    if !s.stats_enabled {
        return None;
    }
    if (s.milestones & MILESTONE_SEVEN_DAYS) == 0 && s.companion.days() >= 7 {
        return Some((MILESTONE_SEVEN_DAYS, SEVEN_DAYS_LINE));
    }
    if (s.milestones & MILESTONE_HUNDRED_HOURS) == 0 && s.companion.active_hours() >= 100 {
        return Some((MILESTONE_HUNDRED_HOURS, HUNDRED_HOURS_LINE));
    }
    None
}

/// Greeting for the four daily periods: morning 5..11, daytime 11..18,
/// evening 18..23, and late night 23..24 plus 0..5.
pub(crate) fn greeting(hour: u16) -> &'static str {
    match period(hour) {
        Period::Morning => "早上好，今天也一起慢慢来吧。",
        Period::Daytime => "白天好，忙起来也别忘了歇一会儿。",
        Period::Evening => "傍晚好，今天辛苦啦，慢慢收个尾吧。",
        Period::LateNight => "夜深了，还没睡吗？我陪你待一会儿。",
    }
}

/// Reaction to `n` consecutive head pets, getting more flustered as the
/// streak grows.
pub(crate) fn pet_streak(n: u32) -> &'static str {
    match n {
        0 | 1 => "嗯，摸头好舒服。",
        2 => "嘿嘿，再摸一下嘛。",
        3..=5 => "一连摸了这么多下，我都要害羞啦。",
        6..=9 => "再摸下去，我可要赖在你手边不走了。",
        _ => "好啦好啦，头发都要被摸乱啦。",
    }
}

/// Celebratory line when a focus round finishes.
pub(crate) fn focus_done(roll: f64) -> &'static str {
    FOCUS_DONE_LINES[pick_index(FOCUS_DONE_LINES.len(), roll)]
}

/// Gentle line when the battery is running low.
pub(crate) fn low_power(roll: f64) -> &'static str {
    LOW_POWER_LINES[pick_index(LOW_POWER_LINES.len(), roll)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion::{Clock, Interaction, Stats};
    use std::{
        collections::BTreeSet,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::Foundation::SYSTEMTIME;

    const PERIOD_HOURS: [u16; 4] = [5, 12, 19, 2];
    const MOODS: [Mood; 4] = [Mood::Normal, Mood::Happy, Mood::Shy, Mood::Angry];

    fn local(day: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDayOfWeek: 0,
            wDay: day,
            wHour: 12,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        }
    }

    fn recorded_stats(days: u16, active: Duration, clicks: u64, pets: u64) -> Stats {
        assert!(days > 0 || active.is_zero());
        let mut stats = Stats::default();
        let mut clock = Clock::default();
        let mut now = Instant::now();
        for day in 1..=days {
            clock.update(&mut stats, true, now, local(day));
        }
        if !active.is_zero() {
            now += active;
            clock.update(&mut stats, true, now, local(days));
        }
        for _ in 0..clicks {
            stats.record(Interaction::Click, local(1));
        }
        for _ in 0..pets {
            stats.record(Interaction::Pet, local(1));
        }
        stats
    }

    fn enabled_settings(stats: Stats) -> Settings {
        let mut settings = Settings::default();
        settings.stats_enabled = true;
        settings.companion = stats;
        settings
    }

    fn interaction_settings(interactions: u64) -> Settings {
        let clicks = interactions / 2;
        enabled_settings(recorded_stats(
            1,
            Duration::ZERO,
            clicks,
            interactions - clicks,
        ))
    }

    fn candidates(settings: &Settings, hour: u16, mood: Mood) -> Vec<&'static str> {
        let interactions = if settings.stats_enabled {
            settings.companion.interactions()
        } else {
            0
        };
        let mut lines = Vec::new();
        lines.extend_from_slice(period_lines(period(hour)));
        lines.extend_from_slice(mood_lines(mood));
        lines.extend_from_slice(stats_lines(interactions));
        lines
    }

    fn insert_unique(seen: &mut BTreeSet<&'static str>, line: &'static str) {
        assert!(!line.is_empty());
        assert!(seen.insert(line), "duplicate line: {line}");
    }

    #[test]
    fn ambient_avoids_previous_and_covers_every_candidate() {
        let variants = [
            interaction_settings(0),
            interaction_settings(1),
            interaction_settings(30),
            interaction_settings(200),
        ];
        let expected_lengths = [8, 11, 11, 11];
        for (variant, settings) in variants.iter().enumerate() {
            for hour in PERIOD_HOURS {
                for &mood in &MOODS {
                    let lines = candidates(settings, hour, mood);
                    assert_eq!(lines.len(), expected_lengths[variant]);
                    let unique: BTreeSet<_> = lines.iter().copied().collect();
                    assert_eq!(unique.len(), lines.len());
                    for (index, &line) in lines.iter().enumerate() {
                        let roll = (index as f64 + 0.5) / lines.len() as f64;
                        assert_eq!(ambient(settings, hour, mood, roll, None), line);
                        let next = lines[(index + 1) % lines.len()];
                        assert_eq!(ambient(settings, hour, mood, roll, Some(line)), next);
                        assert_ne!(next, line);
                        assert_eq!(
                            ambient(settings, hour, mood, roll, Some("不在这组台词里")),
                            line
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ambient_handles_roll_boundaries_and_wraps_previous() {
        let settings = interaction_settings(0);
        let lines = candidates(&settings, 12, Mood::Normal);
        let first = lines[0];
        let last = *lines.last().unwrap();
        assert_eq!(ambient(&settings, 12, Mood::Normal, 0.0, None), first);
        assert_eq!(ambient(&settings, 12, Mood::Normal, 1.0, None), last);
        assert_eq!(ambient(&settings, 12, Mood::Normal, 1.5, None), last);
        assert_eq!(ambient(&settings, 12, Mood::Normal, -0.5, None), first);
        assert_eq!(ambient(&settings, 12, Mood::Normal, f64::NAN, None), first);
        assert_eq!(ambient(&settings, 12, Mood::Normal, 1.0, Some(last)), first);
    }

    #[test]
    fn ambient_uses_stats_only_when_enabled() {
        let zero = interaction_settings(0);
        let active = interaction_settings(500);
        let mut disabled = active.clone();
        disabled.stats_enabled = false;
        for hour in PERIOD_HOURS {
            for &mood in &MOODS {
                let base = candidates(&zero, hour, mood);
                let enriched = candidates(&active, hour, mood);
                assert_eq!(base.len(), 8);
                assert_eq!(enriched.len(), 11);
                assert_ne!(base, enriched);
                for roll in [0.0, 0.2, 0.5, 0.73, 1.0] {
                    assert_eq!(
                        ambient(&disabled, hour, mood, roll, None),
                        ambient(&zero, hour, mood, roll, None)
                    );
                }
                assert_eq!(
                    ambient(&active, hour, mood, 1.0, None),
                    *enriched.last().unwrap()
                );
                assert_ne!(
                    ambient(&active, hour, mood, 1.0, None),
                    ambient(&zero, hour, mood, 1.0, None)
                );
            }
        }
    }

    #[test]
    fn stats_line_tiers_change_at_interaction_boundaries() {
        assert!(stats_lines(0).is_empty());
        assert_eq!(stats_lines(1).len(), 3);
        assert_eq!(stats_lines(1), stats_lines(29));
        assert_eq!(stats_lines(30), stats_lines(199));
        assert_ne!(stats_lines(29), stats_lines(30));
        assert_eq!(stats_lines(200), stats_lines(u64::MAX));
        assert_ne!(stats_lines(199), stats_lines(200));

        for (interactions, pool) in [
            (1, stats_lines(1)),
            (29, stats_lines(29)),
            (30, stats_lines(30)),
            (199, stats_lines(199)),
            (200, stats_lines(200)),
        ] {
            let settings = interaction_settings(interactions);
            assert_eq!(settings.companion.interactions(), interactions);
            assert_eq!(
                ambient(&settings, 12, Mood::Normal, 1.0, None),
                *pool.last().unwrap()
            );
        }
    }

    #[test]
    fn period_boundaries_drive_greeting_and_ambient() {
        for hour in 0..=4 {
            assert_eq!(greeting(hour), greeting(0));
        }
        for hour in 5..=10 {
            assert_eq!(greeting(hour), greeting(5));
        }
        for hour in 11..=17 {
            assert_eq!(greeting(hour), greeting(11));
        }
        for hour in 18..=22 {
            assert_eq!(greeting(hour), greeting(18));
        }
        assert_eq!(greeting(23), greeting(0));
        let greetings = [greeting(0), greeting(5), greeting(11), greeting(18)];
        let unique: BTreeSet<_> = greetings.iter().copied().collect();
        assert_eq!(unique.len(), 4);

        let settings = interaction_settings(0);
        let first = |hour: u16| ambient(&settings, hour, Mood::Normal, 0.0, None);
        assert_eq!(first(0), first(4));
        assert_eq!(first(23), first(0));
        assert_ne!(first(4), first(5));
        assert_eq!(first(5), first(10));
        assert_ne!(first(10), first(11));
        assert_eq!(first(11), first(17));
        assert_ne!(first(17), first(18));
        assert_eq!(first(18), first(22));
        assert_ne!(first(22), first(23));
    }

    #[test]
    fn milestone_requires_enabled_stats() {
        let mut settings =
            enabled_settings(recorded_stats(7, Duration::from_secs(100 * 3600), 0, 0));
        settings.milestones = 0;
        assert_eq!(
            milestone(&settings),
            Some((MILESTONE_SEVEN_DAYS, SEVEN_DAYS_LINE))
        );
        settings.stats_enabled = false;
        assert_eq!(milestone(&settings), None);
        assert_eq!(milestone(&Settings::default()), None);
    }

    #[test]
    fn milestone_waits_for_full_seven_days() {
        let six = recorded_stats(6, Duration::ZERO, 0, 0);
        assert_eq!(six.days(), 6);
        let mut settings = enabled_settings(six);
        assert_eq!(milestone(&settings), None);
        settings.companion = recorded_stats(7, Duration::ZERO, 0, 0);
        assert_eq!(settings.companion.days(), 7);
        assert_eq!(
            milestone(&settings),
            Some((MILESTONE_SEVEN_DAYS, SEVEN_DAYS_LINE))
        );
    }

    #[test]
    fn milestone_waits_for_full_hundred_hours() {
        let almost = recorded_stats(2, Duration::from_secs(99 * 3600 + 59 * 60 + 59), 0, 0);
        assert_eq!(almost.days(), 2);
        assert_eq!(almost.active_hours(), 99);
        let mut settings = enabled_settings(almost);
        assert_eq!(milestone(&settings), None);
        settings.companion = recorded_stats(2, Duration::from_secs(100 * 3600), 0, 0);
        assert_eq!(settings.companion.active_hours(), 100);
        assert_eq!(
            milestone(&settings),
            Some((MILESTONE_HUNDRED_HOURS, HUNDRED_HOURS_LINE))
        );
    }

    #[test]
    fn milestone_reports_each_reached_milestone_once() {
        let mut settings =
            enabled_settings(recorded_stats(7, Duration::from_secs(100 * 3600), 0, 0));
        settings.milestones = 0x80;
        let (first, first_line) = milestone(&settings).unwrap();
        assert_eq!(first, MILESTONE_SEVEN_DAYS);
        assert_eq!(first_line, SEVEN_DAYS_LINE);
        settings.milestones |= first;

        let (second, second_line) = milestone(&settings).unwrap();
        assert_eq!(second, MILESTONE_HUNDRED_HOURS);
        assert_eq!(second_line, HUNDRED_HOURS_LINE);
        settings.milestones |= second;

        assert_eq!(milestone(&settings), None);
    }

    #[test]
    fn pet_streak_escalates_with_large_counts() {
        let tiers = [
            pet_streak(0),
            pet_streak(2),
            pet_streak(3),
            pet_streak(6),
            pet_streak(10),
        ];
        assert_eq!(pet_streak(1), tiers[0]);
        assert_eq!(pet_streak(5), tiers[2]);
        assert_eq!(pet_streak(9), tiers[3]);
        assert_eq!(pet_streak(u32::MAX), tiers[4]);
        let unique: BTreeSet<_> = tiers.iter().copied().collect();
        assert_eq!(unique.len(), tiers.len());
    }

    fn assert_roll_pool(lines: &[&'static str], pick: fn(f64) -> &'static str) {
        let unique: BTreeSet<_> = lines.iter().copied().collect();
        assert_eq!(unique.len(), lines.len());
        assert_eq!(pick(0.0), lines[0]);
        assert_eq!(pick(1.0), *lines.last().unwrap());
        assert_eq!(pick(2.0), *lines.last().unwrap());
        assert_eq!(pick(-1.0), lines[0]);
        assert_eq!(pick(f64::NAN), lines[0]);
        for (index, &line) in lines.iter().enumerate() {
            let roll = (index as f64 + 0.5) / lines.len() as f64;
            assert_eq!(pick(roll), line);
        }
    }

    #[test]
    fn focus_done_and_low_power_follow_roll_boundaries() {
        assert_roll_pool(&FOCUS_DONE_LINES, focus_done);
        assert_roll_pool(&LOW_POWER_LINES, low_power);
    }

    #[test]
    fn generated_lines_are_nonempty_and_distinct() {
        let mut seen = BTreeSet::new();
        let pools: [&'static [&'static str]; 11] = [
            &MORNING_LINES,
            &DAYTIME_LINES,
            &EVENING_LINES,
            &LATE_NIGHT_LINES,
            &NORMAL_LINES,
            &HAPPY_LINES,
            &SHY_LINES,
            &ANGRY_LINES,
            &EARLY_INTERACTION_LINES,
            &FAMILIAR_INTERACTION_LINES,
            &CLOSE_INTERACTION_LINES,
        ];
        for pool in pools {
            for &line in pool {
                insert_unique(&mut seen, line);
            }
        }
        for line in [
            SEVEN_DAYS_LINE,
            HUNDRED_HOURS_LINE,
            greeting(0),
            greeting(5),
            greeting(11),
            greeting(18),
            pet_streak(1),
            pet_streak(2),
            pet_streak(3),
            pet_streak(6),
            pet_streak(10),
        ] {
            insert_unique(&mut seen, line);
        }
        for &line in FOCUS_DONE_LINES.iter().chain(LOW_POWER_LINES.iter()) {
            insert_unique(&mut seen, line);
        }
        assert_eq!(seen.len(), 64);
    }
}
