use std::{borrow::Cow, io};

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode,
        SetTextColor, ANTIALIASED_QUALITY, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_NOPREFIX,
        DT_WORDBREAK, LOGFONTW, TRANSPARENT,
    },
};

use crate::window::{self, Bitmap};

pub fn physical(dips: i32, dpi: u32) -> i32 {
    (dips * dpi as i32 + 48) / 96
}

pub(super) fn scaled(dips: f64, dpi: u32) -> i32 {
    (dips * f64::from(dpi) / 96.).round() as i32
}

pub fn body_rect(
    foot: POINT,
    size: i32,
    anchor: POINT,
    mirror: bool,
    press: Option<crate::press_motion::Pose>,
) -> RECT {
    let (width_factor, height_factor) = press.map_or((1., 1.), |pose| (pose.scale_x, pose.scale_y));
    let width = (f64::from(size) * width_factor).round() as i32;
    let height = (f64::from(size) * height_factor).round() as i32;
    let anchor_x = if mirror { size - anchor.x } else { anchor.x };
    let left = foot.x - (anchor_x * width + size / 2) / size;
    let top = foot.y - (anchor.y * height + size / 2) / size;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

pub fn contains(rect: RECT, point: POINT) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

pub fn constrain_foot(foot: POINT, body: RECT, area: RECT) -> POINT {
    fn offset(start: i32, end: i32, low: i32, high: i32) -> i32 {
        let max_start = (high - (end - start)).max(low);
        start.clamp(low, max_start) - start
    }
    POINT {
        x: foot.x + offset(body.left, body.right, area.left, area.right),
        y: foot.y + offset(body.top, body.bottom, area.top, area.bottom),
    }
}

pub(super) fn system_font(family: &str) -> LOGFONTW {
    let mut font = LOGFONTW {
        lfWeight: 400,
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    let capacity = font.lfFaceName.len() - 1;
    for (slot, unit) in font.lfFaceName[..capacity]
        .iter_mut()
        .zip(family.encode_utf16())
    {
        *slot = unit;
    }
    font
}

fn text_bounds(width: i32, height: i32, dx: i32, dy: i32, dpi: u32) -> RECT {
    let x = (physical(13, dpi) + dx).max(0).min(width / 2);
    let y = (physical(10, dpi) + dy).max(0).min(height / 2);
    RECT {
        left: x,
        top: y,
        right: width - x,
        bottom: height - y,
    }
}

pub struct Bubble {
    sprite: Bitmap,
    pub timer: std::time::Instant,
    pub priority: crate::speech::Priority,
    pub text: Cow<'static, str>,
}

impl Bubble {
    pub fn new(
        text: Cow<'static, str>,
        timer: std::time::Instant,
        priority: crate::speech::Priority,
        dpi: u32,
        settings: &crate::config::Settings,
        background_image: Option<&image::RgbaImage>,
        mut font: LOGFONTW,
        area: RECT,
    ) -> io::Result<Self> {
        let (width, height) = bubble_size(settings, area);
        let mut sprite = Bitmap::new(width, height)?;
        sprite.pixels_mut().fill([0; 4]);
        font.lfHeight = -physical(13, dpi);
        font.lfQuality = ANTIALIASED_QUALITY;
        // Keep the original text as the action binding key, including on redraw.
        let text_wide = window::wide(&crate::speech_lines::expand(&text, settings));
        let dx = scaled(settings.speech_text_x, dpi);
        let dy = scaled(settings.speech_text_y, dpi);
        unsafe {
            let font = CreateFontIndirectW(&font);
            if font.is_null() {
                return Err(io::Error::last_os_error());
            }
            let previous = SelectObject(sprite.dc, font);
            if previous.is_null() || previous as isize == -1 {
                DeleteObject(font);
                return Err(io::Error::last_os_error());
            }
            SetBkMode(sprite.dc, TRANSPARENT as i32);
            SetTextColor(sprite.dc, 0xffffff);
            let mut bounds = text_bounds(width, height, dx, dy, dpi);
            DrawTextW(
                sprite.dc,
                text_wide.as_ptr(),
                -1,
                &mut bounds,
                DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            GdiFlush();
            SelectObject(sprite.dc, previous);
            DeleteObject(font);
        }
        let radius = physical(8, dpi);
        let alpha = (settings.speech_opacity * 255.).round() as u16;
        let text_color = crate::speech_lines::rgb(&settings.speech_text_color).unwrap();
        let channel = |color: u16| ((color * alpha + 127) / 255) as u8;
        let image = background_image.map(|image| {
            let w = image.width();
            let h = image.height();
            let width = width as u32;
            let height = height as u32;
            let crop_w = w.min((h * width / height).max(1));
            let crop_h = h.min((w * height / width).max(1));
            (image, w, h, crop_w, crop_h)
        });
        let background = crate::speech_lines::rgb(&settings.speech_background).unwrap();
        let opaque_background = [
            background as u8,
            (background >> 8) as u8,
            (background >> 16) as u8,
            255,
        ];
        for (y, row) in sprite
            .pixels_mut()
            .chunks_exact_mut(width as usize)
            .enumerate()
        {
            for (x, pixel) in row.iter_mut().enumerate() {
                let dx = (radius - (x as i32).min(width - 1 - x as i32)).max(0);
                let dy = (radius - (y as i32).min(height - 1 - y as i32)).max(0);
                if dx * dx + dy * dy > radius * radius {
                    *pixel = [0; 4];
                } else {
                    let base = if let Some((image, w, h, crop_w, crop_h)) = image {
                        let [r, g, b, a] = image
                            .get_pixel(
                                (w - crop_w) / 2 + x as u32 * crop_w / width as u32,
                                (h - crop_h) / 2 + y as u32 * crop_h / height as u32,
                            )
                            .0;
                        let premul = |color| ((u16::from(color) * u16::from(a) + 127) / 255) as u8;
                        over([premul(b), premul(g), premul(r), a], opaque_background)
                    } else {
                        opaque_background
                    };
                    let [b, g, r, _] = over(premultiplied(text_color, pixel[1]), base);
                    *pixel = [
                        channel(b.into()),
                        channel(g.into()),
                        channel(r.into()),
                        alpha as u8,
                    ];
                }
            }
        }
        Ok(Self {
            sprite,
            timer,
            priority,
            text,
        })
    }

    pub(super) fn sprite(&self) -> &Bitmap {
        &self.sprite
    }

    pub(super) fn clamp_position(&self, x: i32, y: i32, area: RECT) -> RECT {
        clamp_bubble(x, y, area, self.sprite.width, self.sprite.height)
    }

    pub(super) fn present(&self, hwnd: HWND, rect: RECT) -> io::Result<()> {
        self.sprite.present(hwnd, rect, POINT::default())
    }
}

pub(super) fn bubble_size(settings: &crate::config::Settings, area: RECT) -> (i32, i32) {
    (
        (settings.speech_width.round() as i32).clamp(1, (area.right - area.left).max(1)),
        (settings.speech_height.round() as i32).clamp(1, (area.bottom - area.top).max(1)),
    )
}

pub(super) fn bubble_rect(body: RECT, area: RECT, w: i32, h: i32, dpi: u32) -> RECT {
    let gap = physical(12, dpi);
    let centered = (body.left + body.right - w) / 2;
    let above = body.top - gap - h;
    let (left, top) = if above >= area.top {
        (centered, above)
    } else if body.right + gap + w <= area.right {
        (body.right + gap, body.top)
    } else if body.left - gap - w >= area.left {
        (body.left - gap - w, body.top)
    } else {
        (centered, body.bottom + gap)
    };
    clamp_bubble(left, top, area, w, h)
}

pub(super) fn clamp_bubble(left: i32, top: i32, area: RECT, w: i32, h: i32) -> RECT {
    let left = left.clamp(area.left, area.left.max(area.right - w));
    let top = top.clamp(area.top, area.top.max(area.bottom - h));
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn over(source: [u8; 4], dest: [u8; 4]) -> [u8; 4] {
    let inverse = 255 - u16::from(source[3]);
    std::array::from_fn(|channel| {
        source[channel] + ((u16::from(dest[channel]) * inverse + 127) / 255) as u8
    })
}

fn premultiplied(color: u32, coverage: u8) -> [u8; 4] {
    let scale = |channel: u32| ((channel * u32::from(coverage) + 127) / 255) as u8;
    [
        scale(color & 0xff),
        scale((color >> 8) & 0xff),
        scale((color >> 16) & 0xff),
        coverage,
    ]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BodyTint {
    None,
    Focus,
    Break,
    Drop,
}

impl BodyTint {
    fn apply(self, [b, g, r, a]: [u8; 4]) -> [u8; 4] {
        let [b, g, r, cap] = [b, g, r, a].map(i32::from);
        if self == Self::Drop {
            return [
                ((3 * b + cap) / 4) as u8,
                ((3 * g + cap / 2) / 4) as u8,
                ((3 * r + cap) / 4) as u8,
                a,
            ];
        }
        // Rec. 709 luminance in the same premultiplied range as the channels.
        let gray = (54 * r + 183 * g + 19 * b + 128) / 256;
        let adjust = |channel: i32| {
            let value = if self == Self::Break {
                ((86 * channel + 14 * gray) * 105 + 5000) / 10000
            } else {
                channel + (channel - gray) * 8 / 100
            };
            value.clamp(0, cap) as u8
        };
        [adjust(b), adjust(g), adjust(r), a]
    }
}

#[derive(Default)]
pub struct Scene {
    pub(super) bitmap: Option<Bitmap>,
}

impl Scene {
    pub(super) fn compose(
        &mut self,
        frame: &[u8],
        source_size: u32,
        body: RECT,
        mirror: bool,
        bubble: Option<(RECT, &Bubble)>,
        reaction: crate::proximity::Reaction,
        pivot: Option<POINT>,
        controls: &[Option<(RECT, &Bitmap)>],
        tint: BodyTint,
    ) -> io::Result<(RECT, &Bitmap)> {
        match self.render(
            frame,
            source_size,
            body,
            mirror,
            bubble,
            reaction,
            pivot,
            controls,
            tint,
            None,
        )? {
            Some(painted) => Ok(painted),
            // A composite without a clip always paints its own bounds.
            None => unreachable!("unclipped compose always intersects its bounds"),
        }
    }

    /// Composes only the part of the frame inside `clip`, in screen coordinates.
    /// Returns `None` when that intersection is empty; otherwise the painted rect
    /// is the clipped bounds and the bitmap origin is its top-left corner.
    pub(super) fn compose_clipped(
        &mut self,
        frame: &[u8],
        source_size: u32,
        body: RECT,
        mirror: bool,
        bubble: Option<(RECT, &Bubble)>,
        reaction: crate::proximity::Reaction,
        pivot: Option<POINT>,
        controls: &[Option<(RECT, &Bitmap)>],
        tint: BodyTint,
        clip: Option<RECT>,
    ) -> io::Result<Option<(RECT, &Bitmap)>> {
        self.render(
            frame,
            source_size,
            body,
            mirror,
            bubble,
            reaction,
            pivot,
            controls,
            tint,
            clip,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        &mut self,
        frame: &[u8],
        source_size: u32,
        body: RECT,
        mirror: bool,
        bubble: Option<(RECT, &Bubble)>,
        reaction: crate::proximity::Reaction,
        pivot: Option<POINT>,
        controls: &[Option<(RECT, &Bitmap)>],
        tint: BodyTint,
        clip: Option<RECT>,
    ) -> io::Result<Option<(RECT, &Bitmap)>> {
        let overlays = std::iter::once(bubble.map(|(rect, bubble)| (rect, &bubble.sprite)))
            .chain(controls.iter().copied())
            .flatten();
        let raster = (reaction.angle != 0.).then(|| reaction.raster_about(body, pivot));
        let painted_body = raster.as_ref().map_or_else(
            || {
                crate::desktop::offset_rect(
                    body,
                    POINT {
                        x: reaction.dx.round() as i32,
                        y: 0,
                    },
                )
            },
            |raster| raster.bounds,
        );
        let mut visible = painted_body;
        for (rect, _) in overlays.clone() {
            visible = union(visible, rect);
        }
        let bounds = match clip {
            Some(clip) => match intersection(visible, clip) {
                Some(bounds) => bounds,
                None => return Ok(None),
            },
            None => visible,
        };
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        if self
            .bitmap
            .as_ref()
            .is_none_or(|bitmap| bitmap.width < width || bitmap.height < height)
        {
            // Retain some room for successive squash frames without allocating a DIB per tick.
            let (old_width, old_height) =
                self.bitmap.as_ref().map_or((0, 0), |b| (b.width, b.height));
            self.bitmap = Some(Bitmap::new(
                old_width.max(width + width / 8),
                old_height.max(height + height / 8),
            )?);
        }
        let bitmap = self.bitmap.as_mut().unwrap();
        let stride = bitmap.width as usize;
        let target = bitmap.pixels_mut();
        let (source, remainder) = frame.as_chunks::<4>();
        assert!(remainder.is_empty());
        let size = source_size as usize;
        let body_width = (body.right - body.left) as usize;
        let body_height = (body.bottom - body.top) as usize;
        let painted_width = (painted_body.right - painted_body.left) as usize;
        let painted_height = (painted_body.bottom - painted_body.top) as usize;
        // The part of the painted body that survives clipping, in body-local pixels.
        let body_left = (painted_body.left.max(bounds.left) - painted_body.left)
            .clamp(0, painted_width as i32) as usize;
        let body_right = (painted_body.right.min(bounds.right) - painted_body.left)
            .clamp(0, painted_width as i32) as usize;
        let body_top = (painted_body.top.max(bounds.top) - painted_body.top)
            .clamp(0, painted_height as i32) as usize;
        let body_bottom = (painted_body.bottom.min(bounds.bottom) - painted_body.top)
            .clamp(0, painted_height as i32) as usize;
        // Pixels between the painted body and the bounds stay transparent for overlays.
        if bounds.left != painted_body.left
            || bounds.top != painted_body.top
            || bounds.right != painted_body.right
            || bounds.bottom != painted_body.bottom
        {
            let clear_left =
                (painted_body.left.max(bounds.left) - bounds.left).clamp(0, width) as usize;
            let clear_right =
                (painted_body.right.min(bounds.right) - bounds.left).clamp(0, width) as usize;
            let clear_top = painted_body.top.max(bounds.top) - bounds.top;
            let clear_bottom = painted_body.bottom.min(bounds.bottom) - bounds.top;
            for (y, row) in target
                .chunks_exact_mut(stride)
                .take(height as usize)
                .enumerate()
            {
                let y = y as i32;
                if (clear_top..clear_bottom).contains(&y) {
                    row[..clear_left].fill([0; 4]);
                    row[clear_right..width as usize].fill([0; 4]);
                } else {
                    row[..width as usize].fill([0; 4]);
                }
            }
        }
        if body_left < body_right && body_top < body_bottom {
            let row_offset = (painted_body.top + body_top as i32 - bounds.top) as usize * stride
                + (painted_body.left + body_left as i32 - bounds.left) as usize;
            let columns = body_right - body_left;
            if let Some(raster) = raster {
                let scale_x = size as f64 / body_width as f64;
                let scale_y = size as f64 / body_height as f64;
                let (du, dv) = (raster.step_x * scale_x, raster.step_y * scale_y);
                for y in body_top..body_bottom {
                    let (x, v) = raster.row(painted_body.left, painted_body.top + y as i32);
                    let (mut u, mut v) = (x * scale_x, v * scale_y);
                    // Skip the clipped columns exactly as the unclipped scan would.
                    for _ in 0..body_left {
                        u += du;
                        v += dv;
                    }
                    let start = row_offset + (y - body_top) * stride;
                    for pixel in &mut target[start..start + columns] {
                        *pixel =
                            if (0. ..size as f64).contains(&u) && (0. ..size as f64).contains(&v) {
                                let column = if mirror {
                                    size - 1 - u as usize
                                } else {
                                    u as usize
                                };
                                source[v as usize * size + column]
                            } else {
                                [0; 4]
                            };
                        u += du;
                        v += dv;
                    }
                }
            } else {
                for y in body_top..body_bottom {
                    let src_offset = (y * size / body_height) * size;
                    let src_row = &source[src_offset..src_offset + size];
                    let start = row_offset + (y - body_top) * stride;
                    let row = &mut target[start..start + columns];
                    if body_width == size && !mirror {
                        row.copy_from_slice(&src_row[body_left..body_right]);
                    } else {
                        for (x, pixel) in row.iter_mut().enumerate() {
                            let u = (body_left + x) * size / body_width;
                            *pixel = src_row[if mirror { size - 1 - u } else { u }];
                        }
                    }
                }
            }
            if tint != BodyTint::None {
                for y in body_top..body_bottom {
                    let start = row_offset + (y - body_top) * stride;
                    for pixel in &mut target[start..start + columns] {
                        *pixel = tint.apply(*pixel);
                    }
                }
            }
        }
        let mut painted = painted_body;
        for (rect, sprite) in overlays {
            let left = rect.left.max(bounds.left);
            let top = rect.top.max(bounds.top);
            let right = rect.right.min(bounds.right);
            let bottom = rect.bottom.min(bounds.bottom);
            if left < right && top < bottom {
                let sprite_width = sprite.width as usize;
                let sprite_x = (left - rect.left) as usize;
                let sprite_y = (top - rect.top) as usize;
                let columns = (right - left) as usize;
                let rows = (bottom - top) as usize;
                let sprite_pixels = sprite.pixels();
                let row_offset =
                    (top - bounds.top) as usize * stride + (left - bounds.left) as usize;
                let overlaps = rect.left < painted.right
                    && painted.left < rect.right
                    && rect.top < painted.bottom
                    && painted.top < rect.bottom;
                for y in 0..rows {
                    let source = (sprite_y + y) * sprite_width + sprite_x;
                    let source = &sprite_pixels[source..source + columns];
                    let start = row_offset + y * stride;
                    let dest = &mut target[start..start + columns];
                    if overlaps {
                        for (pixel, &overlay) in dest.iter_mut().zip(source) {
                            *pixel = over(overlay, *pixel);
                        }
                    } else {
                        dest.copy_from_slice(source);
                    }
                }
            }
            painted = union(painted, rect);
        }
        Ok(Some((bounds, bitmap)))
    }
}

fn intersection(a: RECT, b: RECT) -> Option<RECT> {
    let rect = RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
}

pub(super) fn union(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squash_and_mirror_keep_the_declared_foot() {
        let foot = POINT { x: -700, y: 450 };
        let size = physical(300, 144);
        let anchor = POINT { x: 135, y: 405 };
        let rect = body_rect(
            foot,
            size,
            anchor,
            true,
            Some(crate::press_motion::Pose::held(0.45)),
        );
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        assert_eq!(
            rect.left + ((size - anchor.x) * width + size / 2) / size,
            foot.x
        );
        assert_eq!(rect.top + (anchor.y * height + size / 2) / size, foot.y);
        assert!(width > size && height < size);
    }

    #[test]
    fn proximity_rotation_keeps_transparent_corners_and_mirroring() {
        let body = RECT {
            left: -90,
            top: 25,
            right: -50,
            bottom: 65,
        };
        let mut frame = Vec::new();
        for _ in 0..40 {
            for x in 0..40 {
                frame.extend(if x < 20 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let mut scene = Scene::default();
        let reaction = crate::proximity::Reaction { dx: 3., angle: 0.2 };
        let (bounds, bitmap) = scene
            .compose(
                &frame,
                40,
                body,
                true,
                None,
                reaction,
                None,
                &[],
                BodyTint::None,
            )
            .unwrap();
        let at = |x: i32, y: i32| {
            bitmap.pixels()[((y - bounds.top) * bitmap.width + x - bounds.left) as usize]
        };
        assert_eq!(at(bounds.left, bounds.top), [0; 4]);
        assert_eq!(at(-75, 50), [255, 0, 0, 255]);
        assert_eq!(at(-56, 50), [0, 0, 255, 255]);
    }

    #[test]
    fn wobble_keeps_a_noncentral_foot_at_the_same_pixel() {
        let foot = POINT { x: -24, y: 63 };
        let body = RECT {
            left: -50,
            top: 20,
            right: 0,
            bottom: 70,
        };
        let reaction = crate::proximity::Reaction {
            dx: 0.,
            angle: -0.17,
        };
        let (x, y) = reaction.raster_about(body, Some(foot)).row(foot.x, foot.y);
        assert_eq!((x as i32, y as i32), (26, 43));
    }

    #[test]
    fn foot_is_relocated_when_a_secondary_monitor_disappears() {
        let foot = POINT { x: -600, y: 600 };
        let body = body_rect(foot, 300, POINT { x: 150, y: 275 }, false, None);
        let area = RECT {
            left: 0,
            top: 0,
            right: 1440,
            bottom: 850,
        };
        let relocated = constrain_foot(foot, body, area);
        assert_eq!((relocated.x, relocated.y), (150, 600));
    }

    #[test]
    fn text_mask_tints_the_configured_colour_with_premultiplied_alpha() {
        let base = [10, 20, 30, 255];
        assert_eq!(over(premultiplied(0x3366cc, 0), base), base);
        assert_eq!(
            over(premultiplied(0x3366cc, 255), base),
            [0xcc, 0x66, 0x33, 255]
        );
        let half = premultiplied(0x3366cc, 128);
        assert_eq!(half, [102, 51, 26, 128]);
        assert!(half[..3].iter().all(|&channel| channel <= half[3]));
    }

    #[test]
    fn text_offsets_adjust_the_legacy_top_left_padding() {
        let bounds = text_bounds(200, 48, 12, -6, 96);
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (25, 4, 175, 44)
        );
        let bounds = text_bounds(300, 150, -30, 9, 144);
        assert_eq!((bounds.left, bounds.top), (0, 24));
    }

    #[test]
    fn clipped_composition_matches_the_full_frame_inside_the_clip() {
        let size = 16u32;
        let mut frame = Vec::new();
        for y in 0..size {
            for x in 0..size {
                frame.extend([(x * 9) as u8, (y * 9) as u8, 70, 255]);
            }
        }
        let body = RECT {
            left: -40,
            top: 60,
            right: 0,
            bottom: 100,
        };
        let reaction = crate::proximity::Reaction {
            dx: 2.,
            angle: 0.17,
        };
        let mut sprite = Bitmap::new(8, 8).unwrap();
        sprite.pixels_mut().fill([30, 60, 90, 160]);
        let overlay = (
            RECT {
                left: -46,
                top: 54,
                right: -38,
                bottom: 62,
            },
            &sprite,
        );
        let mut scene = Scene::default();
        let (full_bounds, full_bitmap) = scene
            .compose(
                &frame,
                size,
                body,
                true,
                None,
                reaction,
                None,
                &[Some(overlay)],
                BodyTint::Drop,
            )
            .unwrap();
        let full_width = full_bitmap.width;
        let full_pixels = full_bitmap.pixels().to_vec();
        let clip = RECT {
            left: -39,
            top: 57,
            right: -12,
            bottom: 96,
        };
        let (bounds, bitmap) = scene
            .compose_clipped(
                &frame,
                size,
                body,
                true,
                None,
                reaction,
                None,
                &[Some(overlay)],
                BodyTint::Drop,
                Some(clip),
            )
            .unwrap()
            .unwrap();
        let expected = intersection(full_bounds, clip).unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (expected.left, expected.top, expected.right, expected.bottom)
        );
        let full = |x: i32, y: i32| {
            full_pixels[((y - full_bounds.top) * full_width + x - full_bounds.left) as usize]
        };
        for y in bounds.top..bounds.bottom {
            for x in bounds.left..bounds.right {
                let pixel =
                    bitmap.pixels()[((y - bounds.top) * bitmap.width + x - bounds.left) as usize];
                assert_eq!(pixel, full(x, y), "clipped pixel at {x},{y}");
            }
        }
    }

    #[test]
    fn clip_outside_the_scene_reports_no_pixels_and_keeps_the_bitmap_unallocated() {
        let mut frame = Vec::new();
        for _ in 0..8 * 8 {
            frame.extend([1, 2, 3, 4]);
        }
        let body = RECT {
            left: 0,
            top: 0,
            right: 8,
            bottom: 8,
        };
        let mut scene = Scene::default();
        for clip in [
            RECT {
                left: 8,
                top: 0,
                right: 20,
                bottom: 8,
            },
            RECT {
                left: -20,
                top: -8,
                right: 0,
                bottom: 8,
            },
            RECT {
                left: 0,
                top: 8,
                right: 8,
                bottom: 20,
            },
            RECT {
                left: 0,
                top: -9,
                right: 8,
                bottom: 0,
            },
        ] {
            let clipped = scene
                .compose_clipped(
                    &frame,
                    8,
                    body,
                    false,
                    None,
                    crate::proximity::Reaction::default(),
                    None,
                    &[],
                    BodyTint::None,
                    Some(clip),
                )
                .unwrap();
            assert!(
                clipped.is_none(),
                "clip {},{}..{},{} unexpectedly painted",
                clip.left,
                clip.top,
                clip.right,
                clip.bottom
            );
        }
        assert!(scene.bitmap.is_none());
        let corner = RECT {
            left: 7,
            top: 7,
            right: 8,
            bottom: 8,
        };
        let (bounds, bitmap) = scene
            .compose_clipped(
                &frame,
                8,
                body,
                false,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[],
                BodyTint::None,
                Some(corner),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (7, 7, 8, 8)
        );
        assert_eq!(bitmap.pixels()[0], [1, 2, 3, 4]);
    }

    #[test]
    fn clipped_mirror_samples_the_same_source_columns() {
        let size = 8u32;
        let mut frame = Vec::new();
        for _ in 0..size {
            for x in 0..size {
                frame.extend(if x < size / 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let body = RECT {
            left: 10,
            top: 20,
            right: 18,
            bottom: 28,
        };
        let mut scene = Scene::default();
        let (full_bounds, full_bitmap) = scene
            .compose(
                &frame,
                size,
                body,
                true,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[],
                BodyTint::None,
            )
            .unwrap();
        let full_width = full_bitmap.width;
        let full_pixels = full_bitmap.pixels().to_vec();
        let full = |x: i32, y: i32| {
            full_pixels[((y - full_bounds.top) * full_width + x - full_bounds.left) as usize]
        };
        let right_half = RECT {
            left: 14,
            top: 20,
            right: 18,
            bottom: 28,
        };
        let (bounds, bitmap) = scene
            .compose_clipped(
                &frame,
                size,
                body,
                true,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[],
                BodyTint::None,
                Some(right_half),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (14, 20, 18, 28)
        );
        for y in 20..28 {
            for x in 14..18 {
                let pixel =
                    bitmap.pixels()[((y - bounds.top) * bitmap.width + x - bounds.left) as usize];
                assert_eq!(pixel, full(x, y));
                assert_eq!(pixel, [0, 0, 255, 255], "mirrored column at {x}");
            }
        }
        let left_half = RECT {
            left: 10,
            top: 20,
            right: 14,
            bottom: 28,
        };
        let (full_bounds, full_bitmap) = scene
            .compose(
                &frame,
                size,
                body,
                false,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[],
                BodyTint::None,
            )
            .unwrap();
        let full_width = full_bitmap.width;
        let full_pixels = full_bitmap.pixels().to_vec();
        let full = |x: i32, y: i32| {
            full_pixels[((y - full_bounds.top) * full_width + x - full_bounds.left) as usize]
        };
        let (bounds, bitmap) = scene
            .compose_clipped(
                &frame,
                size,
                body,
                false,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[],
                BodyTint::None,
                Some(left_half),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (10, 20, 14, 28)
        );
        for y in 20..28 {
            for x in 10..14 {
                let pixel =
                    bitmap.pixels()[((y - bounds.top) * bitmap.width + x - bounds.left) as usize];
                assert_eq!(pixel, full(x, y));
                assert_eq!(pixel, [0, 0, 255, 255]);
            }
        }
    }

    #[test]
    fn clip_covering_only_an_overlay_keeps_its_screen_offset() {
        let frame = vec![0u8; 4 * 4 * 4];
        let body = RECT {
            left: -20,
            top: 0,
            right: -12,
            bottom: 8,
        };
        let mut sprite = Bitmap::new(6, 6).unwrap();
        sprite.pixels_mut().fill([12, 34, 56, 200]);
        let overlay = (
            RECT {
                left: -2,
                top: -2,
                right: 4,
                bottom: 4,
            },
            &sprite,
        );
        let mut scene = Scene::default();
        let (full_bounds, full_bitmap) = scene
            .compose(
                &frame,
                4,
                body,
                false,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[Some(overlay)],
                BodyTint::None,
            )
            .unwrap();
        let full_width = full_bitmap.width;
        let full_pixels = full_bitmap.pixels().to_vec();
        let clip = RECT {
            left: 0,
            top: 0,
            right: 4,
            bottom: 4,
        };
        let (bounds, bitmap) = scene
            .compose_clipped(
                &frame,
                4,
                body,
                false,
                None,
                crate::proximity::Reaction::default(),
                None,
                &[Some(overlay)],
                BodyTint::None,
                Some(clip),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (0, 0, 4, 4)
        );
        for y in 0..4 {
            for x in 0..4 {
                let pixel =
                    bitmap.pixels()[((y - bounds.top) * bitmap.width + x - bounds.left) as usize];
                let expected = full_pixels
                    [((y - full_bounds.top) * full_width + x - full_bounds.left) as usize];
                assert_eq!(pixel, expected, "overlay pixel at {x},{y}");
                assert_eq!(pixel, [12, 34, 56, 200]);
            }
        }
    }
}
