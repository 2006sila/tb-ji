//! Speech lines: validation of the custom list and choice of what to say.
//!
//! Ports `sanitizeSettings`' handling of `customLines` and
//! `pressSquashLines` (`src/shared/settings.js:269-274`), the `colorOr`
//! strict `#rrggbb` check (`src/shared/settings.js:129`), and the choice
//! between the custom list and the archived built-ins (`lines()` and
//! `pressLines()`, `src/renderer/renderer.js:158-164`).
//!
//! The built-in idle lines are `DEFAULT_LINES`
//! (`src/shared/settings.js:1-8`) and the renderer's `builtInLines`
//! (`src/renderer/renderer.js:18-25`); the click lines are the renderer's
//! `builtInPressLines` (`src/renderer/renderer.js:156`). Both are kept
//! verbatim so a settings file with no custom lines speaks the same words
//! as the old build.

use std::{borrow::Cow, collections::BTreeMap};

/// Most custom lines kept, from `.slice(0, 50)`.
pub(super) const MAX_LINES: usize = 50;

pub(super) fn expand<'a>(line: &'a str, s: &crate::config::Settings) -> Cow<'a, str> {
    if !line.contains("{称呼}") {
        return Cow::Borrowed(line);
    }
    let name = s.nickname.trim();
    let replacement = if s.nickname_enabled && !name.is_empty() {
        name
    } else {
        "你"
    };
    Cow::Owned(line.replace("{称呼}", replacement))
}

#[test]
fn nickname_expansion_is_optional_and_non_recursive() {
    let mut s = crate::config::Settings::default();
    let template = "{称呼}，谢谢{称呼}！";
    assert_eq!(expand(template, &s), "你，谢谢你！");
    s.nickname = "小夏".into();
    assert_eq!(expand(template, &s), "你，谢谢你！");
    s.nickname_enabled = true;
    assert_eq!(expand(template, &s), "小夏，谢谢小夏！");
    s.nickname.clear();
    assert_eq!(expand(template, &s), "你，谢谢你！");
    assert_eq!(expand("{别名}", &s), "{别名}");
}

/// `DEFAULT_LINES`: what the pet says on its own when the user added none.
const BUILT_IN_LINES: [&str; 6] = [
    "摸摸头可以，但不要把我拖丢哦。",
    "今天也要把待办清掉一点点。",
    "盯屏幕太久了，记得活动一下。",
    "文件交给我前，要先确认哦。",
    "追鼠标模式开启后，我会努力跟上。",
    "我在这里陪你写代码。",
];

/// `builtInPressLines`: the reaction when the character is pressed.
const BUILT_IN_PRESS_LINES: [&str; 3] = ["呀？", "摸到了。", "嘿嘿。"];

/// Dream lines: what the pet says while asleep. They are their own built-in
/// group so neither the custom lines nor the press reactions leak into sleep.
const BUILT_IN_DREAM_LINES: [&str; 8] = [
    "呼……梦见代码一次跑通了。",
    "唔……再睡五分钟。",
    "梦里有好多小鱼干。",
    "别关灯，我还在追蝴蝶。",
    "嘿嘿……这个 bug 我抓到啦。",
    "安静一点，月亮在充电。",
    "我把星星排成了待办清单。",
    "呼噜……别叫我，梦里在放假。",
];

/// A gentle line for the first idle moment after a long quiet spell.
const AWAY_LINE: &str = "好久没聊啦，我一直在这儿陪你。";

/// Morning (5..11) companionship lines.
const BUILT_IN_MORNING_LINES: [&str; 2] = ["早上好，今天也慢慢来。", "早安，先伸个懒腰吧。"];

/// Evening (18..23) companionship lines.
const BUILT_IN_EVENING_LINES: [&str; 2] = ["晚上好，忙完就歇一会儿吧。", "晚风起来了，别太累哦。"];

/// Late night (23..24 and 0..5) companionship lines.
const BUILT_IN_LATE_NIGHT_LINES: [&str; 2] = ["夜深了，我陪你安静待会儿。", "还没睡吗？我在呢。"];

