//! Calendar greetings: birthdays, first-met anniversaries, and festivals.
//!
//! The caller owns the master random-line switch and the delivery channel.
//! This module only picks at most one line for today's local date and refuses
//! to pick again once `greeted_day` has been stamped with today's `YYYYMMDD`
//! key.

use windows_sys::Win32::Foundation::SYSTEMTIME;

use crate::config::Settings;

const BIRTHDAY_LINE: &str = "生日快乐！今天要开开心心的。";
const ANNIVERSARY_LINE: &str = "相识周年快乐，谢谢你一直陪着我。";

/// Empty means "not set"; otherwise strictly `MM-DD`. `02-29` is accepted
/// regardless of year so leap-day birthdays can be stored and only fire in
/// leap years.
pub(crate) fn valid_birthday(s: &str) -> bool {
    s.is_empty() || parse_month_day(s).is_some()
}

/// One greeting for today's local date, in priority order: birthday,
/// first-met anniversary, then festivals (fixed Gregorian dates first, then
/// [`crate::lunar::festival`]). Each group is gated by its own switch.
/// Returns `None` when today was already greeted or nothing applies.
pub(crate) fn greeting(s: &Settings, local: SYSTEMTIME) -> Option<&'static str> {
    let year = u32::from(local.wYear);
    let month = u32::from(local.wMonth);
    let day = u32::from(local.wDay);
    if !valid_date(year, month, day) {
        return None;
    }
    let today = date_key(year, month, day);
    if s.greeted_day == today {
        return None;
    }

    if s.birthday_enabled {
        if let Some((birth_month, birth_day)) = parse_month_day(&s.birthday) {
            if birth_month == month && birth_day == day {
                return Some(BIRTHDAY_LINE);
            }
        }
    }
    if s.anniversary_enabled && is_anniversary(s.first_met, year, month, day) {
        return Some(ANNIVERSARY_LINE);
    }
    if s.holiday_greetings {
        return gregorian_festival(month, day).or_else(|| lunar_festival(today));
    }
    None
}

/// An anniversary is the same month and day in a later year. The first-met
/// day itself is not an anniversary, and a leap-day first meet only matches
/// an actual leap-day date.
fn is_anniversary(first_met: u32, year: u32, month: u32, day: u32) -> bool {
    let met_year = first_met / 10_000;
    let met_month = first_met / 100 % 100;
    let met_day = first_met % 100;
    valid_date(met_year, met_month, met_day)
        && year > met_year
        && month == met_month
        && day == met_day
}

fn gregorian_festival(month: u32, day: u32) -> Option<&'static str> {
    Some(match (month, day) {
        (1, 1) => "元旦快乐，新的一年也要一起加油！",
        (2, 14) => "情人节快乐，今天也要甜甜的！",
        (5, 1) => "劳动节快乐，今天好好歇一歇吧！",
        (6, 1) => "儿童节快乐，永远保持一颗童心！",
        (10, 1) => "国庆快乐，愿你有个轻松的假期！",
        (10, 31) => "万圣节快乐，不给糖就捣蛋！",
        (12, 25) => "圣诞快乐，愿今天充满小惊喜！",
        _ => return None,
    })
}

fn lunar_festival(day_key: u32) -> Option<&'static str> {
    Some(match crate::lunar::festival(day_key)? {
        "春节" => "新春快乐，愿你万事顺意！",
        "元宵节" => "元宵节快乐，记得吃碗汤圆呀！",
        "端午节" => "端午安康，记得吃粽子呀！",
        "七夕" => "七夕快乐，愿我们岁岁常相见！",
        "中秋节" => "中秋快乐，记得吃月饼呀！",
        _ => return None,
    })
}

fn parse_month_day(text: &str) -> Option<(u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b'-' {
        return None;
    }
    let month = two_digits(bytes[0], bytes[1])?;
    let day = two_digits(bytes[3], bytes[4])?;
    let max = days_in_month(month, true);
    (day >= 1 && day <= max).then_some((month, day))
}

