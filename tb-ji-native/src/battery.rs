#[derive(Debug, PartialEq, Eq)]
pub(super) enum Event {
    Plugged,
    Unplugged,
    Low,
    Critical,
    Full,
}

#[derive(Default)]
pub(super) struct Battery {
    plugged: Option<bool>,
    low_seen: bool,
    critical_seen: bool,
    full_seen: bool,
}

impl Battery {
    pub(super) fn sample(&mut self, plugged: bool, percent: u8) -> Option<Event> {
        let previous = self.plugged.replace(plugged);
        let level_event = if plugged {
            self.low_seen = false;
            self.critical_seen = false;
            if percent == 100 && !self.full_seen {
                self.full_seen = true;
                Some(Event::Full)
            } else {
                None
            }
        } else {
            self.full_seen = false;
            if percent < 10 && !self.critical_seen {
                // Critical subsumes Low, even if sampling skipped that band.
                self.low_seen = true;
                self.critical_seen = true;
                Some(Event::Critical)
            } else if percent < 20 && !self.low_seen {
                self.low_seen = true;
                Some(Event::Low)
            } else {
                None
            }
        };

        // The initial sample sets the baseline without emitting an event.
        match (previous?, plugged) {
            (false, true) => Some(Event::Plugged),
            (true, false) => level_event.or(Some(Event::Unplugged)),
            _ => level_event,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Battery, Event::*};

    #[test]
    fn initial_level_is_silent_and_not_replayed() {
        for (plugged, percent) in [(false, 19), (false, 0), (true, 100)] {
            let mut battery = Battery::default();
            assert_eq!(battery.sample(plugged, percent), None);
            assert_eq!(battery.sample(plugged, percent), None);
        }

        let mut battery = Battery::default();
        assert_eq!(battery.sample(false, 19), None);
        assert_eq!(battery.sample(false, 9), Some(Critical));
    }

    #[test]
    fn plug_transitions_emit_only_once() {
        let mut battery = Battery::default();
        assert_eq!(battery.sample(false, 50), None);
        assert_eq!(battery.sample(true, 50), Some(Plugged));
        assert_eq!(battery.sample(true, 50), None);
        assert_eq!(battery.sample(false, 50), Some(Unplugged));
        assert_eq!(battery.sample(false, 50), None);
    }

    #[test]
    fn discharge_thresholds_are_strict_and_only_rearmed_by_plugging_in() {
        let mut battery = Battery::default();
        assert_eq!(battery.sample(false, 21), None);
        assert_eq!(battery.sample(false, 20), None);
        assert_eq!(battery.sample(false, 19), Some(Low));
        assert_eq!(battery.sample(false, 20), None);
        assert_eq!(battery.sample(false, 19), None);
        assert_eq!(battery.sample(false, 10), None);
        assert_eq!(battery.sample(false, 9), Some(Critical));
        assert_eq!(battery.sample(false, 0), None);
        assert_eq!(battery.sample(false, 25), None);
        assert_eq!(battery.sample(false, 9), None);

        assert_eq!(battery.sample(true, 9), Some(Plugged));
        assert_eq!(battery.sample(true, 0), None);
        assert_eq!(battery.sample(true, 10), None);
        assert_eq!(battery.sample(false, 10), Some(Low));
        assert_eq!(battery.sample(false, 9), Some(Critical));
    }

    #[test]
    fn skipping_low_emits_only_critical() {
        let mut battery = Battery::default();
        assert_eq!(battery.sample(false, 20), None);
        assert_eq!(battery.sample(false, 0), Some(Critical));
        assert_eq!(battery.sample(false, 19), None);
        assert_eq!(battery.sample(false, 9), None);
    }

    #[test]
    fn unplugging_below_a_threshold_prefers_the_most_severe_warning() {
        for (percent, expected) in [(19, Low), (9, Critical)] {
            let mut battery = Battery::default();
            assert_eq!(battery.sample(true, 20), None);
            assert_eq!(battery.sample(false, percent), Some(expected));
            assert_eq!(battery.sample(false, percent), None);
            assert_eq!(battery.sample(false, 19), None);
        }
    }

    #[test]
    fn full_is_reported_once_per_plugged_period() {
        let mut battery = Battery::default();
        assert_eq!(battery.sample(true, 79), None);
        assert_eq!(battery.sample(true, 80), None);
        assert_eq!(battery.sample(true, 80), None);
        assert_eq!(battery.sample(true, 79), None);
        assert_eq!(battery.sample(true, 80), None);
        assert_eq!(battery.sample(true, 99), None);
        assert_eq!(battery.sample(true, 100), Some(Full));
        assert_eq!(battery.sample(true, 100), None);
        assert_eq!(battery.sample(true, 99), None);
        assert_eq!(battery.sample(true, 100), None);
        assert_eq!(battery.sample(false, 100), Some(Unplugged));
        assert_eq!(battery.sample(false, 100), None);
        assert_eq!(battery.sample(true, 99), Some(Plugged));
        assert_eq!(battery.sample(true, 100), Some(Full));
    }

    #[test]
    fn plugging_in_at_full_emits_plugged_without_delayed_full() {
        let mut battery = Battery::default();
        assert_eq!(battery.sample(false, 100), None);
        assert_eq!(battery.sample(true, 100), Some(Plugged));
        assert_eq!(battery.sample(true, 100), None);
    }
}
