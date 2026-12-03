use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Awake,
    Idle,
    Sleeping,
}

impl Phase {
    /// Advances the idle phase for the elapsed input silence.
    ///
    /// Sleep cannot start before the idle threshold. With equal thresholds,
    /// the pet goes directly to sleep. An input event can return the pet to
    /// `Awake` only when automatic wake is enabled.
    pub(super) fn sample(
        self,
        elapsed: Duration,
        idle_after: Duration,
        sleep_after: Duration,
        wake_on_input: bool,
    ) -> Self {
        let sleep_after = sleep_after.max(idle_after);
        let derived = if elapsed >= sleep_after {
            Self::Sleeping
        } else if elapsed >= idle_after {
            Self::Idle
        } else {
            Self::Awake
        };
        if derived == Self::Awake && !wake_on_input && self != Self::Awake {
            self
        } else {
            derived
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Duration = Duration::from_secs(120);
    const SLEEP: Duration = Duration::from_secs(600);

    #[test]
    fn below_idle_delay_stays_awake() {
        assert_eq!(
            Phase::Awake.sample(Duration::ZERO, IDLE, SLEEP, true),
            Phase::Awake
        );
        assert_eq!(
            Phase::Awake.sample(IDLE - Duration::from_millis(1), IDLE, SLEEP, true),
            Phase::Awake
        );
    }

    #[test]
    fn idle_boundary_is_inclusive() {
        assert_eq!(Phase::Awake.sample(IDLE, IDLE, SLEEP, true), Phase::Idle);
        assert_eq!(
            Phase::Awake.sample(IDLE + Duration::from_secs(1), IDLE, SLEEP, true),
            Phase::Idle
        );
        assert_eq!(
            Phase::Awake.sample(SLEEP - Duration::from_millis(1), IDLE, SLEEP, true),
            Phase::Idle
        );
    }

    #[test]
    fn sleep_boundary_is_inclusive() {
        assert_eq!(
            Phase::Idle.sample(SLEEP, IDLE, SLEEP, true),
            Phase::Sleeping
        );
        assert_eq!(
            Phase::Awake.sample(SLEEP + Duration::from_secs(1), IDLE, SLEEP, true),
            Phase::Sleeping
        );
    }

    #[test]
    fn idle_delay_above_sleep_delay_raises_sleep_threshold() {
        let idle_after = Duration::from_secs(900);
        assert_eq!(
            Phase::Awake.sample(Duration::from_secs(899), idle_after, SLEEP, true),
            Phase::Awake
        );
        assert_eq!(
            Phase::Awake.sample(idle_after, idle_after, SLEEP, true),
            Phase::Sleeping
        );
    }

    #[test]
    fn sleep_threshold_follows_the_larger_delay() {
        let sleep_after = Duration::from_secs(2000);
        assert_eq!(
            Phase::Awake.sample(Duration::from_secs(1999), IDLE, sleep_after, true),
            Phase::Idle
        );
        assert_eq!(
            Phase::Awake.sample(sleep_after, IDLE, sleep_after, true),
            Phase::Sleeping
        );
    }

    #[test]
    fn input_wakes_from_idle_and_sleep() {
        assert_eq!(
            Phase::Idle.sample(Duration::ZERO, IDLE, SLEEP, true),
            Phase::Awake
        );
        assert_eq!(
            Phase::Sleeping.sample(Duration::ZERO, IDLE, SLEEP, true),
            Phase::Awake
        );
        assert_eq!(Phase::Sleeping.sample(IDLE, IDLE, SLEEP, true), Phase::Idle);
    }

    #[test]
    fn disabled_auto_wake_keeps_resting_phase() {
        assert_eq!(
            Phase::Idle.sample(Duration::ZERO, IDLE, SLEEP, false),
            Phase::Idle
        );
        assert_eq!(
            Phase::Sleeping.sample(Duration::ZERO, IDLE, SLEEP, false),
            Phase::Sleeping
        );
        assert_eq!(
            Phase::Sleeping.sample(IDLE, IDLE, SLEEP, false),
            Phase::Idle
        );
    }

    #[test]
    fn disabled_auto_wake_still_advances_toward_rest() {
        assert_eq!(Phase::Awake.sample(IDLE, IDLE, SLEEP, false), Phase::Idle);
        assert_eq!(
            Phase::Awake.sample(SLEEP, IDLE, SLEEP, false),
            Phase::Sleeping
        );
        assert_eq!(
            Phase::Idle.sample(SLEEP, IDLE, SLEEP, false),
            Phase::Sleeping
        );
    }
}
