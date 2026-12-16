use std::time::{Duration, Instant};

const SAMPLE_GAP_LIMIT: Duration = Duration::from_secs(5 * 60);
const IDLE_RESET: Duration = Duration::from_secs(5 * 60);
const IDLE_PAUSE: Duration = Duration::from_secs(60);
const REST_AFTER: Duration = Duration::from_secs(50 * 60);
const SAMPLE_PERIOD: Duration = Duration::from_secs(30);

// Sample at the pause and reset boundaries even when input stopped between ticks.
pub(super) fn next_delay(idle: Duration) -> Duration {
    [IDLE_PAUSE, IDLE_RESET]
        .into_iter()
        .find(|&limit| idle < limit)
        .map_or(SAMPLE_PERIOD, |limit| (limit - idle).min(SAMPLE_PERIOD))
}

/// Tracks continuous computer use from samples supplied by the caller.
///
/// The caller samples every 30 seconds. A gap of five minutes between samples,
/// or five minutes without input, ends the current period. A sample taken
/// after at least a minute without input pauses the counter at that boundary
/// without clearing it. Once fifty minutes of counted time have accumulated,
/// `sample` returns `true` when the user is active and the reminder can appear.
#[derive(Default)]
pub(super) struct RestClock {
    last: Option<(Instant, bool)>,
    active: Duration,
}

impl RestClock {
    pub(super) fn sample(&mut self, now: Instant, idle: Duration, can_display: bool) -> bool {
        let paused = idle >= IDLE_PAUSE;
        let Some((last, was_paused)) = self.last.replace((now, paused)) else {
            return false;
        };
        let interval = now.saturating_duration_since(last);
        if interval >= SAMPLE_GAP_LIMIT || idle >= IDLE_RESET {
            self.active = Duration::ZERO;
            return false;
        }
        self.active += if was_paused {
            // A new input during this interval resumes the counter.
            if idle <= interval {
                idle.min(IDLE_PAUSE)
            } else {
                Duration::ZERO
            }
        } else {
            interval.saturating_sub(idle.saturating_sub(IDLE_PAUSE))
        };
        if paused || self.active < REST_AFTER || !can_display {
            return false;
        }
        self.active = Duration::ZERO;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_secs(30);
    const ACTIVE: Duration = Duration::from_secs(1);
    const PAUSE: Duration = Duration::from_secs(60);
    const AWAY: Duration = Duration::from_secs(5 * 60);

    struct Drive {
        clock: RestClock,
        now: Instant,
    }

    impl Drive {
        fn new() -> Self {
            let mut clock = RestClock::default();
            let now = Instant::now();
            assert!(!clock.sample(now, Duration::ZERO, true));
            Self { clock, now }
        }

        fn at(&mut self, offset: Duration, idle: Duration) -> bool {
            self.now += offset;
            self.clock.sample(self.now, idle, true)
        }

        fn sample(&mut self, idle: Duration) -> bool {
            self.at(STEP, idle)
        }
    }

    #[test]
    fn short_breaks_between_regular_ticks_reach_both_thresholds() {
        let mut drive = Drive::new();
        assert!(!drive.sample(Duration::from_secs(28)));
        assert!(!drive.sample(Duration::from_secs(58)));
        let pause = next_delay(Duration::from_secs(58));
        assert_eq!(pause, Duration::from_secs(2));
        assert!(!drive.at(pause, PAUSE));
        assert_eq!(drive.clock.active, Duration::from_secs(62));
        assert_eq!(next_delay(PAUSE), STEP);
        let reset = next_delay(Duration::from_secs(298));
        assert_eq!(reset, Duration::from_secs(2));
        assert!(!drive.at(reset, AWAY));
        assert_eq!(drive.clock.active, Duration::ZERO);
        assert_eq!(next_delay(AWAY), STEP);
    }

    #[test]
    fn busy_bubble_delays_reminder_until_free_unless_user_takes_a_break() {
        for away in [false, true] {
            let mut drive = Drive::new();
            for _ in 0..99 {
                assert!(!drive.sample(ACTIVE));
            }
            drive.now += STEP;
            assert!(!drive.clock.sample(drive.now, ACTIVE, false));
            if away {
                assert!(!drive.sample(AWAY));
            }
            assert_eq!(drive.sample(ACTIVE), !away);
            assert!(!drive.sample(ACTIVE));
        }
    }

    #[test]
    fn continuous_use_reminds_once_per_fifty_minutes() {
        let mut drive = Drive::new();
        for _ in 0..99 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(ACTIVE));

        for _ in 0..99 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(ACTIVE));
    }

    #[test]
    fn five_minutes_away_starts_a_fresh_period() {
        let mut drive = Drive::new();
        for _ in 0..60 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(!drive.sample(AWAY));

        assert!(!drive.sample(STEP));
        for _ in 0..98 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(ACTIVE));
    }

    #[test]
    fn a_pause_below_five_minutes_only_stops_the_accumulation() {
        let mut drive = Drive::new();
        for _ in 0..59 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(!drive.sample(STEP));
        for tick in 0..8 {
            assert!(!drive.sample(PAUSE + STEP * tick));
        }
        assert!(!drive.sample(Duration::from_secs(5)));
        for _ in 0..38 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.at(Duration::from_secs(25), ACTIVE));
    }

    #[test]
    fn fifty_nine_seconds_without_input_still_counts() {
        let mut drive = Drive::new();
        for _ in 0..99 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(PAUSE - Duration::from_secs(1)));
    }

    #[test]
    fn reaching_fifty_minutes_at_the_pause_defers_the_reminder() {
        let mut drive = Drive::new();
        for _ in 0..98 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(!drive.sample(STEP));
        assert!(!drive.sample(PAUSE));
        assert!(drive.sample(ACTIVE));
    }

    #[test]
    fn a_five_minute_sampling_gap_starts_a_fresh_period() {
        let mut drive = Drive::new();
        for _ in 0..90 {
            assert!(!drive.sample(ACTIVE));
        }
        // Counting this interval would already reach the fifty-minute mark.
        assert!(!drive.at(AWAY, Duration::ZERO));

        for _ in 0..99 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(ACTIVE));
    }

    #[test]
    fn a_gap_below_five_minutes_is_counted() {
        let mut drive = Drive::new();
        assert!(!drive.at(AWAY - Duration::from_secs(1), Duration::ZERO));
        assert!(!drive.at(AWAY - Duration::from_secs(1), Duration::ZERO));

        for _ in 0..80 {
            assert!(!drive.sample(ACTIVE));
        }
        assert!(drive.sample(ACTIVE));
    }
}