/// Parses the legacy strict `#rrggbb` colour into `0xRRGGBB`.
///
/// Mirrors `colorOr`'s `/^#[0-9a-f]{6}$/i` test exactly: seven bytes, a
/// leading `#`, six ASCII hex digits in either case. Anything else is
/// rejected rather than repaired.
pub(super) fn rgb(value: &str) -> Option<u32> {
    let bytes = value.as_bytes();
    if bytes.len() != 7
        || bytes[0] != b'#'
        || !bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    u32::from_str_radix(&value[1..], 16).ok()
}

/// Trims every entry in place, drops the ones left empty, and keeps the
/// first [`MAX_LINES`].
///
/// Matches `.map(line => String(line).trim()).filter(Boolean).slice(0, 50)`
/// in `sanitizeSettings`. Trim and drain edit the strings in place, so a
/// list that is already clean costs no allocation.
pub(super) fn clean(lines: &mut Vec<String>) {
    for line in lines.iter_mut() {
        line.truncate(line.trim_end().len());
        let leading = line.len() - line.trim_start().len();
        line.drain(..leading);
    }
    lines.retain(|line| !line.is_empty());
    lines.truncate(MAX_LINES);
}

/// Counts what [`clean`] keeps from the editor text: non-empty trimmed
/// lines, capped at [`MAX_LINES`]. Returns `(kept, dropped)` so the panel
/// can warn before the cap silently discards part of an edit.
///
/// `str::lines` already ignores the `\r` of CRLF, so Windows line endings
/// and lone `\n` count the same.
pub(super) fn limits(text: &str) -> (usize, usize) {
    let total = text.lines().filter(|line| !line.trim().is_empty()).count();
    (total.min(MAX_LINES), total.saturating_sub(MAX_LINES))
}

pub(super) fn choices(lines: &[String], click: bool) -> impl Iterator<Item = &str> {
    let defaults: &[&str] = if !lines.is_empty() {
        &[]
    } else if click {
        &BUILT_IN_PRESS_LINES
    } else {
        &BUILT_IN_LINES
    };
    lines
        .iter()
        .map(String::as_str)
        .chain(defaults.iter().copied())
}

/// Keep bindings for temporarily removed text only while the editor is open.
/// Autosaves and backups must contain only the current lines.
pub(super) fn reconcile_bindings(
    lines: &[String],
    click: bool,
    active: &mut BTreeMap<String, String>,
    paused: &mut BTreeMap<String, String>,
) {
    let present = |key: &str| choices(lines, click).any(|line| line == key);
    paused.extend(active.extract_if(.., |key, _| !present(key)));
    active.extend(paused.extract_if(.., |key, _| present(key)));
}

/// Picks the line to speak: an owned copy from `lines` when the user has
/// custom lines, otherwise a borrowed archived built-in.
///
/// `click` selects the press reaction list instead of the idle list, and
/// `sample` is a normalised draw in `0..=1` bucketed like the renderer's
/// `Math.floor(Math.random() * choices.length)`; `1.0` therefore selects
/// the final entry. `lines` is expected to be already [`clean`]ed.
pub(super) fn choose(lines: &[String], click: bool, sample: f64) -> Cow<'static, str> {
    if !lines.is_empty() {
        return Cow::Owned(lines[pick_index(lines.len(), sample)].clone());
    }
    if click {
        Cow::Borrowed(BUILT_IN_PRESS_LINES[pick_index(BUILT_IN_PRESS_LINES.len(), sample)])
    } else {
        Cow::Borrowed(BUILT_IN_LINES[pick_index(BUILT_IN_LINES.len(), sample)])
    }
}

/// While a click bubble is still visible, skip every copy of its text.
pub(super) fn click_reply(
    lines: &[String],
    previous: Option<&str>,
    sample: f64,
) -> Cow<'static, str> {
    avoiding(lines, true, previous, sample)
}

pub(super) fn avoiding(
    lines: &[String],
    click: bool,
    previous: Option<&str>,
    sample: f64,
) -> Cow<'static, str> {
    if let Some(previous) = previous {
        let alternatives = || {
            choices(lines, click)
                .enumerate()
                .filter(|(_, text)| *text != previous)
        };
        let count = alternatives().count();
        if count != 0 {
            let (index, _) = alternatives().nth(pick_index(count, sample)).unwrap();
            return if !lines.is_empty() {
                Cow::Owned(lines[index].clone())
            } else if click {
                Cow::Borrowed(BUILT_IN_PRESS_LINES[index])
            } else {
                Cow::Borrowed(BUILT_IN_LINES[index])
            };
        }
    }
    choose(lines, click, sample)
}

