use std::time::{Duration, Instant};

/// Maximum segments in one random autonomous chain.
pub(super) const MAX_CLIPS: usize = 3;

/// Upper bound of a random autonomous chain's actual playback time. Three
/// typical ten-second clips fit with headroom for frame-timing overhead;
/// longer clips stop the chain before another segment would pass the budget.
pub(super) const MAX_PLAYBACK: Duration = Duration::from_secs(45);

/// Existing directed auto-pairs. A follower may itself be a source, so a
/// chain naturally reaches three clips (`nap -> stretch -> march`) without
/// inventing new adjacencies.
const FOLLOWERS: &[(&str, &str)] = &[
    ("look_around", "nod"),
    ("daydream", "blink_smile"),
    ("nap", "stretch"),
    ("stretch", "march"),
];

pub(super) fn follower(from: &str) -> Option<&'static str> {
    FOLLOWERS
        .iter()
        .find(|(source, _)| *source == from)
        .map(|(_, target)| *target)
}

pub(super) fn follows(from: &str, to: &str) -> bool {
    follower(from) == Some(to)
}

/// The clips of one random autonomous chain that have actually started, plus
/// the playback clock read when the first one started. The clock starts at
/// first-frame presentation rather than at request or decode time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Chain {
    clips: [usize; MAX_CLIPS],
    len: usize,
    started: Option<Instant>,
}

impl Chain {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn first(&self) -> Option<usize> {
        (self.len > 0).then(|| self.clips[0])
    }

    pub(super) fn current(&self) -> Option<usize> {
        (self.len > 0).then(|| self.clips[self.len - 1])
    }

    pub(super) fn contains(&self, clip: usize) -> bool {
        self.clips[..self.len].contains(&clip)
    }

    /// Starts a fresh chain for the first segment.
    pub(super) fn begin(&mut self, clip: usize) {
        self.clips = [clip; MAX_CLIPS];
        self.len = 1;
        self.started = None;
    }

    /// Marks the playback clock when the first segment's first frame is shown.
    pub(super) fn mark_started(&mut self, now: Instant) {
        if self.len > 0 && self.started.is_none() {
            self.started = Some(now);
        }
    }

    /// Appends a segment only while under the segment limit and only if it has
    /// not already played in this chain. Returns whether it was accepted.
    pub(super) fn append(&mut self, clip: usize) -> bool {
        if self.len == 0 {
            self.begin(clip);
            return true;
        }
        if self.len == MAX_CLIPS || self.contains(clip) {
            return false;
        }
        self.clips[self.len] = clip;
        self.len += 1;
        true
    }

    pub(super) fn elapsed(&self, now: Instant) -> Duration {
        self.started
            .map_or(Duration::ZERO, |start| now.saturating_duration_since(start))
    }

    pub(super) fn has_room_for(&self, clip: usize) -> bool {
        self.len < MAX_CLIPS && !self.contains(clip)
    }
}

/// Whether `clip` may still be started at `now` without exceeding the segment
/// limit, replaying a chain member, or passing the total playback budget.
///
/// `duration` is the next clip's speed-scaled media duration when the
/// container declares one. When no duration is available yet, only the
/// playback clock read is used.
pub(super) fn fits(chain: &Chain, now: Instant, clip: usize, duration: Option<Duration>) -> bool {
    if !chain.has_room_for(clip) {
        return false;
    }
    let elapsed = chain.elapsed(now);
    if elapsed >= MAX_PLAYBACK {
        return false;
    }
    duration.is_none_or(|duration| elapsed.saturating_add(duration) <= MAX_PLAYBACK)
}

/// What the clip switch should do with the plan locked in at predecode time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Switch to this clip using the predecoded frame when it has arrived.
    Use(usize),
    /// The plan is no longer usable; ask the live state again.
    Recompute,
    /// The automatic chain reached its playback budget; return to idle.
    Stop,
}

