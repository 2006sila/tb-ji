use crate::{
    emotion::{self, Cue, Mood, Zone},
    emotion_lines, sample, speech_lines, stroke, Pet, Priority, Result,
};
use std::{
    borrow::Cow,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::POINT;

#[derive(Default)]
pub(super) struct Interaction {
    pub state: emotion::State,
    pub stroke: stroke::Stroke,
    pub pending_drag: Option<Instant>,
    pets: Option<(Instant, u32)>,
}

fn tap_action(mood: Mood, zone: Zone) -> &'static str {
    match (mood, zone) {
        (Mood::Angry, _) => "pout",
        (Mood::Shy, _) => "shy",
        (_, Zone::Feet) => "star_jump",
        (_, Zone::Body) => "knock",
        (_, Zone::Head) => "happy_jump",
    }
}

impl Pet {
    pub(super) fn reset_emotion(&mut self) {
        self.feelings = Interaction::default();
    }

    // Invert the same rotation, squash and desktop offsets used by the compositor.
    fn character_point(&self, point: POINT, now: Instant) -> Option<(i32, i32)> {
        let (clip, _) = self.displayed.as_ref()?;
        let press = self.press_pose();
        let (body, reaction) = self.paint_body(self.body(*clip, press), now, press);
        let (x, y) = reaction
            .raster_about(body, press.map(|_| self.foot))
            .row(point.x, point.y);
        let x = (1000. * x / f64::from(body.right - body.left)).floor() as i32;
        let y = (1000. * y / f64::from(body.bottom - body.top)).floor() as i32;
        ((0..1000).contains(&x) && (0..1000).contains(&y)).then_some((x, y))
    }

    fn can_feel(&self) -> bool {
        self.store.settings.emotion_enabled
            && self.can_play_action()
            && !self.rest.sleeping()
            && !self.sleep_video_on_screen()
            && !self.focus_pending()
            && !self.recycle.pending()
            && self.drop_count == 0
            && !self.store.settings.click_through
    }

    pub(super) fn click_feedback(&mut self, now: Instant, point: POINT) -> Result<()> {
        self.companion.interact(now);
        self.teaching.interact(now);
        self.tutorial_step(1);
        self.record_interaction(crate::companion::Interaction::Click, now);
        if self
            .interaction_event(crate::interaction_events::Trigger::Click, now)?
            .handled()
        {
            return Ok(());
        }
        let settings = &self.store.settings;
        let custom = !settings.press_squash_lines.is_empty() || !settings.click_actions.is_empty();
        let previous = self
            .bubble
            .as_ref()
            .filter(|b| b.priority == Priority::Click && now < b.timer)
            .map(|b| b.text.as_ref());
        let mut preferred = None;
        let mut reply = None;
        let mut combo = false;
        if self.can_feel() && (settings.emotion_clicks || settings.emotion_zones) {
            let zone = if settings.emotion_zones {
                self.character_point(point, now)
                    .map_or(Zone::Body, |(_, y)| stroke::zone(y))
            } else {
                Zone::Body
            };
            let mood = self.feelings.state.click(now, settings.emotion_clicks);
            if mood.is_none() && !custom {
                return Ok(());
            }
            if let Some(mood) = mood {
                combo = mood == Mood::Shy;
                preferred = Some(if !settings.emotion_zones && mood == Mood::Happy {
                    "happy_jump"
                } else {
                    tap_action(mood, zone)
                });
                if settings.emotion_lines && !custom {
                    let tone = if !settings.emotion_zones && mood == Mood::Happy {
                        Mood::Normal
                    } else {
                        mood
                    };
                    let roll = sample().0;
                    let mut text = emotion_lines::line(tone, Cue::Tap(zone), roll);
                    if previous == Some(text) {
                        text = emotion_lines::line(tone, Cue::Tap(zone), (roll + 0.5).fract());
                    }
                    reply = Some(Cow::Borrowed(text));
                }
            }
        }
        let line = reply.unwrap_or_else(|| {
            speech_lines::click_reply(&settings.press_squash_lines, previous, sample().0)
        });
        if combo {
            self.mastered(crate::hints::Skill::Combo);
            self.offer_hint(crate::hints::Skill::Combo);
        }
        let spoken = self.can_say(now, Priority::Click).then_some(line.as_ref());
        if !self.play_click_action(spoken, preferred)? && !self.sleep_video_on_screen() {
            self.start_press(now);
        }
        self.say(line, now, Priority::Click)
    }

    pub(super) fn stroke_move(&mut self, packed: isize) -> Result<()> {
        if !self.can_feel() || self.controls.pressed.is_some() || !self.reaction_ready() {
            self.feelings.stroke.clear();
            return Ok(());
        }
        let now = Instant::now();
        let point = self.mouse_point(packed)?;
        let Some((x, y)) = self
            .character_point(point, now)
            .filter(|_| self.controls.hit(point).is_none())
        else {
            self.feelings.stroke.clear();
            return Ok(());
        };
        if !self.feelings.stroke.sample(now, x, y) {
            return Ok(());
        }
        self.feelings.state.pet(now);
        self.teaching.interact(now);
        self.tutorial_step(2);
        self.record_interaction(crate::companion::Interaction::Pet, now);
        self.mastered(crate::hints::Skill::Stroke);
        self.feelings.pending_drag = None;
        self.companion.interact(now);
        self.wake_idle(now);
        self.controls.hover_armed = false;
        if self
            .interaction_event(crate::interaction_events::Trigger::Stroke, now)?
            .handled()
        {
            return Ok(());
        }
        if !self.play_click_action(None, Some("happy_jump"))? {
            self.start_press(now);
        }
        if self.store.settings.emotion_lines {
            let line = if self.store.settings.richer_lines && self.store.settings.speech_enabled {
                let count = self
                    .feelings
                    .pets
                    .filter(|(at, _)| now.duration_since(*at) <= Duration::from_secs(30))
                    .map_or(1, |(_, n)| n + 1);
                self.feelings.pets = Some((now, count));
                crate::scene_lines::pet_streak(count)
            } else {
                emotion_lines::line(Mood::Happy, Cue::Pet, sample().0)
            };
            self.say(line, now, Priority::Click)?;
        }
        Ok(())
    }

    pub(super) fn note_drag(&mut self, now: Instant) -> Result<bool> {
        if !self.can_feel() || !self.store.settings.emotion_drag || !self.feelings.state.drag(now) {
            return Ok(false);
        }
        self.feelings.pending_drag = Some(now + Duration::from_secs(6));
        if self.store.settings.emotion_lines {
            self.say(
                emotion_lines::line(Mood::Angry, Cue::Drag, sample().0),
                now,
                Priority::Drag,
            )?;
        }
        Ok(true)
    }

    pub(super) fn finish_drag_reaction(&mut self, now: Instant) -> Result<()> {
        let Some(until) = self.feelings.pending_drag else {
            return Ok(());
        };
        if now >= until || !self.can_feel() || self.desktop.peek.is_hidden() {
            self.feelings.pending_drag = None;
        } else if self.reaction_ready() {
            self.feelings.pending_drag = None;
            if !self.play_click_action(None, Some("pout"))? {
                self.start_press(now);
            }
        }
        Ok(())
    }
}
