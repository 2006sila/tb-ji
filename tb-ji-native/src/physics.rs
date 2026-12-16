//! Drag samples are in screen pixels. Integrate in seconds, independent of video speed.
use crate::{press_motion::Pose, work_edge::Edge, Pet, Result};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{POINT, RECT};

const FRAME: Duration = Duration::from_millis(16);
const IMPACT_GAP: Duration = Duration::from_millis(450);

pub(super) struct Samples {
    last: Instant,
    point: POINT,
    velocity: [f64; 2],
}
impl Samples {
    pub(super) fn new(last: Instant, point: POINT) -> Self {
        Self {
            last,
            point,
            velocity: [0.; 2],
        }
    }
    pub(super) fn update(&mut self, now: Instant, p: POINT) {
        let delta = [p.x - self.point.x, p.y - self.point.y];
        if delta == [0, 0] {
            return;
        }
        // A long hold should age out old velocity without diluting the next flick.
        let dt = now.duration_since(self.last).as_secs_f64();
        let retain = (-dt / 0.035).exp();
        let gain = (1. - retain) / dt.clamp(0.001, 0.080);
        for (v, d) in self.velocity.iter_mut().zip(delta) {
            *v = *v * retain + f64::from(d) * gain;
        }
        self.point = p;
        self.last = now;
    }
    fn launch(&self, now: Instant, unit: f64) -> Option<[f64; 2]> {
        let decay = (-now.duration_since(self.last).as_secs_f64() / 0.045).exp();
        let speed = self.velocity[0].hypot(self.velocity[1]) * decay;
        if speed < 650. * unit {
            return None;
        }
        let factor = decay * (2600. * unit / speed).min(1.);
        Some(self.velocity.map(|v| v * factor))
    }
}