/// Resolves a predecode plan against the state at the switch boundary.
///
/// The time-dependent selection itself is never repeated here, so a clock edge
/// between predecode and the switch cannot flip the successor. Only explicit
/// invalidations change the plan: a disabled target is recomputed, a random
/// chain continuation yields when its conditions no longer hold, and a
/// continuation that would exceed the playback budget stops at idle.
pub(super) fn settle(
    planned: Option<usize>,
    idle: usize,
    usable: bool,
    auto_step: bool,
    chain_go: bool,
    fits: bool,
) -> Decision {
    let Some(planned) = planned else {
        return Decision::Recompute;
    };
    if planned != idle && !usable {
        return Decision::Recompute;
    }
    if auto_step {
        if !chain_go {
            return Decision::Recompute;
        }
        if !fits {
            return Decision::Stop;
        }
    }
    Decision::Use(planned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_directed_pairs_chain_up_to_three_segments() {
        assert_eq!(follower("look_around"), Some("nod"));
        assert_eq!(follower("daydream"), Some("blink_smile"));
        assert_eq!(follower("nap"), Some("stretch"));
        assert_eq!(follower("stretch"), Some("march"));
        assert!(follows("nap", "stretch"));
        assert!(follows("stretch", "march"));
        assert!(!follows("march", "nap"));
        assert!(!follows("nod", "look_around"));
        assert_eq!(follower("march"), None);
        assert_eq!(follower("nod"), None);
    }

    #[test]
    fn chain_rejects_a_fourth_segment_and_any_replay() {
        let now = Instant::now();
        let mut chain = Chain::default();
        chain.begin(1);
        chain.mark_started(now);
        assert!(chain.append(2));
        assert!(chain.append(3));
        assert!(!chain.has_room_for(4));
        assert!(!chain.append(4));
        assert!(!fits(&chain, now, 4, Some(Duration::ZERO)));

        let mut replay = Chain::default();
        replay.begin(1);
        replay.mark_started(now);
        assert!(!replay.has_room_for(1));
        assert!(!replay.append(1));
        assert!(!fits(&replay, now, 1, Some(Duration::ZERO)));

        assert_eq!(chain.first(), Some(1));
        assert_eq!(chain.current(), Some(3));
        assert!(chain.contains(2));
        chain.clear();
        assert!(chain.is_empty());
        assert_eq!(chain.current(), None);
    }

    #[test]
    fn playback_budget_uses_the_available_playback_clock_and_media_duration() {
        let now = Instant::now();
        let mut chain = Chain::default();
        chain.begin(1);
        chain.mark_started(now);
        let clip = 2;

        // Without a declared duration only the playback clock applies.
        assert!(fits(
            &chain,
            now + MAX_PLAYBACK - Duration::from_millis(1),
            clip,
            None
        ));
        assert!(!fits(&chain, now + MAX_PLAYBACK, clip, None));

        // With a declared duration the scaled clip must fit in what remains.
        let earlier = MAX_PLAYBACK - Duration::from_secs(10);
        assert!(fits(
            &chain,
            now + earlier,
            clip,
            Some(Duration::from_secs(10))
        ));
        assert!(!fits(
            &chain,
            now + earlier,
            clip,
            Some(Duration::from_millis(10_001))
        ));
        assert!(!fits(
            &chain,
            now + MAX_PLAYBACK,
            clip,
            Some(Duration::ZERO)
        ));
        // Zero elapsed still fits the exact boundary.
        assert!(fits(&chain, now, clip, Some(MAX_PLAYBACK)));
    }

    #[test]
    fn settle_keeps_the_locked_choice_and_only_recomputes_or_stops_on_invalidation() {
        let idle = 0;
        assert_eq!(
            settle(None, idle, false, false, false, false),
            Decision::Recompute
        );
        assert_eq!(
            settle(Some(idle), idle, true, false, false, false),
            Decision::Use(idle)
        );
        // Explicit successors do not depend on the random chain conditions.
        assert_eq!(
            settle(Some(4), idle, true, false, false, false),
            Decision::Use(4)
        );
        // A target disabled while its first frame decoded is skipped.
        assert_eq!(
            settle(Some(4), idle, false, false, true, true),
            Decision::Recompute
        );
        // Random chain continuation is frozen once it fits at switch time.
        assert_eq!(
            settle(Some(4), idle, true, true, true, true),
            Decision::Use(4)
        );
        // Sleep, wander, manual playback or a disabled setting wins.
        assert_eq!(
            settle(Some(4), idle, true, true, false, true),
            Decision::Recompute
        );
        // Exceeding the total playback budget returns to idle instead.
        assert_eq!(
            settle(Some(4), idle, true, true, true, false),
            Decision::Stop
        );
    }
}