/// Picks a time-of-day companionship line for the default idle pool.
///
/// `away` (30 minutes since the last interaction and no reply yet) takes
/// priority and always yields the same gentle line, whatever the hour or
/// `roll`. Otherwise only the first third of `roll` may trigger a line,
/// split evenly between the two entries of the matching period: morning is
/// `5..11`, evening `18..23`, late night `23..24` and `0..5`. Daytime and
/// the remaining draws return `None`, leaving the original idle pool in use.
pub(super) fn contextual(hour: u16, away: bool, roll: f64) -> Option<&'static str> {
    if away {
        return Some(AWAY_LINE);
    }
    if !(0.0..1.0 / 3.0).contains(&roll) {
        return None;
    }
    let lines = match hour {
        5..=10 => &BUILT_IN_MORNING_LINES,
        18..=22 => &BUILT_IN_EVENING_LINES,
        23 | 0..=4 => &BUILT_IN_LATE_NIGHT_LINES,
        _ => return None,
    };
    Some(lines[usize::from(roll >= 1.0 / 6.0)])
}

/// Picks a built-in dream line; `sample` follows the same `0..=1` draw as
/// [`choose`] and always returns a borrowed line.
pub(super) fn dream(sample: f64) -> Cow<'static, str> {
    Cow::Borrowed(BUILT_IN_DREAM_LINES[pick_index(BUILT_IN_DREAM_LINES.len(), sample)])
}

