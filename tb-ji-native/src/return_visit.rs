use std::time::{Duration, Instant};

const SAMPLE_GAP_LIMIT: Duration = Duration::from_secs(5);
const LIGHT_AFTER: Duration = Duration::from_secs(5 * 60);
const GREETING_AFTER: Duration = Duration::from_secs(30 * 60);
const LONG_AFTER: Duration = Duration::from_secs(120 * 60);
const LIGHT_CHANCE: f64 = 1.0 / 3.0;

const LIGHT_LINE: &str = "回来啦，我刚刚还在这儿等你。";
const GREETING_LINE: &str = "欢迎回来，好久不见，想你了。";
const LONG_LINE: &str = "你终于回来啦！真的好久不见，好想你呀！";

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    since_input: Duration,
}

/// Turns one-second idle-time samples into at most one return greeting.
///
/// The first sample only establishes a baseline, so startup, reset, and
/// recovery after a sampling stall never count pre-existing idle time.
#[derive(Default)]
pub(crate) struct Tracker {
    last: Option<Sample>,
}

impl Tracker {
    pub(crate) fn sample(
        &mut self,
        now: Instant,
        idle: Duration,
        roll: f64,
    ) -> Option<&'static str> {
        let Some(last) = self.last else {
            self.last = Some(Sample {
                at: now,
                since_input: Duration::ZERO,
            });
            return None;
        };
        let elapsed = now.saturating_duration_since(last.at);
        if elapsed > SAMPLE_GAP_LIMIT {
            self.last = Some(Sample {
                at: now,
                since_input: Duration::ZERO,
            });
            return None;
        }
        let expected = last.since_input.saturating_add(elapsed);
        if idle >= expected {
            self.last = Some(Sample {
                at: now,
                since_input: expected,
            });
            return None;
        }
        // The latest input happened `idle` before this tick. Comparing it with
        // the previous input age includes the time lost between poll ticks.
        let away = expected - idle;
        self.last = Some(Sample {
            at: now,
            since_input: idle,
        });
        line(away, roll)
    }

    pub(crate) fn reset(&mut self) {
        self.last = None;
    }
}

