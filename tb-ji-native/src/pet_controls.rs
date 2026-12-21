use std::io;

use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode,
        SetTextColor, ANTIALIASED_QUALITY, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, TRANSPARENT,
    },
};

use crate::{
    focus, scene,
    window::{self, Bitmap},
};

type Overlay<'a> = Option<(RECT, &'a Bitmap)>;
const CARD: [u8; 4] = [69, 39, 48, 255];
const BUTTON: [u8; 4] = [120, 72, 89, 255];
const DROP: [u8; 4] = [127, 75, 84, 255];

#[derive(Default)]
pub(super) struct Controls {
    dpi: u32,
    gear: Option<Bitmap>,
    decision: Option<Bitmap>,
    drop: Option<(u32, Bitmap)>,
    gear_rect: Option<RECT>,
    decision_rect: Option<RECT>,
    pub hovered: bool,
    pub hover_armed: bool,
    pub pressed: Option<u32>,
}

impl Controls {
    fn resize(&mut self, dpi: u32) {
        if self.dpi != dpi {
            self.dpi = dpi;
            self.gear = None;
            self.decision = None;
            self.drop = None;
        }
    }

    pub(super) fn invalidate_decision(&mut self) {
        self.decision = None;
    }

    /// Builds the decision card bitmap unless the cached one already has the
    /// size the current work area and DPI ask for.
    fn build_decision(&mut self, area: RECT, dpi: u32, text: &str) -> io::Result<(i32, i32)> {
        let px = |n| scene::physical(n, dpi);
        let width = px(290).min(area.right - area.left);
        let height = px(82).min(area.bottom - area.top);
        if self
            .decision
            .as_ref()
            .is_none_or(|image| image.width != width || image.height != height)
        {
            let mut image = tile(width, height, CARD)?;
            label(
                &mut image,
                rect(px(8), 0, (width - px(16)).max(1), height / 2),
                text,
                crate::font::DEFAULT_FAMILY,
                px(14),
            )?;
            for (index, (_, text)) in focus::DECISION_ACTIONS.iter().enumerate() {
                let button = decision_button(width, height, dpi, index);
                for y in button.top..button.bottom {
                    let offset = (y * width) as usize;
                    image.pixels_mut()
                        [offset + button.left as usize..offset + button.right as usize]
                        .fill(BUTTON);
                }
                label(
                    &mut image,
                    button,
                    text,
                    crate::font::DEFAULT_FAMILY,
                    px(13),
                )?;
            }
            self.decision = Some(image);
        }
        Ok((width, height))
    }

    pub fn overlays(
        &mut self,
        body: RECT,
        painted: RECT,
        area: RECT,
        dpi: u32,
        gear: bool,
        decision: Option<&str>,
        drop_count: u32,
    ) -> io::Result<[Overlay<'_>; 3]> {
        self.resize(dpi);
        let px = |n| scene::physical(n, dpi);
        self.gear_rect = None;
        self.decision_rect = None;
        let decision = if let Some(text) = decision {
            let (width, height) = self.build_decision(area, dpi, text)?;
            let bounds = scene::bubble_rect(painted, area, width, height, dpi);
            self.decision_rect = Some(bounds);
            Some((bounds, self.decision.as_ref().unwrap()))
        } else {
            None
        };
        let gear = if gear && drop_count == 0 {
            let size = px(30).min((body.right - body.left).min(body.bottom - body.top));
            if size > 0 {
                if self.gear.as_ref().is_none_or(|image| image.width != size) {
                    let mut image = tile(size, size, CARD)?;
                    label(
                        &mut image,
                        rect(0, 0, size, size),
                        "⚙",
                        "Segoe UI Symbol",
                        (size * 2 / 3).max(1),
                    )?;
                    let radius = f64::from(size) / 2.;
                    for (index, pixel) in image.pixels_mut().iter_mut().enumerate() {
                        let x = (index % size as usize) as f64 + 0.5 - radius;
                        let y = (index / size as usize) as f64 + 0.5 - radius;
                        let alpha = (radius + 0.5 - x.hypot(y)).clamp(0., 1.);
                        for channel in pixel {
                            *channel = (f64::from(*channel) * alpha).round() as u8;
                        }
                    }
                    self.gear = Some(image);
                }
                let inset = px(10).min((body.right - body.left - size) / 2);
                let down = px(18).min((body.bottom - body.top - size) / 2);
                let bounds = rect(
                    body.right - size - inset,
                    body.bottom - size - down,
                    size,
                    size,
                );
                self.gear_rect = Some(bounds);
                Some((bounds, self.gear.as_ref().unwrap()))
            } else {
                None
            }
        } else {
            None
        };
        let drop = if drop_count > 0 {
            let width = px(154).min(area.right - area.left);
            let height = px(30).min(area.bottom - area.top);
            if self.drop.as_ref().is_none_or(|(count, image)| {
                *count != drop_count || image.width != width || image.height != height
            }) {
                let mut image = tile(width, height, DROP)?;
                label(
                    &mut image,
                    rect(0, 0, width, height),
                    &format!("松手回收 {drop_count} 项"),
                    crate::font::DEFAULT_FAMILY,
                    px(13),
                )?;
                self.drop = Some((drop_count, image));
            }
            let x = (painted.left + (painted.right - painted.left - width) / 2)
                .clamp(area.left, area.right - width);
            let y = (painted.top + px(8)).clamp(area.top, area.bottom - height);
            Some((rect(x, y, width, height), &self.drop.as_ref().unwrap().1))
        } else {
            self.drop = None;
            None
        };
        Ok([gear, decision, drop])
    }