/// Maps a `0..=1` draw onto `0..len`, with `1.0` clamped to the last entry.
fn pick_index(len: usize, sample: f64) -> usize {
    ((sample * len as f64).floor() as usize).min(len - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_clicks_avoid_duplicate_text_but_keep_single_line_bindings() {
        let lines = ["你好".to_owned(), "你好".to_owned(), "再见".to_owned()];
        assert_eq!(click_reply(&lines, Some("你好"), 0.), "再见");
        assert_eq!(click_reply(&lines[..2], Some("你好"), 1.), "你好");
        assert_ne!(click_reply(&[], Some("呀？"), 0.), "呀？");
    }

    #[test]
    fn undo_restores_a_binding_but_explicit_unbinding_sticks() {
        let mut active = BTreeMap::from([("你好".into(), "wave".into())]);
        let mut paused = BTreeMap::new();
        reconcile_bindings(&lines(&["你好！"]), false, &mut active, &mut paused);
        assert!(active.is_empty());
        reconcile_bindings(
            &lines(&["新句", "你好", "你好"]),
            false,
            &mut active,
            &mut paused,
        );
        assert_eq!(active["你好"], "wave");
        active.remove("你好");
        reconcile_bindings(&[], false, &mut active, &mut paused);
        reconcile_bindings(&lines(&["你好"]), false, &mut active, &mut paused);
        assert!(active.is_empty());
    }

    #[test]
    fn clearing_custom_lines_restores_builtin_click_bindings() {
        let line = BUILT_IN_PRESS_LINES[0];
        let mut active = BTreeMap::from([(line.to_string(), "wave".into())]);
        let mut paused = BTreeMap::new();
        reconcile_bindings(&lines(&["自定义"]), true, &mut active, &mut paused);
        assert!(active.is_empty());
        reconcile_bindings(&[], true, &mut active, &mut paused);
        assert_eq!(active[line], "wave");
    }

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn colour_accepts_exactly_six_hex_digits() {
        assert_eq!(rgb("#2c1f3b"), Some(0x2c_1f3b));
        assert_eq!(rgb("#FFFFFF"), Some(0xff_ffff));
        assert_eq!(rgb("#000000"), Some(0));
        assert_eq!(rgb("#abcdef"), Some(0xab_cdef));
        for bad in [
            "", "#", "#fff", "#12345", "#1234567", "2c1f3b", "#2c1f3g", "# 2c1f3", "#2c1f3 ",
            "#+12345", "##2c1f3",
        ] {
            assert_eq!(rgb(bad), None, "{bad:?} should be rejected");
        }
    }

    #[test]
    fn clean_trims_and_drops_blanks_in_place() {
        let mut list = lines(&["  摸摸头  ", "", "\t \u{3000}", "第二行", "  "]);
        clean(&mut list);
        assert_eq!(list, lines(&["摸摸头", "第二行"]));
    }

    #[test]
    fn clean_keeps_the_first_fifty_survivors() {
        let mut list = vec![String::new(), "   ".to_owned()];
        list.extend((0..60).map(|index| format!("  line {index}  ")));
        clean(&mut list);
        assert_eq!(list.len(), 50);
        assert_eq!(list.first().map(String::as_str), Some("line 0"));
        assert_eq!(list.last().map(String::as_str), Some("line 49"));
    }

    #[test]
    fn limits_match_clean_for_blank_lines_and_crlf() {
        for (text, kept, dropped) in [
            ("", 0, 0),
            ("\r\n\r\n  \r\n\t\n\u{3000}\r\n", 0, 0),
            ("a\r\n\r\n  b  \n\t\nc", 3, 0),
            (" a \r\n b\r\n\r\nc\n", 3, 0),
        ] {
            assert_eq!(limits(text), (kept, dropped), "{text:?}");
        }
        let fifty = (0..50).map(|index| index.to_string()).collect::<Vec<_>>();
        let exact = fifty.join("\r\n");
        assert_eq!(limits(&exact), (50, 0));
        let over = format!("{exact}\r\n\r\n  \r\n50\n51");
        assert_eq!(limits(&over), (50, 2));
        let mut list = over.lines().map(str::to_owned).collect();
        clean(&mut list);
        assert_eq!(list.len(), limits(&over).0);
        assert_eq!(list.last().map(String::as_str), Some("49"));
    }

    #[test]
    fn empty_list_falls_back_to_the_idle_built_ins() {
        assert_eq!(choose(&[], false, 0.0).as_ref(), BUILT_IN_LINES[0]);
        assert_eq!(choose(&[], false, 0.5).as_ref(), BUILT_IN_LINES[3]);
        assert_eq!(
            choose(&[], false, 1.0).as_ref(),
            BUILT_IN_LINES[BUILT_IN_LINES.len() - 1]
        );
        assert!(matches!(choose(&[], false, 0.0), Cow::Borrowed(_)));
    }

    #[test]
    fn click_switches_to_the_press_built_ins() {
        assert_eq!(choose(&[], true, 0.0).as_ref(), "呀？");
        assert_eq!(choose(&[], true, 0.5).as_ref(), "摸到了。");
        assert_eq!(
            choose(&[], true, 1.0).as_ref(),
            BUILT_IN_PRESS_LINES[BUILT_IN_PRESS_LINES.len() - 1]
        );
        assert!(matches!(choose(&[], true, 0.0), Cow::Borrowed(_)));
    }

    #[test]
    fn custom_lines_win_over_both_built_in_groups() {
        let custom = lines(&["自定义", "再来一句"]);
        for click in [false, true] {
            assert_eq!(choose(&custom, click, 0.0).as_ref(), "自定义");
            assert_eq!(choose(&custom, click, 1.0).as_ref(), "再来一句");
            assert!(matches!(choose(&custom, click, 0.0), Cow::Owned(_)));
        }
    }

    #[test]
    fn unicode_lines_survive_clean_and_selection() {
        let mut list = lines(&["  こんにちは、世界！  ", "🐾 𠮷 𐐷", " e\u{301} "]);
        clean(&mut list);
        assert_eq!(list, lines(&["こんにちは、世界！", "🐾 𠮷 𐐷", "e\u{301}"]));
        assert_eq!(choose(&list, false, 0.0).as_ref(), "こんにちは、世界！");
        assert_eq!(choose(&list, false, 1.0).as_ref(), "e\u{301}");
    }

    #[test]
    fn dream_lines_are_independent_built_ins() {
        assert_eq!(dream(0.0).as_ref(), BUILT_IN_DREAM_LINES[0]);
        assert_eq!(
            dream(1.0).as_ref(),
            BUILT_IN_DREAM_LINES[BUILT_IN_DREAM_LINES.len() - 1]
        );
        assert!(matches!(dream(1.0), Cow::Borrowed(_)));
        for line in BUILT_IN_DREAM_LINES {
            assert!(!line.is_empty());
            assert!(!BUILT_IN_LINES.contains(&line), "{line:?}");
            assert!(!BUILT_IN_PRESS_LINES.contains(&line), "{line:?}");
        }
    }

    #[test]
    fn away_line_takes_priority_over_hour_and_roll() {
        for hour in [0, 4, 5, 10, 11, 17, 18, 22, 23, 24] {
            for roll in [0.0, 0.1, 1.0 / 6.0, 0.32, 1.0 / 3.0, 0.5, 1.0] {
                assert_eq!(contextual(hour, true, roll), Some(AWAY_LINE));
            }
        }
    }

    #[test]
    fn each_period_offers_two_lines_in_the_first_third_of_roll() {
        let just_below_sixth = f64::from_bits((1.0 / 6.0f64).to_bits() - 1);
        let just_below_third = f64::from_bits((1.0 / 3.0f64).to_bits() - 1);
        let periods: [(&[u16], [&str; 2]); 3] = [
            (&[5, 7, 10], BUILT_IN_MORNING_LINES),
            (&[18, 20, 22], BUILT_IN_EVENING_LINES),
            (&[23, 0, 4], BUILT_IN_LATE_NIGHT_LINES),
        ];
        for (hours, lines) in periods {
            for &hour in hours {
                for roll in [0.0, 0.1, just_below_sixth] {
                    assert_eq!(
                        contextual(hour, false, roll),
                        Some(lines[0]),
                        "{hour}: {roll}"
                    );
                }
                for roll in [1.0 / 6.0, 0.25, just_below_third] {
                    assert_eq!(
                        contextual(hour, false, roll),
                        Some(lines[1]),
                        "{hour}: {roll}"
                    );
                }
            }
        }
    }

    #[test]
    fn period_boundaries_and_remaining_roll_fall_back_to_none() {
        let just_below_third = f64::from_bits((1.0 / 3.0f64).to_bits() - 1);
        let periods: [(u16, Option<[&str; 2]>); 11] = [
            (0, Some(BUILT_IN_LATE_NIGHT_LINES)),
            (4, Some(BUILT_IN_LATE_NIGHT_LINES)),
            (5, Some(BUILT_IN_MORNING_LINES)),
            (10, Some(BUILT_IN_MORNING_LINES)),
            (11, None),
            (17, None),
            (18, Some(BUILT_IN_EVENING_LINES)),
            (22, Some(BUILT_IN_EVENING_LINES)),
            (23, Some(BUILT_IN_LATE_NIGHT_LINES)),
            (24, None),
            (u16::MAX, None),
        ];
        for (hour, expected) in periods {
            assert_eq!(
                contextual(hour, false, 0.0),
                expected.map(|lines| lines[0]),
                "{hour}"
            );
            assert_eq!(
                contextual(hour, false, 0.3),
                expected.map(|lines| lines[1]),
                "{hour}"
            );
            assert_eq!(
                contextual(hour, false, just_below_third),
                expected.map(|lines| lines[1]),
                "{hour}"
            );
            assert_eq!(contextual(hour, false, 1.0 / 3.0), None, "{hour}");
            assert_eq!(contextual(hour, false, 0.5), None, "{hour}");
            assert_eq!(contextual(hour, false, 1.0), None, "{hour}");
        }
    }

    #[test]
    fn sample_one_always_selects_the_last_entry() {
        let list = lines(&["a", "b", "c", "d"]);
        assert_eq!(choose(&list, false, 1.0).as_ref(), "d");
        assert_eq!(pick_index(list.len(), 1.0), list.len() - 1);
        assert_eq!(
            pick_index(BUILT_IN_LINES.len(), 1.0),
            BUILT_IN_LINES.len() - 1
        );
        assert_eq!(
            pick_index(BUILT_IN_PRESS_LINES.len(), 1.0),
            BUILT_IN_PRESS_LINES.len() - 1
        );
    }
}
