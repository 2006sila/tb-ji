use std::time::{Duration, Instant};

const CLICK_GAP: Duration = Duration::from_secs(3);
const DRAG_WINDOW: Duration = Duration::from_secs(10);
const MOOD_DURATION: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mood {
    Normal,
    Happy,
    Shy,
    Angry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zone {
    Head,
    Body,
    Feet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cue {
    Tap(Zone),
    Pet,
    Drag,
}

#[derive(Default)]
pub(super) struct State {
    active_mood: Option<(Mood, Instant)>,
    click_streak: Option<(Instant, u8)>,
    recent_drags: [Option<Instant>; 2],
}

impl State {
    pub(super) fn mood(&self, now: Instant) -> Mood {
        match self.active_mood {
            Some((mood, until)) if now < until => mood,
            _ => Mood::Normal,
        }
    }

    pub(super) fn click(&mut self, now: Instant, streak: bool) -> Option<Mood> {
        let mood = if streak {
            let count = match self.click_streak {
                Some((last, count)) if now.duration_since(last) <= CLICK_GAP => (count + 1).min(5),
                _ => 1,
            };
            self.click_streak = Some((now, count));
            match count {
                1 => Mood::Happy,
                2 | 3 => Mood::Shy,
                4 => Mood::Angry,
                _ => return None,
            }
        } else {
            self.click_streak = None;
            Mood::Happy
        };
        self.set_mood(now, mood);
        Some(mood)
    }

    pub(super) fn drag(&mut self, now: Instant) -> bool {
        let [older, newer] = self.recent_drags;
        if older.is_some_and(|at| now.duration_since(at) <= DRAG_WINDOW) {
            self.recent_drags = [None; 2];
            self.set_mood(now, Mood::Angry);
            true
        } else {
            self.recent_drags = [newer, Some(now)];
            false
        }
    }

    pub(super) fn pet(&mut self, now: Instant) {
        self.click_streak = None;
        self.recent_drags = [None; 2];
        self.set_mood(now, Mood::Happy);
    }

    fn set_mood(&mut self, now: Instant, mood: Mood) {
        self.active_mood = Some((mood, now + MOOD_DURATION));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_streak_uses_inclusive_gap_and_does_not_refresh_anger_after_four() {
        let start = Instant::now();
        let mut state = State::default();
        for (seconds, expected) in [
            (0, Some(Mood::Happy)),
            (3, Some(Mood::Shy)),
            (6, Some(Mood::Shy)),
            (9, Some(Mood::Angry)),
        ] {
            assert_eq!(
                state.click(start + Duration::from_secs(seconds), true),
                expected
            );
        }
        for seconds in 10..54 {
            assert_eq!(
                state.click(start + Duration::from_secs(seconds), true),
                None
            );
        }
        assert_eq!(
            state.mood(start + Duration::from_millis(53_999)),
            Mood::Angry
        );
        let expiry = start + Duration::from_secs(54);
        assert_eq!(state.click(expiry, true), None);
        assert_eq!(state.mood(expiry), Mood::Normal);
        assert_eq!(
            state.click(start + Duration::from_millis(57_001), true),
            Some(Mood::Happy)
        );
    }

    #[test]
    fn every_short_term_mood_expires_at_exactly_forty_five_seconds() {
        let now = Instant::now();
        for (clicks, expected) in [(1, Mood::Happy), (2, Mood::Shy), (4, Mood::Angry)] {
            let mut state = State::default();
            assert_eq!(state.mood(now), Mood::Normal);
            for _ in 0..clicks {
                state.click(now, true);
            }
            assert_eq!(
                state.mood(now + MOOD_DURATION - Duration::from_nanos(1)),
                expected
            );
            assert_eq!(state.mood(now + MOOD_DURATION), Mood::Normal);
        }
        let mut state = State::default();
        state.pet(now);
        assert_eq!(
            state.mood(now + MOOD_DURATION - Duration::from_nanos(1)),
            Mood::Happy
        );
        assert_eq!(state.mood(now + MOOD_DURATION), Mood::Normal);
    }

    #[test]
    fn clicks_without_streak_always_make_happy_and_clear_the_run() {
        let now = Instant::now();
        let mut state = State::default();
        for expected in [Mood::Happy, Mood::Shy, Mood::Shy, Mood::Angry] {
            assert_eq!(state.click(now, true), Some(expected));
        }
        for _ in 0..5 {
            assert_eq!(state.click(now, false), Some(Mood::Happy));
            assert_eq!(state.mood(now), Mood::Happy);
        }
        assert_eq!(state.click(now, true), Some(Mood::Happy));
    }

    #[test]
    fn drags_use_a_rolling_inclusive_window_and_consume_each_triplet() {
        let start = Instant::now();
        let mut state = State::default();
        assert!(!state.drag(start));
        assert!(!state.drag(start + Duration::from_secs(1)));
        let outside_window = start + Duration::from_millis(10_001);
        assert!(!state.drag(outside_window));
        assert_eq!(state.mood(outside_window), Mood::Normal);
        let trigger = start + Duration::from_secs(11);
        assert!(state.drag(trigger));
        assert_eq!(state.mood(trigger), Mood::Angry);
        assert!(!state.drag(trigger + Duration::from_secs(1)));
        assert!(!state.drag(trigger + Duration::from_secs(2)));
        assert!(state.drag(trigger + Duration::from_secs(3)));
    }

    #[test]
    fn pet_makes_happy_and_clears_both_runs() {
        let now = Instant::now();
        let mut state = State::default();
        assert_eq!(state.click(now, true), Some(Mood::Happy));
        assert_eq!(state.click(now, true), Some(Mood::Shy));
        assert!(!state.drag(now));
        assert!(!state.drag(now));
        state.pet(now);
        assert_eq!(state.mood(now), Mood::Happy);
        assert!(!state.drag(now));
        let click_at = now + Duration::from_millis(1);
        assert_eq!(state.click(click_at, true), Some(Mood::Happy));
        assert_eq!(
            state.mood(click_at + Duration::from_millis(44_999)),
            Mood::Happy
        );
        assert_eq!(state.mood(click_at + Duration::from_secs(45)), Mood::Normal);
    }
}