struct Flight {
    origin: Edge,
    pos: [f64; 2],
    velocity: [f64; 2],
    unit: f64,
    played: bool,
}
#[derive(Default)]
struct Contact {
    speed: f64,
    horizontal: bool,
    stopped: bool,
}
impl Flight {
    fn step(
        &mut self,
        dt: f64,
        foot: POINT,
        body: RECT,
        area: RECT,
        gravity: bool,
        bounce: bool,
    ) -> Contact {
        // Either edge can hold an oversized body. Integrate between those
        // alignments so a throw starts from the actual snapped position.
        let limits = [
            (
                foot.x + area.left - body.left,
                foot.x + area.right - body.right,
            ),
            (
                foot.y + area.top - body.top,
                foot.y + area.bottom - body.bottom,
            ),
        ]
        .map(|(start, end)| (f64::from(start.min(end)), f64::from(start.max(end))));
        let mut contact = Contact::default();
        let mut remaining = dt;
        while remaining > 0. {
            let h = remaining.min(1. / 120.);
            remaining -= h;
            if gravity {
                self.velocity[1] += 2600. * self.unit * h;
            }
            let resistance = if !gravity {
                4.2
            } else if self.pos[1] >= limits[1].1 {
                8.
            } else {
                1.25
            };
            self.velocity[0] *= (-resistance * h).exp();
            if !gravity {
                self.velocity[1] *= (-resistance * h).exp();
            }
            for (axis, (lo, hi)) in limits.into_iter().enumerate() {
                let p = &mut self.pos[axis];
                let v = &mut self.velocity[axis];
                *p += *v * h;
                let collided = (*p <= lo && *v < 0.) || (*p >= hi && *v > 0.);
                *p = p.clamp(lo, hi);
                if collided {
                    let speed = v.abs() / self.unit;
                    if speed > contact.speed {
                        contact.speed = speed;
                        contact.horizontal = axis == 0;
                    }
                    *v = if bounce && hi > lo && speed > 135. {
                        -*v * 0.43
                    } else {
                        0.
                    };
                }
            }
        }
        contact.stopped = self.velocity[0].hypot(self.velocity[1]) < 32. * self.unit
            && (!gravity || self.pos[1] >= limits[1].1);
        contact
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) next: Option<Instant>,
    last: Option<Instant>,
    flight: Option<Flight>,
    angle: f64,
    spin: f64,
    impact: Option<(Instant, bool, f64)>,
    last_hit: Option<Instant>,
    pose: Option<Pose>,
}
impl State {
    pub(super) fn flying(&self) -> bool {
        self.flight.is_some()
    }
    pub(super) fn pose(&self) -> Option<Pose> {
        self.pose
    }
    pub(super) fn catch(&mut self) -> Option<Edge> {
        let origin = self.flight.take().map(|f| f.origin);
        *self = Self {
            last_hit: self.last_hit,
            ..Self::default()
        };
        origin
    }
    fn wake(&mut self, now: Instant) {
        self.last.get_or_insert(now);
        self.next.get_or_insert(now + FRAME);
    }
    pub(super) fn swing(&mut self, dx: i32, size: u32, now: Instant) {
        if dx == 0 {
            return;
        }
        self.spin = (self.spin + f64::from(dx) * 10. / f64::from(size)).clamp(-4., 4.);
        self.wake(now);
    }
    pub(super) fn launch(
        &mut self,
        samples: &Samples,
        now: Instant,
        foot: POINT,
        dpi: u32,
        origin: Edge,
    ) -> bool {
        let unit = f64::from(dpi) / 96.;
        let Some(velocity) = samples.launch(now, unit) else {
            return false;
        };
        self.flight = Some(Flight {
            origin,
            pos: [foot.x.into(), foot.y.into()],
            velocity,
            unit,
            played: false,
        });
        self.last = Some(now);
        self.wake(now);
        true
    }
    fn hit(&mut self, now: Instant, c: &Contact) -> bool {
        if c.speed < 460.
            || self
                .last_hit
                .is_some_and(|t| now.duration_since(t) < IMPACT_GAP)
        {
            return false;
        }
        self.last_hit = Some(now);
        self.impact = Some((now, c.horizontal, (c.speed / 1600.).min(1.)));
        true
    }
    fn animate(&mut self, now: Instant, dt: f64) {
        // Exact underdamped spring, returning to rest even if the event loop stalls.
        let (s, c) = (17. * dt).sin_cos();
        let decay = (-10. * dt).exp();
        let a = self.angle;
        let b = (self.spin + 10. * a) / 17.;
        self.angle = (decay * (a * c + b * s)).clamp(-0.16, 0.16);
        self.spin = decay * 17. * (b * c - a * s) - 10. * self.angle;
        if self.angle.abs() < 0.001 && self.spin.abs() < 0.015 {
            self.angle = 0.;
            self.spin = 0.;
        }
        let mut pose = Pose {
            angle: self.angle,
            ..Pose::default()
        };
        if let Some((at, side, strength)) = self.impact {
            let t = now.duration_since(at).as_secs_f64();
            if t >= 0.28 {
                self.impact = None;
            } else {
                let squash = 0.15 * strength * (-13. * t).exp() * (32. * t).cos();
                let (short, long) = (1. - squash, 1. + 0.48 * squash);
                (pose.scale_x, pose.scale_y) = if side { (short, long) } else { (long, short) };
            }
        }
        let moving = self.angle != 0. || self.spin != 0. || self.impact.is_some();
        self.pose = moving.then_some(pose);
        let running = moving || self.flying();
        self.last = running.then_some(now);
        self.next = running.then_some(now + FRAME);
    }
}

