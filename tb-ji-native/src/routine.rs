use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::SYSTEMTIME;

use crate::config::Settings;
use crate::motion::Category;

/// The wall clock is re-read at most once per second while autonomous activity
/// is timed, so phase boundaries and clock changes apply promptly without a
/// system call on every frame.
const REFRESH: Duration = Duration::from_secs(1);

/// Local time-of-day phases of the routine. The routine only scales the
/// autonomous timer and doubles one category weight; it never edits the saved
/// settings or changes any other trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Morning,
    Day,
    Evening,
    Night,
}

impl Phase {
    pub(super) fn from_local(local: SYSTEMTIME) -> Self {
        match local.wHour {
            6..=9 => Self::Morning,
            10..=17 => Self::Day,
            18..=22 => Self::Evening,
            _ => Self::Night,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Morning => "早晨",
            Self::Day => "白天",
            Self::Evening => "傍晚",
            Self::Night => "深夜",
        }
    }

    fn range(self) -> &'static str {
        match self {
            Self::Morning => "06–10",
            Self::Day => "10–18",
            Self::Evening => "18–23",
            Self::Night => "23–06",
        }
    }

    pub(super) fn category(self) -> Category {
        match self {
            Self::Morning | Self::Night => Category::Daily,
            Self::Day => Category::Work,
            Self::Evening => Category::Play,
        }
    }

    /// Percentage of the saved autonomy interval for this phase.
    fn percent(self) -> u32 {
        match self {
            Self::Morning => 80,
            Self::Day => 100,
            Self::Evening => 120,
            Self::Night => 200,
        }
    }

    /// Wait between autonomous attempts, scaled from the saved interval.
    /// Every multiplier is a multiple of 20%, so integer milliseconds are
    /// exact and no floating-point rounding drifts the timer.
    pub(super) fn effective_interval(self, base_seconds: u16) -> Duration {
        Duration::from_millis(u64::from(base_seconds) * u64::from(self.percent()) * 10)
    }
}

/// Doubles the preferred category's weight for autonomous selection. A zero
/// weight stays zero, so a category the user disabled is never re-enabled.
pub(super) fn category_weights(base: [u16; 6], phase: Phase) -> [u16; 6] {
    let mut weights = base;
    let preferred = phase.category() as usize;
    weights[preferred] = weights[preferred].saturating_mul(2);
    weights
}

/// Cached local phase for the autonomy timer. `GetLocalTime` runs only when
/// the cache is empty or older than `REFRESH`, never on every frame.
#[derive(Default)]
pub(super) struct Clock {
    sampled: Option<(Instant, Phase)>,
}

impl Clock {
    pub(super) fn phase(&mut self, now: Instant) -> Phase {
        self.phase_using(now, crate::action_runtime::local_time)
    }

    fn phase_using(&mut self, now: Instant, read: impl FnOnce() -> SYSTEMTIME) -> Phase {
        if let Some((at, phase)) = self.sampled {
            if now.saturating_duration_since(at) < REFRESH {
                return phase;
            }
        }
        let phase = Phase::from_local(read());
        self.sampled = Some((now, phase));
        phase
    }

    /// Drops the cached reading so the next tick picks up the local clock or
    /// settings that changed while autonomy was paused.
    pub(super) fn clear(&mut self) {
        self.sampled = None;
    }
}

fn format_seconds(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis % 1000 == 0 {
        format!("{} 秒", millis / 1000)
    } else {
        let tenths = millis / 100;
        format!("{}.{} 秒", tenths / 10, tenths % 10)
    }
}

fn describe_at(s: &Settings, local: SYSTEMTIME) -> String {
    let phase = Phase::from_local(local);
    let base = s.autonomy_interval_seconds;
    let category = phase.category().label();
    let mut text = format!("{}（{} 点）", phase.label(), phase.range());
    if !s.autonomy_enabled {
        text.push_str("\n自主活动已关闭，作息未生效。\n请先到「自主活动与分类」开启。");
    } else if s.routine_enabled {
        text.push_str(&format!(
            "\n偏好{} · 分类权重 ×2\n每 {} 尝试一次\n基础间隔 {} 秒 × {}%",
            category,
            format_seconds(phase.effective_interval(base)),
            base,
            phase.percent(),
        ));
    } else {
        text.push_str(&format!(
            "\n按原设置每 {base} 秒尝试一次。\n开启作息后，这个时段偏好{category}。"
        ));
    }
    text
}

