use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use windows_sys::Win32::Graphics::Gdi::{AlphaBlend, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};

use super::*;
use crate::{
    motion::Catalog,
    scene::{self, Bubble, Scene},
    video::{self, Frame},
};

#[derive(Default)]
pub(super) struct Preview {
    scene: Scene,
    bounds: RECT,
    bubble: Option<Bubble>,
    still: Option<(Option<usize>, Frame)>,
    next: Option<Instant>,
    ready: bool,
    failed: bool,
}

impl Preview {
    pub(super) fn invalidate_style(&mut self) {
        self.bubble = None;
        self.next = None;
        self.failed = false;
    }

    pub(super) fn invalidate_assets(&mut self) {
        self.still = None;
        self.invalidate_style();
    }

    pub(super) fn frame_changed(&mut self) {
        self.next = None;
        self.failed = false;
    }

    pub(super) fn update(&mut self, view: HWND, dpi: u32, pet: &crate::Pet, now: Instant) {
        if self.failed {
            return;
        }
        if let Err(error) = self.render(view, dpi, pet, now) {
            self.failed = true;
            self.ready = false;
            unsafe { InvalidateRect(view, ptr::null(), 0) };
            eprintln!("设置预览：{error}");
        }
    }

    fn render(
        &mut self,
        view: HWND,
        dpi: u32,
        pet: &crate::Pet,
        now: Instant,
    ) -> crate::Result<()> {
        if pet.visible && self.ready && self.next.is_some_and(|next| now < next) {
            return Ok(());
        }
        let settings = &pet.store.settings;
        let (clip, frame) = match &pet.displayed {
            Some(frame) => frame,
            None if pet.visible => return Ok(()),
            None => {
                if self.still.is_none() {
                    self.still = Some(still(settings, &pet.catalog)?);
                }
                self.still.as_ref().unwrap()
            }
        };
        self.next = Some(now + Duration::from_millis(66));
        let mut area = RECT::default();
        unsafe { GetClientRect(view, &mut area) };
        let size = (f64::from(physical(104, dpi)) * settings.scale / 0.72).round() as u32;
        let source = clip.map_or(&pet.catalog.fallback, |id| &pet.catalog.actions[id].source);
        let anchor = source.anchor(size);
        let mirror = pet.mirrored();
        let anchor_x = if mirror {
            size as i32 - anchor.x
        } else {
            anchor.x
        };
        let foot = POINT {
            x: (area.right - size as i32) / 2 + anchor_x,
            y: area.bottom - physical(36, dpi),
        };
        let press = pet.press_pose();
        let body = scene::body_rect(foot, size as i32, anchor, mirror, press);
        let (body, angle) = if let Some(pose) = press {
            (body, pose.angle)
        } else if let Some(pose) = pet.idle_pose(now) {
            (crate::idle::pose_rect(body, dpi, pose), pose.angle)
        } else {
            (body, 0.)
        };
        let reaction = crate::proximity::Reaction { dx: 0., angle };
        if self.bubble.is_none() {
            self.bubble = Some(Bubble::new(
                Cow::Borrowed("我在。"),
                now,
                crate::speech::Priority::Ambient,
                dpi,
                settings,
                pet.media.background.as_ref(),
                pet.bubble_font(),
                area,
            )?);
        }
        let bubble = self
            .bubble
            .as_ref()
            .map(|bubble| (bubble.rect(body, area), bubble));
        let (bounds, _) = self.scene.compose(
            &frame.pixels,
            frame.canvas,
            body,
            mirror,
            bubble,
            reaction,
            press.map(|_| foot),
            &[],
            scene::BodyTint::None,
        )?;
        self.bounds = bounds;
        self.ready = true;
        unsafe { InvalidateRect(view, ptr::null(), 0) };
        Ok(())
    }

    pub(super) fn paint(&self, draw: &DRAWITEMSTRUCT) {
        fill(draw.hDC, &draw.rcItem, PREVIEW_BG);
        if self.ready {
            let bitmap = self.scene.bitmap.as_ref().unwrap();
            let (width, height) = (
                self.bounds.right - self.bounds.left,
                self.bounds.bottom - self.bounds.top,
            );
            unsafe {
                AlphaBlend(
                    draw.hDC,
                    self.bounds.left,
                    self.bounds.top,
                    width,
                    height,
                    bitmap.dc,
                    0,
                    0,
                    width,
                    height,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    },
                );
            }
        }
    }
}

fn still(settings: &Settings, catalog: &Catalog) -> crate::Result<(Option<usize>, Frame)> {
    if let Some(path) = &settings.avatar_path {
        let (frame, _) = crate::images::Avatar::open(
            path,
            settings.avatar_import_mode == AvatarMode::Direct,
            192,
        )?;
        Ok((None, frame))
    } else {
        Ok((None, video::preview_frame(&catalog.fallback, 192)?))
    }
}