    /// Focus decision command under `point` on the card, not counting the card
    /// margins around the buttons.
    pub fn decision_hit(&self, point: POINT) -> Option<u32> {
        let bounds = self
            .decision_rect
            .filter(|&bounds| scene::contains(bounds, point))?;
        let local = POINT {
            x: point.x - bounds.left,
            y: point.y - bounds.top,
        };
        focus::DECISION_ACTIONS
            .iter()
            .enumerate()
            .find_map(|(index, &(command, _))| {
                let button = decision_button(
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    self.dpi,
                    index,
                );
                scene::contains(button, local).then_some(command)
            })
    }

    pub fn hit(&self, point: POINT) -> Option<u32> {
        if let Some(command) = self.decision_hit(point) {
            return Some(command);
        }
        self.gear_rect
            .filter(|&bounds| scene::contains(bounds, point))
            .map(|_| window::SETTINGS)
    }
}

fn rect(left: i32, top: i32, width: i32, height: i32) -> RECT {
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

pub(super) fn decision_button(width: i32, height: i32, dpi: u32, index: usize) -> RECT {
    let gap = scene::physical(6, dpi).min(width / 8).min(height / 4);
    let span = width - gap;
    let left = span * index as i32 / 3 + gap;
    let right = span * (index as i32 + 1) / 3;
    rect(left, height / 2, right - left, height - height / 2 - gap)
}

fn tile(width: i32, height: i32, color: [u8; 4]) -> io::Result<Bitmap> {
    let mut image = Bitmap::new(width, height)?;
    image.pixels_mut().fill(color);
    Ok(image)
}

fn label(
    image: &mut Bitmap,
    mut bounds: RECT,
    text: &str,
    family: &str,
    height: i32,
) -> io::Result<()> {
    let text = window::wide(text);
    let mut font = scene::system_font(family);
    font.lfHeight = -height;
    font.lfQuality = ANTIALIASED_QUALITY;
    unsafe {
        let font = CreateFontIndirectW(&font);
        if font.is_null() {
            return Err(io::Error::last_os_error());
        }
        let old = SelectObject(image.dc, font);
        if old.is_null() || old as isize == -1 {
            let error = io::Error::last_os_error();
            DeleteObject(font);
            return Err(error);
        }
        SetBkMode(image.dc, TRANSPARENT as i32);
        SetTextColor(image.dc, 0xffffff);
        DrawTextW(
            image.dc,
            text.as_ptr(),
            -1,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        GdiFlush();
        SelectObject(image.dc, old);
        DeleteObject(font);
    }
    for pixel in image.pixels_mut() {
        pixel[3] = 255;
    }
    Ok(())
}