/// Panel status line: local phase, preferred category, effective autonomy
/// interval, and a hint when autonomous activity is switched off.
pub(crate) fn describe(s: &Settings) -> String {
    describe_at(s, crate::action_runtime::local_time())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn local(hour: u16, minute: u16, second: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wHour: hour,
            wMinute: minute,
            wSecond: second,
            ..Default::default()
        }
    }

    fn at(hour: u16, minute: u16) -> Phase {
        Phase::from_local(local(hour, minute, 0))
    }

    #[test]
    fn phase_boundaries_cover_the_day_and_cross_midnight() {
        assert_eq!(at(5, 59), Phase::Night);
        assert_eq!(at(6, 0), Phase::Morning);
        assert_eq!(at(9, 59), Phase::Morning);
        assert_eq!(at(10, 0), Phase::Day);
        assert_eq!(at(17, 59), Phase::Day);
        assert_eq!(at(18, 0), Phase::Evening);
        assert_eq!(at(22, 59), Phase::Evening);
        assert_eq!(at(23, 0), Phase::Night);
        assert_eq!(at(23, 59), Phase::Night);
        assert_eq!(at(0, 0), Phase::Night);
        // 23–06 is one continuous night phase across the date change.
        assert_eq!(
            Phase::from_local(local(23, 59, 59)),
            Phase::from_local(local(0, 0, 0))
        );
        assert_eq!(Phase::from_local(local(5, 59, 59)), Phase::Night);
        assert_eq!(Phase::from_local(local(6, 0, 0)), Phase::Morning);
    }

    #[test]
    fn effective_intervals_scale_exactly_from_the_saved_interval() {
        let cases: [(Phase, u16, u64); 9] = [
            (Phase::Morning, 60, 48_000),
            (Phase::Day, 60, 60_000),
            (Phase::Evening, 60, 72_000),
            (Phase::Night, 60, 120_000),
            (Phase::Morning, 15, 12_000),
            (Phase::Morning, 17, 13_600),
            (Phase::Evening, 16, 19_200),
            (Phase::Day, 15, 15_000),
            (Phase::Night, 600, 1_200_000),
        ];
        for (phase, base, millis) in cases {
            assert_eq!(
                phase.effective_interval(base),
                Duration::from_millis(millis),
                "{phase:?} {base}"
            );
        }
    }

    #[test]
    fn preferred_category_weight_doubles_and_zero_stays_zero() {
        let base = [40, 20, 10, 20, 5, 0];
        assert_eq!(
            category_weights(base, Phase::Morning),
            [80, 20, 10, 20, 5, 0]
        );
        assert_eq!(category_weights(base, Phase::Day), [40, 20, 10, 20, 10, 0]);
        assert_eq!(
            category_weights(base, Phase::Evening),
            [40, 40, 10, 20, 5, 0]
        );
        assert_eq!(category_weights(base, Phase::Night), [80, 20, 10, 20, 5, 0]);

        // A zero preferred weight stays zero in every phase.
        let zero_daily = [0, 15, 0, 7, 0, 0];
        assert_eq!(category_weights(zero_daily, Phase::Morning), zero_daily);
        assert_eq!(category_weights(zero_daily, Phase::Night), zero_daily);
        let zero_work = [10, 20, 10, 20, 0, 5];
        assert_eq!(category_weights(zero_work, Phase::Day), zero_work);
        let zero_play = [40, 0, 10, 20, 5, 5];
        assert_eq!(category_weights(zero_play, Phase::Evening), zero_play);
        for phase in [Phase::Morning, Phase::Day, Phase::Evening, Phase::Night] {
            assert_eq!(category_weights([0; 6], phase), [0; 6]);
        }

        // Saturated inputs stay within u16; the saved 0–100 weights double
        // exactly to at most 200.
        let full = [100; 6];
        assert_eq!(
            category_weights(full, Phase::Day),
            [100, 100, 100, 100, 200, 100]
        );
        assert_eq!(
            category_weights([0, 0, 0, 0, u16::MAX, 0], Phase::Day),
            [0, 0, 0, 0, u16::MAX, 0]
        );
    }

    #[test]
    fn clock_reads_at_most_once_per_refresh_and_follows_clock_changes() {
        let start = Instant::now();
        let morning = local(9, 0, 0);
        let evening = local(20, 0, 0);
        let reads = Cell::new(0);
        let sample = |clock: &mut Clock, now: Instant, local: SYSTEMTIME| {
            clock.phase_using(now, || {
                reads.set(reads.get() + 1);
                local
            })
        };
        let mut clock = Clock::default();
        assert_eq!(sample(&mut clock, start, morning), Phase::Morning);
        assert_eq!(reads.get(), 1);
        for millis in [0, 250, 999] {
            assert_eq!(
                sample(&mut clock, start + Duration::from_millis(millis), evening),
                Phase::Morning
            );
        }
        assert_eq!(reads.get(), 1);
        assert_eq!(sample(&mut clock, start + REFRESH, evening), Phase::Evening);
        assert_eq!(reads.get(), 2);
        // A backwards wall-clock adjustment applies on the next refresh.
        assert_eq!(
            sample(
                &mut clock,
                start + REFRESH + Duration::from_millis(999),
                morning
            ),
            Phase::Evening
        );
        assert_eq!(reads.get(), 2);
        assert_eq!(
            sample(&mut clock, start + REFRESH * 2, morning),
            Phase::Morning
        );
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn clock_reloads_after_resume_explicit_clear_and_midnight() {
        let start = Instant::now();
        let mut clock = Clock::default();
        assert_eq!(clock.phase_using(start, || local(9, 0, 0)), Phase::Morning);
        // Resume hours later: monotonic time has moved past the cache window,
        // so the new local time is read immediately even if the wall clock
        // jumped to another phase.
        let woke = start + Duration::from_secs(9 * 3600);
        assert_eq!(clock.phase_using(woke, || local(18, 0, 0)), Phase::Evening);

        // If monotonic time paused during sleep, clearing on a settings or
        // autonomy reset forces the fresh reading at the same instant.
        let mut paused = Clock::default();
        assert_eq!(
            paused.phase_using(start, || local(22, 30, 0)),
            Phase::Evening
        );
        paused.clear();
        assert_eq!(paused.phase_using(start, || local(23, 30, 0)), Phase::Night);

        paused.clear();
        assert_eq!(
            paused.phase_using(start, || local(22, 59, 59)),
            Phase::Evening
        );
        assert_eq!(
            paused.phase_using(start + REFRESH, || local(23, 0, 0)),
            Phase::Night
        );
        paused.clear();
        assert_eq!(
            paused.phase_using(start, || local(23, 59, 59)),
            Phase::Night
        );
        assert_eq!(
            paused.phase_using(start + REFRESH, || local(0, 0, 0)),
            Phase::Night
        );
        assert_eq!(
            paused.phase_using(start + REFRESH * 2, || local(5, 59, 59)),
            Phase::Night
        );
        assert_eq!(
            paused.phase_using(start + REFRESH * 3, || local(6, 0, 0)),
            Phase::Morning
        );
    }

    #[test]
    fn describe_reports_phase_preference_interval_and_autonomy_hint() {
        let mut settings = Settings {
            autonomy_enabled: true,
            routine_enabled: true,
            autonomy_interval_seconds: 17,
            ..Settings::default()
        };
        let morning = describe_at(&settings, local(6, 0, 0));
        assert!(morning.contains("13.6 秒") && morning.contains("日常"));
        settings.routine_enabled = false;
        assert!(describe_at(&settings, local(23, 0, 0)).contains("17 秒"));
        settings.autonomy_enabled = false;
        settings.routine_enabled = true;
        let paused = describe_at(&settings, local(12, 0, 0));
        assert!(paused.contains("自主活动已关闭") && !paused.contains("尝试一次"));
    }
}