impl Pet {
    pub(super) fn settle_throw(&mut self) -> Result<()> {
        if let Some(origin) = self.physics.catch() {
            self.finish_drag(origin)?;
        }
        Ok(())
    }
    pub(super) fn physics_tick(&mut self, now: Instant) -> Result<()> {
        if !self.physics.next.is_some_and(|t| now >= t) {
            return Ok(());
        }
        let dt = now
            .duration_since(self.physics.last.unwrap())
            .as_secs_f64()
            .min(0.1);
        if self.physics.flying() {
            if self.focus_pending()
                || self.recycle.pending()
                || self.drop_count != 0
                || self.rest.sleeping()
            {
                return self.settle_throw();
            }
            let body = self.body(self.displayed.as_ref().unwrap().0, None);
            let settings = &self.store.settings;
            let f = self.physics.flight.as_mut().unwrap();
            let contact = f.step(
                dt,
                self.foot,
                body,
                self.work_area,
                settings.throw_gravity,
                settings.throw_bounce,
            );
            let foot = POINT {
                x: f.pos[0].round() as i32,
                y: f.pos[1].round() as i32,
            };
            let feedback = settings.impact_feedback && self.physics.hit(now, &contact);
            self.move_to(foot)?;
            if feedback && !self.physics.flight.as_ref().unwrap().played && self.play_impact()? {
                self.physics.flight.as_mut().unwrap().played = true;
            }
            if contact.stopped {
                let origin = self.physics.flight.take().unwrap().origin;
                self.finish_drag(origin)?;
                self.wake_idle(now);
            }
        }
        self.physics.animate(now, dt);
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AREA: RECT = RECT {
        left: -1000,
        top: 0,
        right: 0,
        bottom: 800,
    };
    const FOOT: POINT = POINT { x: -500, y: 300 };
    const BODY: RECT = RECT {
        left: -600,
        top: 110,
        right: -400,
        bottom: 310,
    };
    fn flight(v: [f64; 2]) -> Flight {
        Flight {
            origin: Edge::Bottom,
            pos: [-500., 300.],
            velocity: v,
            unit: 1.,
            played: false,
        }
    }
    #[test]
    fn only_a_recent_fling_launches_and_regrabbing_clears_motion() {
        let start = Instant::now();
        let mut s = Samples::new(start, FOOT);
        let now = start + Duration::from_millis(60);
        s.update(now, POINT { x: -490, y: 300 });
        assert!(s.launch(now, 1.).is_none());
        let now = now + FRAME;
        s.update(now, POINT { x: -360, y: 320 });
        assert!(s.launch(now + Duration::from_millis(200), 1.).is_none());
        let mut state = State::default();
        assert!(state.launch(&s, now, FOOT, 144, Edge::Right));
        assert_eq!(state.catch(), Some(Edge::Right));
        assert!(!state.flying());
        assert_eq!(state.next, None);
    }
    #[test]
    fn long_hold_preserves_a_flick_but_not_a_small_adjustment() {
        let start = Instant::now();
        let now = start + Duration::from_secs(2);
        let mut samples = Samples::new(start, FOOT);
        samples.update(now, POINT { x: -480, y: 300 });
        assert!(samples.launch(now, 1.).is_none());
        let mut samples = Samples::new(start, FOOT);
        samples.update(now, POINT { x: -390, y: 300 });
        assert!(samples.launch(now, 1.5).unwrap()[0] > 0.);
        assert!(samples
            .launch(now + Duration::from_millis(200), 1.5)
            .is_none());
    }

    #[test]
    fn gravity_bounces_then_rests_without_repeated_floor_hits() {
        let mut f = flight([800., -300.]);
        let mut bounced = false;
        for _ in 0..240 {
            let c = f.step(0.016, FOOT, BODY, AREA, true, true);
            bounced |= c.speed > 460. && !c.horizontal && f.velocity[1] < 0.;
            assert!((-900. ..=-100.).contains(&f.pos[0]) && (190. ..=790.).contains(&f.pos[1]));
            if c.stopped {
                assert!(bounced);
                assert_eq!(f.pos[1], 790.);
                return;
            }
        }
        panic!("flight never settled");
    }
    #[test]
    fn wall_reflects_only_when_enabled_and_no_gravity_preserves_height() {
        for bounce in [true, false] {
            let mut f = flight([2600., 0.]);
            let mut hit = false;
            for _ in 0..100 {
                let c = f.step(0.016, FOOT, BODY, AREA, false, bounce);
                hit |= c.horizontal;
                if c.stopped {
                    break;
                }
            }
            assert!(hit);
            assert_eq!(f.pos[1], 300.);
            assert_eq!(f.pos[0] < -100., bounce);
        }
    }
    #[test]
    fn oversized_body_can_be_thrown_from_its_right_edge() {
        let body = RECT {
            left: -1300,
            right: AREA.right,
            ..BODY
        };
        let mut f = flight([800., 0.]);
        let contact = f.step(0.016, FOOT, body, AREA, false, false);
        assert!(f.pos[0] > -500. && f.pos[0] < -480.);
        assert_eq!(contact.speed, 0.);
    }

    #[test]
    fn light_taps_and_rapid_contacts_do_not_restart_the_squash() {
        let mut s = State::default();
        let now = Instant::now();
        let mut c = Contact {
            speed: 120.,
            ..Default::default()
        };
        assert!(!s.hit(now, &c));
        c.speed = 1200.;
        assert!(s.hit(now, &c));
        s.animate(now, 0.016);
        assert!(s.pose().unwrap().scale_y < 1.);
        assert!(!s.hit(now + FRAME, &c));
        s.animate(now + Duration::from_millis(300), 0.016);
        assert!(s.pose().is_none());
        assert!(s.hit(now + IMPACT_GAP, &c));
    }
    #[test]
    fn drag_swing_reverses_and_goes_idle() {
        let mut s = State::default();
        let start = Instant::now();
        s.swing(120, 400, start);
        let mut reversed = false;
        for i in 1..=60 {
            s.animate(start + FRAME * i, 0.016);
            if i == 1 {
                assert!(s.angle > 0.);
            }
            reversed |= s.angle < 0.;
        }
        assert!(reversed);
        assert!(s.pose().is_none() && s.next.is_none());
    }
}
