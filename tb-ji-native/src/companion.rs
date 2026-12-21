use std::{
    collections::BTreeSet,
    fmt::Write,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::SYSTEMTIME;

const SAVE_INTERVAL: Duration = Duration::from_secs(60);
const RECENT_LIMIT: usize = 3;
const EMPTY_RECENT: &str = "暂无互动记录，点我或摸摸头试试";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Interaction {
    Click,
    Pet,
}

impl Interaction {
    fn label(self) -> &'static str {
        match self {
            Self::Click => "点击",
            Self::Pet => "摸头",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecentInteraction {
    hour: u16,
    minute: u16,
    action: Interaction,
}

/// Local-only companionship statistics. `days` stores each accompanied local
/// calendar date once, so restarting or moving the clock back to a date that
/// was already recorded cannot count that day again.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Stats {
    days: BTreeSet<u32>,
    active_nanos: u64,
    clicks: u64,
    pets: u64,
    recent: Vec<RecentInteraction>,
}

impl Stats {
    fn add_day(&mut self, day: u32) -> bool {
        self.days.insert(day)
    }

    fn add_active(&mut self, elapsed: Duration) {
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.active_nanos = self.active_nanos.saturating_add(nanos);
    }

    pub(crate) fn record(&mut self, kind: Interaction, local: SYSTEMTIME) {
        match kind {
            Interaction::Click => self.clicks = self.clicks.saturating_add(1),
            Interaction::Pet => self.pets = self.pets.saturating_add(1),
        }
        self.recent.push(RecentInteraction {
            hour: local.wHour,
            minute: local.wMinute,
            action: kind,
        });
        if self.recent.len() > RECENT_LIMIT {
            let discard = self.recent.len() - RECENT_LIMIT;
            self.recent.drain(..discard);
        }
    }

    /// Number of distinct local dates recorded as accompanied.
    pub(crate) fn days(&self) -> usize {
        self.days.len()
    }

    /// Whole hours accumulated while companionship recording was active.
    pub(crate) fn active_hours(&self) -> u64 {
        self.active_nanos / 3_600_000_000_000
    }

    /// Total recorded clicks and head pets, saturating at `u64::MAX`.
    pub(crate) fn interactions(&self) -> u64 {
        self.clicks.saturating_add(self.pets)
    }

    pub(crate) fn summary(&self) -> String {
        let total_seconds = self.active_nanos / 1_000_000_000;
        let hours = total_seconds / 3600;
        let minutes = total_seconds % 3600 / 60;
        let seconds = total_seconds % 60;
        let mut summary = format!(
            "陪伴 {} 天\n累计{hours}时{minutes}分{seconds}秒\n点击 {} 次\n摸头 {} 次\n最近互动",
            self.days.len(),
            self.clicks,
            self.pets
        );
        if self.recent.is_empty() {
            summary.push('\n');
            summary.push_str(EMPTY_RECENT);
        }
        for entry in self.recent.iter().rev().take(RECENT_LIMIT) {
            write!(
                summary,
                "\n{:02}:{:02} {}",
                entry.hour,
                entry.minute,
                entry.action.label()
            )
            .unwrap();
        }
        summary
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    active: bool,
}

/// Accumulates only the intervals whose previous sample was active. The
/// caller must sample on activity changes as well as periodically, so a pause
/// is settled at its actual boundary.
#[derive(Default)]
pub(crate) struct Clock {
    last: Option<Sample>,
    unsaved: Duration,
}

impl Clock {
    /// Returns whether changed statistics should be persisted now: when a new
    /// local date starts, when active recording pauses, or after 60 seconds of
    /// unsaved active time.
    pub(crate) fn update(
        &mut self,
        stats: &mut Stats,
        active: bool,
        now: Instant,
        local: SYSTEMTIME,
    ) -> bool {
        let day = day_key(local);
        let Some(last) = self.last.replace(Sample { at: now, active }) else {
            return active && stats.add_day(day);
        };

        let elapsed = now.saturating_duration_since(last.at);
        let accrued = last.active && !elapsed.is_zero();
        if accrued {
            stats.add_active(elapsed);
            self.unsaved += elapsed;
        }
        let new_day = (active || accrued) && stats.add_day(day);
        let persist = new_day || (last.active && !active) || self.unsaved >= SAVE_INTERVAL;
        if persist {
            self.unsaved = Duration::ZERO;
        }
        persist
    }
}

pub(super) fn day_key(local: SYSTEMTIME) -> u32 {
    u32::from(local.wYear) * 10_000 + u32::from(local.wMonth) * 100 + u32::from(local.wDay)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDayOfWeek: 0,
            wDay: day,
            wHour: hour,
            wMinute: minute,
            wSecond: 0,
            wMilliseconds: 0,
        }
    }

    fn day(year: u16, month: u16, day_of_month: u16) -> SYSTEMTIME {
        local(year, month, day_of_month, 12, 0)
    }

    fn assert_summary_bounds(summary: &str) {
        let lines: Vec<_> = summary.lines().collect();
        assert!(!lines.is_empty(), "summary should not be empty");
        assert!(lines.len() <= 9, "too many lines:\n{summary}");
        for line in lines {
            assert!(!line.is_empty(), "empty line:\n{summary}");
            assert!(
                line.chars().count() <= 16,
                "line exceeds 16 characters ({}/16): {line:?}\n{summary}",
                line.chars().count()
            );
        }
    }

    struct Drive {
        clock: Clock,
        stats: Stats,
        now: Instant,
    }

    impl Drive {
        fn new() -> Self {
            Self {
                clock: Clock::default(),
                stats: Stats::default(),
                now: Instant::now(),
            }
        }

        fn tick(&mut self, step: Duration, active: bool, local: SYSTEMTIME) -> bool {
            self.now += step;
            self.clock.update(&mut self.stats, active, self.now, local)
        }
    }

    #[test]
    fn empty_summary_has_zeroes_and_an_example() {
        let summary = Stats::default().summary();
        assert_summary_bounds(&summary);
        assert!(summary.contains("陪伴 0 天"));
        assert!(summary.contains("累计0时0分0秒"));
        assert!(summary.contains("点击 0 次"));
        assert!(summary.contains("摸头 0 次"));
        assert!(summary.contains(EMPTY_RECENT));
        assert_eq!(summary.lines().count(), 6);
    }

    #[test]
    fn records_clicks_and_pets_and_keeps_only_the_three_most_recent() {
        let mut stats = Stats::default();
        stats.record(Interaction::Click, local(2026, 12, 18, 8, 5));
        stats.record(Interaction::Pet, local(2026, 12, 18, 9, 10));
        stats.record(Interaction::Click, local(2026, 12, 18, 10, 15));
        stats.record(Interaction::Pet, local(2026, 12, 18, 11, 20));

        assert_eq!(stats.clicks, 2);
        assert_eq!(stats.pets, 2);
        let summary = stats.summary();
        assert_summary_bounds(&summary);
        assert!(summary.contains("点击 2 次"));
        assert!(summary.contains("摸头 2 次"));
        assert!(!summary.contains(EMPTY_RECENT));
        assert!(!summary.contains("08:05"));
        let newest = summary.find("11:20 摸头").unwrap();
        let middle = summary.find("10:15 点击").unwrap();
        let oldest = summary.find("09:10 摸头").unwrap();
        assert!(newest < middle && middle < oldest);
        assert_eq!(summary.lines().count(), 8);
    }

    #[test]
    fn settles_duration_from_the_previous_active_state() {
        let d = day(2026, 12, 18);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, d));
        assert!(!drive.tick(Duration::from_secs(10), true, d));
        assert!(drive.tick(Duration::from_secs(5), false, d));
        assert_eq!(drive.stats.active_nanos, 15_000_000_000);

        assert!(!drive.tick(Duration::from_secs(20), false, d));
        assert!(!drive.tick(Duration::from_secs(3), true, d));
        assert!(!drive.tick(Duration::from_secs(7), true, d));
        assert_eq!(drive.stats.active_nanos, 22_000_000_000);
        assert!(drive.stats.summary().contains("累计0时0分22秒"));
    }

    #[test]
    fn persists_at_sixty_seconds_not_on_every_tick() {
        let d = day(2026, 12, 18);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, d));
        let mut save_ticks = Vec::new();
        for tick in 1..=1200 {
            if drive.tick(Duration::from_millis(100), true, d) {
                save_ticks.push(tick);
            }
        }
        assert_eq!(save_ticks, vec![600, 1200]);
        assert_eq!(drive.stats.active_nanos, 120_000_000_000);
        assert!(drive.stats.summary().contains("累计0时2分0秒"));

        // A long update persists immediately and does not leave an overdue
        // second save queued for the next short tick.
        assert!(drive.tick(Duration::from_secs(130), true, d));
        assert!(!drive.tick(Duration::from_secs(30), true, d));
        assert!(drive.tick(Duration::from_secs(30), true, d));
        assert_eq!(drive.stats.active_nanos, 310_000_000_000);
    }

    #[test]
    fn pause_is_persisted_once_and_resets_the_save_interval() {
        let d = day(2026, 12, 18);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, d));
        assert!(!drive.tick(Duration::from_secs(25), true, d));
        assert!(drive.tick(Duration::from_secs(5), false, d));
        assert!(!drive.tick(Duration::from_secs(40), false, d));

        assert!(!drive.tick(Duration::from_secs(5), true, d));
        assert_eq!(drive.stats.active_nanos, 30_000_000_000);
        assert!(!drive.tick(Duration::from_secs(25), true, d));
        assert!(!drive.tick(Duration::from_secs(34), true, d));
        assert!(drive.tick(Duration::from_secs(1), true, d));
        assert_eq!(drive.stats.active_nanos, 90_000_000_000);
    }

    #[test]
    fn first_inactive_samples_do_not_record_a_day_or_time() {
        let mut drive = Drive::new();
        assert!(!drive.tick(Duration::ZERO, false, day(2026, 12, 18)));
        assert!(!drive.tick(Duration::from_secs(300), false, day(2026, 12, 19)));
        assert_eq!(drive.stats, Stats::default());

        assert!(drive.tick(Duration::from_secs(300), true, day(2026, 12, 19)));
        assert_eq!(drive.stats.days.len(), 1);
        assert_eq!(drive.stats.active_nanos, 0);
        let summary = drive.stats.summary();
        assert!(summary.contains("陪伴 1 天"));
        assert!(summary.contains("累计0时0分0秒"));
    }

    #[test]
    fn new_local_day_persists_and_rollback_never_counts_a_date_twice() {
        let first = day(2026, 12, 18);
        let second = day(2026, 12, 19);
        let third = day(2026, 12, 20);
        let earlier = day(2026, 12, 17);
        let mut drive = Drive::new();

        assert!(drive.tick(Duration::ZERO, true, first));
        assert!(drive.tick(Duration::from_secs(30), true, second));
        assert_eq!(drive.stats.days.len(), 2);
        assert_eq!(drive.stats.active_nanos, 30_000_000_000);

        assert!(!drive.tick(Duration::from_secs(20), true, second));
        assert!(!drive.tick(Duration::from_secs(10), true, first));
        assert!(!drive.tick(Duration::from_secs(5), true, second));
        assert_eq!(drive.stats.days.len(), 2);
        assert_eq!(drive.stats.active_nanos, 65_000_000_000);

        assert!(drive.tick(Duration::from_secs(5), true, third));
        assert_eq!(drive.stats.days.len(), 3);
        assert!(drive.tick(Duration::from_secs(1), true, earlier));
        assert_eq!(drive.stats.days.len(), 4);
        assert!(!drive.tick(Duration::from_secs(1), true, earlier));
        assert!(!drive.tick(Duration::from_secs(1), true, third));
        assert_eq!(drive.stats.days.len(), 4);
        assert_eq!(drive.stats.active_nanos, 73_000_000_000);
        assert!(drive.stats.summary().contains("陪伴 4 天"));
        assert!(drive.stats.summary().contains("累计0时1分13秒"));
    }

    #[test]
    fn crossing_midnight_while_inactive_adds_neither_day_nor_time() {
        let first = day(2026, 12, 18);
        let second = day(2026, 12, 19);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, first));
        assert!(drive.tick(Duration::from_secs(10), false, first));
        assert!(!drive.tick(Duration::from_secs(3600), false, second));
        assert_eq!(drive.stats.days.len(), 1);
        assert_eq!(drive.stats.active_nanos, 10_000_000_000);

        assert!(drive.tick(Duration::from_secs(3600), true, second));
        assert_eq!(drive.stats.days.len(), 2);
        assert_eq!(drive.stats.active_nanos, 10_000_000_000);
    }

    #[test]
    fn restart_keeps_loaded_stats_and_dedupes_the_same_day() {
        let d = day(2026, 12, 18);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, d));
        assert!(!drive.tick(Duration::from_secs(30), true, d));
        drive
            .stats
            .record(Interaction::Click, local(2026, 12, 18, 9, 30));

        let saved = serde_json::to_string(&drive.stats).unwrap();
        let mut stats: Stats = serde_json::from_str(&saved).unwrap();
        let mut clock = Clock::default();
        let now = drive.now;
        assert!(!clock.update(&mut stats, true, now, d));
        assert_eq!(stats.days.len(), 1);
        assert!(!clock.update(&mut stats, true, now + Duration::from_secs(45), d));
        assert_eq!(stats.active_nanos, 75_000_000_000);
        assert!(clock.update(&mut stats, false, now + Duration::from_secs(45), d));
        assert_eq!(stats.active_nanos, 75_000_000_000);
        let summary = stats.summary();
        assert_summary_bounds(&summary);
        assert!(summary.contains("陪伴 1 天"));
        assert!(summary.contains("累计0时1分15秒"));
        assert!(summary.contains("点击 1 次"));
        assert!(summary.contains("09:30 点击"));
    }

    #[test]
    fn clearing_stats_and_clock_restarts_from_zero_on_the_same_day() {
        let d = day(2026, 12, 18);
        let mut drive = Drive::new();
        assert!(drive.tick(Duration::ZERO, true, d));
        assert!(!drive.tick(Duration::from_secs(15), true, d));
        drive
            .stats
            .record(Interaction::Click, local(2026, 12, 18, 10, 20));
        drive
            .stats
            .record(Interaction::Pet, local(2026, 12, 18, 10, 21));
        assert!(drive.stats.summary().contains("陪伴 1 天"));

        drive.stats = Stats::default();
        drive.clock = Clock::default();
        let cleared = drive.stats.summary();
        assert_summary_bounds(&cleared);
        assert!(cleared.contains("陪伴 0 天"));
        assert!(cleared.contains("累计0时0分0秒"));
        assert!(cleared.contains("点击 0 次"));
        assert!(cleared.contains("摸头 0 次"));
        assert!(cleared.contains(EMPTY_RECENT));

        assert!(drive.tick(Duration::ZERO, true, d));
        assert!(!drive.tick(Duration::from_secs(12), true, d));
        assert!(drive.tick(Duration::ZERO, false, d));
        let restarted = drive.stats.summary();
        assert_summary_bounds(&restarted);
        assert!(restarted.contains("陪伴 1 天"));
        assert!(restarted.contains("累计0时0分12秒"));
        assert!(restarted.contains("点击 0 次"));
        assert!(restarted.contains("摸头 0 次"));
        assert!(restarted.contains(EMPTY_RECENT));
    }

    #[test]
    fn serialization_uses_camel_case_and_missing_fields_default() {
        let mut stats = Stats::default();
        stats.record(Interaction::Click, local(2026, 12, 18, 14, 32));
        stats.record(Interaction::Pet, local(2026, 12, 18, 14, 33));

        let value = serde_json::to_value(&stats).unwrap();
        let mut keys: Vec<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(keys, ["activeNanos", "clicks", "days", "pets", "recent"]);
        assert_eq!(value["recent"][0]["action"], "click");
        assert_eq!(value["recent"][1]["action"], "pet");
        assert_eq!(value["recent"][0]["hour"], 14);
        assert_eq!(value["recent"][0]["minute"], 32);

        let round_trip: Stats = serde_json::from_value(value).unwrap();
        assert_eq!(round_trip, stats);
        let empty: Stats = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, Stats::default());
    }

    #[test]
    fn summary_shows_full_duration_and_stays_bounded_for_extreme_duration() {
        let mut stats = Stats::default();
        stats.active_nanos = 3661 * 1_000_000_000 + 999_999_999;
        let summary = stats.summary();
        assert_summary_bounds(&summary);
        assert!(summary.contains("累计1时1分1秒"));

        stats.days.extend([20_261_218, 20_261_219, 20_261_220]);
        stats.clicks = 123_456_789;
        stats.pets = 98_765_432;
        for minute in 57..60 {
            stats.record(Interaction::Pet, local(2026, 12, 20, 23, minute));
        }
        stats.active_nanos = u64::MAX;
        let summary = stats.summary();
        assert_summary_bounds(&summary);
        assert!(summary.contains("陪伴 3 天"));
        assert!(summary.contains("累计5124095时34分33秒"));
        assert!(summary.contains("23:59 摸头"));
    }
}