fn two_digits(tens: u8, ones: u8) -> Option<u32> {
    if tens.is_ascii_digit() && ones.is_ascii_digit() {
        Some(u32::from(tens - b'0') * 10 + u32::from(ones - b'0'))
    } else {
        None
    }
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    year > 0 && day >= 1 && day <= days_in_month(month, leap_year(year))
}

fn days_in_month(month: u32, leap: bool) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    }
}

fn leap_year(year: u32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn date_key(year: u32, month: u32, day: u32) -> u32 {
    year * 10_000 + month * 100 + day
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIRTHDAY: &str = "生日快乐！今天要开开心心的。";
    const ANNIVERSARY: &str = "相识周年快乐，谢谢你一直陪着我。";
    const NEW_YEAR: &str = "元旦快乐，新的一年也要一起加油！";
    const SPRING_FESTIVAL: &str = "新春快乐，愿你万事顺意！";
    const LANTERN: &str = "元宵节快乐，记得吃碗汤圆呀！";
    const DRAGON_BOAT: &str = "端午安康，记得吃粽子呀！";
    const DOUBLE_SEVENTH: &str = "七夕快乐，愿我们岁岁常相见！";
    const MID_AUTUMN: &str = "中秋快乐，记得吃月饼呀！";

    fn local(year: u16, month: u16, day: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDayOfWeek: 0,
            wDay: day,
            wHour: 12,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        }
    }

    fn all_enabled() -> Settings {
        Settings {
            birthday_enabled: true,
            anniversary_enabled: true,
            holiday_greetings: true,
            ..Settings::default()
        }
    }

    #[test]
    fn valid_birthday_allows_empty_and_strict_dates() {
        for ok in [
            "", "01-01", "01-31", "02-29", "03-31", "04-30", "05-31", "06-30", "07-31", "08-31",
            "09-30", "10-31", "11-30", "12-31",
        ] {
            assert!(valid_birthday(ok), "{ok:?} should be valid");
        }
        for bad in [
            " ", "\t", "2-29", "02-9", "02/29", "0229", " 02-29", "02-29 ", "02-29\n", "00-01",
            "01-00", "01-32", "02-30", "02-31", "03-32", "04-31", "06-31", "09-31", "11-31",
            "13-01", "20-20", "ab-cd", "02-2a", "0２-29", "02-29-",
        ] {
            assert!(!valid_birthday(bad), "{bad:?} should be invalid");
        }
    }

    #[test]
    fn default_switches_are_off() {
        let mut s = Settings::default();
        s.birthday = "02-10".into();
        s.first_met = 20230210;
        assert!(!s.birthday_enabled);
        assert!(!s.anniversary_enabled);
        assert!(!s.holiday_greetings);
        // Birthday, anniversary, and Spring Festival all land on this date.
        assert_eq!(greeting(&s, local(2024, 2, 10)), None);
        assert_eq!(greeting(&s, local(2026, 1, 1)), None);
    }

    #[test]
    fn each_switch_enables_only_its_own_occasion() {
        let mut birthday_only = Settings::default();
        birthday_only.birthday_enabled = true;
        birthday_only.birthday = "03-15".into();
        assert_eq!(greeting(&birthday_only, local(2026, 3, 15)), Some(BIRTHDAY));
        assert_eq!(greeting(&birthday_only, local(2026, 3, 16)), None);
        assert_eq!(greeting(&birthday_only, local(2026, 1, 1)), None);

        let mut anniversary_only = Settings::default();
        anniversary_only.anniversary_enabled = true;
        anniversary_only.first_met = 20250315;
        assert_eq!(
            greeting(&anniversary_only, local(2026, 3, 15)),
            Some(ANNIVERSARY)
        );
        assert_eq!(greeting(&anniversary_only, local(2026, 3, 16)), None);
        assert_eq!(greeting(&anniversary_only, local(2026, 1, 1)), None);

        let mut holiday_only = Settings::default();
        holiday_only.holiday_greetings = true;
        assert_eq!(greeting(&holiday_only, local(2026, 1, 1)), Some(NEW_YEAR));
        assert_eq!(
            greeting(&holiday_only, local(2024, 2, 10)),
            Some(SPRING_FESTIVAL)
        );
        assert_eq!(greeting(&holiday_only, local(2026, 3, 15)), None);
    }

    #[test]
    fn disabled_occasions_fall_through_to_lower_priorities() {
        let day = local(2026, 2, 17); // Spring Festival
        let mut s = all_enabled();
        s.birthday = "02-17".into();
        s.first_met = 20250217;

        assert_eq!(greeting(&s, day), Some(BIRTHDAY));

        s.birthday_enabled = false;
        assert_eq!(greeting(&s, day), Some(ANNIVERSARY));

        s.anniversary_enabled = false;
        assert_eq!(greeting(&s, day), Some(SPRING_FESTIVAL));

        s.holiday_greetings = false;
        assert_eq!(greeting(&s, day), None);

        s.holiday_greetings = true;
        s.birthday_enabled = true;
        assert_eq!(greeting(&s, day), Some(BIRTHDAY));

        s.birthday_enabled = false;
        s.anniversary_enabled = true;
        assert_eq!(greeting(&s, day), Some(ANNIVERSARY));
    }

    #[test]
    fn leap_day_birthday_fires_only_on_real_leap_days() {
        let mut s = all_enabled();
        s.birthday = "02-29".into();
        for year in [2000, 2024, 2028] {
            assert_eq!(greeting(&s, local(year, 2, 29)), Some(BIRTHDAY));
        }
        for (year, month, day) in [
            (2025, 2, 28),
            (2026, 2, 28),
            (2100, 2, 28),
            (2025, 3, 1),
            (2100, 2, 29),
            (2025, 2, 29),
        ] {
            assert_eq!(
                greeting(&s, local(year, month, day)),
                None,
                "{year}-{month:02}-{day:02}"
            );
        }
    }

    #[test]
    fn invalid_or_empty_stored_birthday_is_not_greeted() {
        let mut s = all_enabled();
        for value in ["", " ", "2-29", "02-30", " 02-29", "02-29 ", "13-01"] {
            s.birthday = value.into();
            assert_eq!(greeting(&s, local(2024, 2, 29)), None, "{value:?}");
        }
        s.birthday = "12-31".into();
        assert_eq!(greeting(&s, local(2026, 12, 31)), Some(BIRTHDAY));
        assert_eq!(greeting(&s, local(2026, 12, 30)), None);
    }

    #[test]
    fn gregorian_holidays_greet_with_festival_lines() {
        let s = all_enabled();
        let cases = [
            (1, 1, "元旦快乐，新的一年也要一起加油！"),
            (2, 14, "情人节快乐，今天也要甜甜的！"),
            (5, 1, "劳动节快乐，今天好好歇一歇吧！"),
            (6, 1, "儿童节快乐，永远保持一颗童心！"),
            (10, 1, "国庆快乐，愿你有个轻松的假期！"),
            (10, 31, "万圣节快乐，不给糖就捣蛋！"),
            (12, 25, "圣诞快乐，愿今天充满小惊喜！"),
        ];
        for (month, day, line) in cases {
            assert_eq!(
                greeting(&s, local(2026, month, day)),
                Some(line),
                "{month}-{day}"
            );
        }
        for (month, day) in [
            (1, 2),
            (2, 13),
            (4, 30),
            (5, 2),
            (6, 2),
            (9, 30),
            (10, 30),
            (11, 1),
            (12, 24),
            (12, 26),
        ] {
            assert_eq!(greeting(&s, local(2026, month, day)), None, "{month}-{day}");
        }
    }

    #[test]
    fn lunar_holidays_map_each_festival_across_years() {
        let s = all_enabled();
        let cases = [
            (2024, 2, 10, SPRING_FESTIVAL),
            (2025, 1, 29, SPRING_FESTIVAL),
            (2026, 2, 17, SPRING_FESTIVAL),
            (2024, 2, 24, LANTERN),
            (2025, 2, 12, LANTERN),
            (2026, 3, 3, LANTERN),
            (2024, 6, 10, DRAGON_BOAT),
            (2025, 5, 31, DRAGON_BOAT),
            (2026, 6, 19, DRAGON_BOAT),
            (2024, 8, 10, DOUBLE_SEVENTH),
            (2025, 8, 29, DOUBLE_SEVENTH),
            (2026, 8, 19, DOUBLE_SEVENTH),
            (2024, 9, 17, MID_AUTUMN),
            (2025, 10, 6, MID_AUTUMN),
            (2026, 9, 25, MID_AUTUMN),
        ];
        for (year, month, day, line) in cases {
            assert_eq!(
                greeting(&s, local(year, month, day)),
                Some(line),
                "{year}-{month:02}-{day:02}"
            );
        }
    }

    #[test]
    fn lunar_holidays_do_not_leak_to_neighboring_days() {
        let s = all_enabled();
        for (year, month, day) in [
            (2024, 2, 9),
            (2024, 2, 11),
            (2024, 2, 23),
            (2024, 2, 25),
            (2024, 6, 9),
            (2024, 6, 11),
            (2024, 8, 9),
            (2024, 8, 11),
            (2024, 9, 16),
            (2024, 9, 18),
            (2025, 1, 28),
            (2025, 1, 30),
            (2025, 2, 11),
            (2025, 2, 13),
            (2025, 10, 5),
            (2025, 10, 7),
            (2026, 2, 16),
            (2026, 2, 18),
            (2026, 3, 2),
            (2026, 3, 4),
            (2026, 6, 18),
            (2026, 6, 20),
            (2026, 8, 18),
            (2026, 8, 20),
            (2026, 9, 24),
            (2026, 9, 26),
        ] {
            assert_eq!(
                greeting(&s, local(year, month, day)),
                None,
                "{year}-{month:02}-{day:02}"
            );
        }
    }

    #[test]
    fn lunar_leap_month_same_day_number_is_not_a_festival() {
        let s = all_enabled();
        // 2009 had a leap fifth month: 五月初五 is 端午, 闰五月初五 is not.
        assert_eq!(greeting(&s, local(2009, 5, 28)), Some(DRAGON_BOAT));
        assert_eq!(greeting(&s, local(2009, 6, 27)), None);
    }

    #[test]
    fn overlapping_festivals_produce_one_greeting() {
        let s = all_enabled();
        // 2020-10-01 was both National Day and Mid-Autumn Festival.
        assert_eq!(
            greeting(&s, local(2020, 10, 1)),
            Some("国庆快乐，愿你有个轻松的假期！")
        );
        // 2010-02-14 was both Valentine's Day and Lunar New Year.
        assert_eq!(
            greeting(&s, local(2010, 2, 14)),
            Some("情人节快乐，今天也要甜甜的！")
        );
    }

    #[test]
    fn birthday_then_anniversary_then_festival() {
        let mut s = all_enabled();
        s.birthday = "02-17".into();
        s.first_met = 20250217;
        let day = local(2026, 2, 17); // Spring Festival
        assert_eq!(greeting(&s, day), Some(BIRTHDAY));

        s.birthday = String::new();
        assert_eq!(greeting(&s, day), Some(ANNIVERSARY));

        s.anniversary_enabled = false;
        assert_eq!(greeting(&s, day), Some(SPRING_FESTIVAL));

        // A same-year first meet has not reached its first anniversary yet, so
        // the festival still gets its greeting.
        let mut s = all_enabled();
        s.first_met = 20260217;
        assert_eq!(greeting(&s, local(2026, 2, 17)), Some(SPRING_FESTIVAL));
    }

    #[test]
    fn anniversary_fires_yearly_from_the_next_year() {
        let mut s = all_enabled();
        s.first_met = 20240315;
        let cases = [
            (2024, 3, 15, None),
            (2024, 3, 16, None),
            (2025, 3, 14, None),
            (2025, 3, 15, Some(ANNIVERSARY)),
            (2026, 3, 15, Some(ANNIVERSARY)),
            (2026, 3, 16, None),
            (2027, 3, 1, None),
            (2027, 3, 15, Some(ANNIVERSARY)),
        ];
        for (year, month, day, expected) in cases {
            assert_eq!(
                greeting(&s, local(year, month, day)),
                expected,
                "{year}-{month:02}-{day:02}"
            );
        }
    }

    #[test]
    fn anniversary_ignores_unset_invalid_and_future_dates() {
        let mut s = all_enabled();
        for value in [0, 20241301, 20250229, 20240431, 20240100] {
            s.first_met = value;
            assert_eq!(greeting(&s, local(2028, 2, 29)), None, "first_met={value}");
            assert_eq!(greeting(&s, local(2028, 4, 30)), None, "first_met={value}");
        }
        s.first_met = 20261231;
        assert_eq!(greeting(&s, local(2025, 12, 31)), None);
        assert_eq!(greeting(&s, local(2026, 12, 31)), None);
        assert_eq!(greeting(&s, local(2027, 12, 31)), Some(ANNIVERSARY));
    }

    #[test]
    fn leap_day_first_meet_waits_for_a_leap_year_anniversary() {
        let mut s = all_enabled();
        s.first_met = 20240229;
        assert_eq!(greeting(&s, local(2024, 2, 29)), None);
        assert_eq!(greeting(&s, local(2025, 2, 28)), None);
        assert_eq!(greeting(&s, local(2026, 2, 28)), None);
        assert_eq!(greeting(&s, local(2028, 2, 29)), Some(ANNIVERSARY));
        assert_eq!(greeting(&s, local(2029, 2, 28)), None);
        assert_eq!(greeting(&s, local(2029, 3, 1)), None);
    }

    #[test]
    fn leap_day_occurrences_pick_one_greeting_by_priority() {
        let mut s = all_enabled();
        s.birthday = "02-29".into();
        s.first_met = 20240229;
        let day = local(2028, 2, 29);
        assert_eq!(greeting(&s, day), Some(BIRTHDAY));
        s.birthday_enabled = false;
        assert_eq!(greeting(&s, day), Some(ANNIVERSARY));
        s.greeted_day = 20280229;
        assert_eq!(greeting(&s, day), None);
    }

    #[test]
    fn greeted_day_blocks_a_second_greeting_on_the_same_date() {
        let mut s = all_enabled();
        s.birthday = "02-17".into();
        let day = local(2026, 2, 17);
        assert_eq!(greeting(&s, day), Some(BIRTHDAY));

        s.greeted_day = 20260217;
        assert_eq!(greeting(&s, day), None);
        // Even a lower-priority occasion is not offered again today.
        s.birthday_enabled = false;
        assert_eq!(greeting(&s, day), None);

        // Another day's stamp does not suppress today's greeting.
        s.greeted_day = 20260216;
        assert_eq!(greeting(&s, day), Some(SPRING_FESTIVAL));
        s.greeted_day = 20260218;
        assert_eq!(greeting(&s, day), Some(SPRING_FESTIVAL));
        s.greeted_day = 20260217;
        assert_eq!(greeting(&s, day), None);
    }

    #[test]
    fn invalid_local_dates_do_not_greet() {
        let mut s = all_enabled();
        s.birthday = "02-29".into();
        s.first_met = 20240229;
        for (year, month, day) in [
            (0, 1, 1),
            (2026, 0, 1),
            (2026, 13, 1),
            (2026, 1, 0),
            (2026, 1, 32),
            (2026, 4, 31),
            (2025, 2, 29),
            (2100, 2, 29),
        ] {
            assert_eq!(
                greeting(&s, local(year, month, day)),
                None,
                "{year}-{month:02}-{day:02}"
            );
        }
        // Hours and weekday are irrelevant; only the local date matters.
        let mut late = local(2024, 2, 29);
        late.wHour = 23;
        late.wMinute = 59;
        late.wDayOfWeek = 4;
        assert_eq!(greeting(&s, late), Some(BIRTHDAY));
    }
}