fn line(away: Duration, roll: f64) -> Option<&'static str> {
    if away >= LONG_AFTER {
        Some(LONG_LINE)
    } else if away >= GREETING_AFTER {
        Some(GREETING_LINE)
    } else if away >= LIGHT_AFTER && (0.0..LIGHT_CHANCE).contains(&roll) {
        Some(LIGHT_LINE)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(60 * 60);

    struct Drive {
        tracker: Tracker,
        now: Instant,
        last_input: Instant,
    }

    impl Drive {
        fn new() -> Self {
            let now = Instant::now();
            let mut tracker = Tracker::default();
            assert_eq!(tracker.sample(now, Duration::ZERO, 0.0), None);
            Self {
                tracker,
                now,
                last_input: now,
            }
        }

        fn sample(&mut self, advance: Duration, idle: Duration, roll: f64) -> Option<&'static str> {
            self.now += advance;
            self.tracker.sample(self.now, idle, roll)
        }

        fn idle_for(&mut self, duration: Duration) {
            let end = self.now + duration;
            while self.now < end {
                let step = SECOND.min(end - self.now);
                self.now += step;
                let idle = self.now.saturating_duration_since(self.last_input);
                assert_eq!(self.tracker.sample(self.now, idle, 0.0), None);
            }
        }

        fn return_now(&mut self, roll: f64) -> Option<&'static str> {
            self.last_input = self.now;
            self.tracker.sample(self.now, Duration::ZERO, roll)
        }

        fn typing(&mut self, roll: f64) -> Option<&'static str> {
            self.now += SECOND;
            let idle = Duration::from_millis(100);
            self.last_input = self.now - idle;
            self.tracker.sample(self.now, idle, roll)
        }
    }

    #[test]
    fn first_sample_never_greets_and_ignores_idle_from_before_startup() {
        let now = Instant::now();
        for idle in [
            Duration::ZERO,
            LIGHT_AFTER - SECOND,
            LIGHT_AFTER,
            GREETING_AFTER,
            LONG_AFTER,
            8 * HOUR,
        ] {
            let mut tracker = Tracker::default();
            assert_eq!(tracker.sample(now, idle, 0.0), None, "{idle:?}");
            assert_eq!(
                tracker.sample(now + SECOND, idle + SECOND, 0.0),
                None,
                "{idle:?}"
            );
            assert_eq!(
                tracker.sample(now + SECOND, Duration::ZERO, 0.0),
                None,
                "{idle:?}"
            );
        }
    }

    #[test]
    fn return_tier_depends_on_away_duration_and_roll() {
        let just_below_third = f64::from_bits((1.0f64 / 3.0).to_bits() - 1);
        for (away, roll, expected) in [
            (LIGHT_AFTER - SECOND, 0.0, None),
            (LIGHT_AFTER, 0.0, Some(LIGHT_LINE)),
            (LIGHT_AFTER, LIGHT_CHANCE, None),
            (LIGHT_AFTER, just_below_third, Some(LIGHT_LINE)),
            (LIGHT_AFTER + 10 * MINUTE, 0.32, Some(LIGHT_LINE)),
            (LIGHT_AFTER + 10 * MINUTE, 0.34, None),
            (GREETING_AFTER - SECOND, 0.2, Some(LIGHT_LINE)),
            (GREETING_AFTER - SECOND, 1.0, None),
            (GREETING_AFTER, 1.0, Some(GREETING_LINE)),
            (GREETING_AFTER, 0.0, Some(GREETING_LINE)),
            (LONG_AFTER - SECOND, 1.0, Some(GREETING_LINE)),
            (LONG_AFTER, 1.0, Some(LONG_LINE)),
            (LONG_AFTER + HOUR, 1.0, Some(LONG_LINE)),
        ] {
            let mut drive = Drive::new();
            drive.idle_for(away);
            assert_eq!(
                drive.return_now(roll),
                expected,
                "away={away:?} roll={roll}"
            );
        }
        assert_ne!(LIGHT_LINE, GREETING_LINE);
        assert_ne!(GREETING_LINE, LONG_LINE);
        assert_ne!(LIGHT_LINE, LONG_LINE);
    }

    #[test]
    fn polling_gap_around_a_threshold_uses_the_full_input_interval() {
        for (threshold, trigger, roll, expected) in [
            (LIGHT_AFTER, LIGHT_AFTER - SECOND, 0.0, Some(LIGHT_LINE)),
            (
                GREETING_AFTER,
                GREETING_AFTER - SECOND,
                1.0,
                Some(GREETING_LINE),
            ),
            (LONG_AFTER, LONG_AFTER - SECOND, 1.0, Some(LONG_LINE)),
        ] {
            let mut drive = Drive::new();
            drive.idle_for(threshold - 2 * SECOND);
            assert_eq!(drive.sample(SECOND, trigger, roll), None);
            assert_eq!(
                drive.sample(
                    Duration::from_millis(1500),
                    Duration::from_millis(200),
                    roll
                ),
                expected
            );
        }

        let mut drive = Drive::new();
        drive.idle_for(LIGHT_AFTER - 2 * SECOND);
        assert_eq!(drive.sample(SECOND, LIGHT_AFTER - SECOND, 0.0), None);
        assert_eq!(drive.sample(SECOND, Duration::from_millis(1200), 0.0), None);
    }

    #[test]
    fn continuous_input_never_greets_and_a_return_triggers_at_most_once() {
        let mut drive = Drive::new();
        for _ in 0..(LONG_AFTER.as_secs() + 60) {
            assert_eq!(drive.typing(0.0), None);
        }
        drive.idle_for(10 * MINUTE);
        assert_eq!(drive.return_now(0.0), Some(LIGHT_LINE));
        for _ in 0..10 {
            assert_eq!(drive.typing(0.0), None);
        }

        // A missed probability roll is consumed; later active ticks do not retry it.
        let mut drive = Drive::new();
        drive.idle_for(10 * MINUTE);
        assert_eq!(drive.return_now(0.5), None);
        for _ in 0..10 {
            assert_eq!(drive.typing(0.0), None);
        }
        drive.idle_for(30 * MINUTE);
        assert_eq!(drive.return_now(1.0), Some(GREETING_LINE));
    }

    #[test]
    fn long_sampling_stall_resets_instead_of_replaying_time() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.sample(now, Duration::ZERO, 0.0), None);
        let after_stall = now + 4 * HOUR;
        assert_eq!(
            tracker.sample(after_stall, Duration::from_millis(100), 0.0),
            None
        );
        assert_eq!(
            tracker.sample(after_stall + SECOND, Duration::from_millis(100), 0.0),
            None
        );

        // A stall after a real away period must not replay that period on return.
        let mut drive = Drive::new();
        drive.idle_for(10 * MINUTE);
        let stalled_at = drive.now + 3 * HOUR;
        let idle = stalled_at.saturating_duration_since(drive.last_input);
        assert_eq!(drive.tracker.sample(stalled_at, idle, 0.0), None);
        assert_eq!(
            drive
                .tracker
                .sample(stalled_at + SECOND, Duration::from_millis(50), 0.0),
            None
        );

        // Only time observed after the discontinuity counts toward a later return.
        let mut drive = Drive::new();
        let stalled_at = drive.now + HOUR;
        assert_eq!(
            drive
                .tracker
                .sample(stalled_at, Duration::from_millis(100), 0.0),
            None
        );
        drive.now = stalled_at;
        drive.last_input = stalled_at;
        drive.idle_for(30 * MINUTE);
        assert_eq!(drive.return_now(1.0), Some(GREETING_LINE));
    }

    #[test]
    fn reset_excludes_hidden_time_and_does_not_replay_on_reveal() {
        let mut drive = Drive::new();
        drive.tracker.reset();
        let reveal = drive.now + 3 * HOUR;
        let stale_idle = reveal.duration_since(drive.last_input);
        assert_eq!(drive.tracker.sample(reveal, stale_idle, 0.0), None);
        assert_eq!(
            drive
                .tracker
                .sample(reveal + SECOND, Duration::from_millis(50), 0.0),
            None
        );

        drive.now = reveal + SECOND;
        drive.last_input = drive.now - Duration::from_millis(50);
        drive.idle_for(10 * MINUTE);
        assert_eq!(drive.return_now(0.0), Some(LIGHT_LINE));
    }

    #[test]
    fn reset_mid_away_starts_the_next_observation_window_fresh() {
        let mut drive = Drive::new();
        drive.idle_for(4 * MINUTE + 59 * SECOND);
        drive.tracker.reset();
        let resumed = drive.now + 2 * SECOND;
        let stale_idle = resumed.duration_since(drive.last_input);
        assert_eq!(drive.tracker.sample(resumed, stale_idle, 0.0), None);
        assert_eq!(
            drive
                .tracker
                .sample(resumed + SECOND, Duration::from_millis(50), 0.0),
            None
        );

        drive.now = resumed + SECOND;
        drive.last_input = drive.now - Duration::from_millis(50);
        drive.idle_for(30 * MINUTE);
        assert_eq!(drive.return_now(1.0), Some(GREETING_LINE));

        let mut drive = Drive::new();
        drive.idle_for(29 * MINUTE);
        drive.tracker.reset();
        let resumed = drive.now + 2 * MINUTE;
        let stale_idle = resumed.duration_since(drive.last_input);
        assert_eq!(drive.tracker.sample(resumed, stale_idle, 0.0), None);
        assert_eq!(
            drive
                .tracker
                .sample(resumed + SECOND, Duration::from_millis(50), 1.0),
            None
        );
    }
}
