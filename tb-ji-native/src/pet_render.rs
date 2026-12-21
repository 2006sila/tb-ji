use super::*;

impl Pet {
    pub(super) fn body(&self, clip: Option<usize>, press: Option<press_motion::Pose>) -> RECT {
        let mut size = self.size();
        let anchor = if let Some(index) = clip {
            let action = &self.catalog.actions[index];
            size = (size * u32::from(action.options.scale) + 50) / 100;
            action.anchor(size)
        } else {
            self.catalog.fallback.anchor(size)
        };
        scene::body_rect(
            self.foot,
            size as i32,
            anchor,
            self.clip_mirrored(clip),
            press,
        )
    }

    pub(super) fn paint_body(
        &self,
        body: RECT,
        now: Instant,
        press: Option<press_motion::Pose>,
    ) -> (RECT, proximity::Reaction) {
        let offset = if self.desktop.peek.is_hidden() {
            self.desktop.peek.offset()
        } else {
            self.rest.offset(body, self.work_area)
        };
        let mut body = desktop::offset_rect(body, offset);
        let mut reaction = self.desktop.proximity.reaction();
        if let Some(press) = press {
            reaction.angle += press.angle;
            // Shift the rotation pivot up towards the hand during a swing.
            if self.physics.pose().is_some() {
                reaction.dx -= press.angle.sin() * f64::from(body.bottom - body.top) * 0.68;
            }
        } else if let Some(pose) = self.idle_pose(now) {
            body = idle::pose_rect(body, self.dpi, pose);
            reaction.angle += pose.angle;
        }
        (body, reaction)
    }

    pub(super) fn bubble_rect(&self, body: RECT) -> RECT {
        let settings = &self.store.settings;
        let (width, height) = scene::bubble_size(settings, self.work_area);
        let (x, y) = if settings.speech_follow_pet {
            let Some([dx, dy]) = settings.speech_follow_offset else {
                return scene::bubble_rect(body, self.work_area, width, height, self.dpi);
            };
            (
                self.foot.x.saturating_add(scene::scaled(dx, self.dpi)),
                self.foot.y.saturating_add(scene::scaled(dy, self.dpi)),
            )
        } else {
            (settings.speech_x, settings.speech_y)
        };
        scene::clamp_bubble(x, y, self.work_area, width, height)
    }

    pub(super) fn set_speech_follow(&mut self, enabled: bool) {
        if self.store.settings.speech_follow_pet == enabled {
            return;
        }
        let (x, y) = self.bubble_origin.unwrap_or_else(|| {
            let clip = self
                .displayed
                .as_ref()
                .map_or(Some(self.catalog.idle), |(clip, _)| *clip);
            let rect = self.bubble_rect(self.body(clip, None));
            (rect.left, rect.top)
        });
        let settings = &mut self.store.settings;
        settings.speech_follow_pet = enabled;
        if enabled {
            let dips = 96. / f64::from(self.dpi);
            settings.speech_follow_offset = Some([
                (f64::from(x) - f64::from(self.foot.x)) * dips,
                (f64::from(y) - f64::from(self.foot.y)) * dips,
            ]);
            self.floating_speech.cancel_drag();
        } else {
            (settings.speech_x, settings.speech_y) = (x, y);
            settings.speech_follow_offset = None;
        }
    }

    pub(super) fn redraw(&mut self, now: Instant) -> Result<()> {
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        if let Some(panel) = &self.panel {
            panel.render_preview(self, now);
        }
        let Some((clip, frame)) = &self.displayed else {
            return Ok(());
        };
        let press = self.press_pose();
        let body = self.body(*clip, press);
        let mirror = self.clip_mirrored(*clip);
        let (body, reaction) = self.paint_body(body, now, press);
        let pivot = press.map(|_| self.foot);
        let peeking = self.desktop.peek.is_hidden();
        let clipped = peeking || self.rest.snapped();
        let settings = &self.store.settings;
        let bubble = self
            .bubble
            .as_ref()
            .filter(|b| !peeking && (!self.teaching.showing || b.priority == Priority::Notice))
            .map(|bubble| (self.bubble_rect(body), bubble));
        let auto_place = settings.speech_follow_pet && settings.speech_follow_offset.is_none();
        let decision = self.focus_pending();
        let detached = self.focus_card_detached();
        let painted = if decision || self.drop_count != 0 {
            reaction.raster_about(body, pivot).bounds
        } else {
            body
        };
        let controls = self.controls.overlays(
            body,
            painted,
            self.work_area,
            self.dpi,
            self.controls.hovered
                && !clipped
                && !settings.settings_button_hidden
                && !settings.follow_mouse
                && !settings.click_through,
            decision.then(|| {
                self.focus_event_line
                    .as_deref()
                    .unwrap_or("专注结束，休息一下吧。")
            }),
            self.drop_count,
        )?;
        let decision_rect = controls[1].map(|(rect, _)| rect);
        let recycle = self
            .recycle
            .overlay(painted, self.work_area, self.dpi, decision_rect)?;
        let card = controls[1];
        let overlays = [
            controls[0],
            controls[2],
            recycle,
            if detached { None } else { card },
        ];
        let composed = self.scene.compose_clipped(
            &frame.pixels,
            frame.canvas,
            body,
            mirror,
            bubble.filter(|_| auto_place),
            reaction,
            pivot,
            &overlays,
            if self.drop_count > 0 {
                scene::BodyTint::Drop
            } else {
                match settings.focus_session.state {
                    focus::Phase::Focusing => scene::BodyTint::Focus,
                    focus::Phase::Breaking => scene::BodyTint::Break,
                    _ => scene::BodyTint::None,
                }
            },
            clipped.then_some(self.work_area),
        )?;
        if let Some((rect, bitmap)) = composed {
            bitmap.present(self.hwnd, rect, POINT::default())?;
            if std::mem::take(&mut self.clipped_out) {
                unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            }
        } else if !std::mem::replace(&mut self.clipped_out, true) {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.focus_card
            .show(self.hwnd, if detached { card } else { None }, self.dpi)?;
        if let Some((rect, bubble)) = bubble.filter(|_| !auto_place) {
            self.floating_speech.show(
                self.hwnd,
                bubble,
                rect,
                settings.click_through || settings.speech_follow_pet,
            )?;
        } else {
            self.floating_speech.hide();
        }
        self.bubble_origin = bubble.map(|(rect, _)| (rect.left, rect.top));
        Ok(())
    }
}
