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
    dpi: u32,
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
        let text_wide = window::wide(&text);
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
            dpi,
        })
    }

    pub(super) fn rect(&self, body: RECT, area: RECT) -> RECT {
        bubble_rect(body, area, self.sprite.width, self.sprite.height, self.dpi)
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
        let mut bounds = painted_body;
        for (rect, _) in overlays.clone() {
            bounds = union(bounds, rect);
        }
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
        let body_x = (painted_body.left - bounds.left) as usize;
        let body_y = (painted_body.top - bounds.top) as usize;
        let (source, remainder) = frame.as_chunks::<4>();
        assert!(remainder.is_empty());
        let size = source_size as usize;
        let body_width = (body.right - body.left) as usize;
        let body_height = (body.bottom - body.top) as usize;
        let painted_width = (painted_body.right - painted_body.left) as usize;
        let painted_height = (painted_body.bottom - painted_body.top) as usize;
        let offset = body_y * stride + body_x;
        if width != painted_width as i32 || height != painted_height as i32 {
            for (y, row) in target
                .chunks_exact_mut(stride)
                .take(height as usize)
                .enumerate()
            {
                if (body_y..body_y + painted_height).contains(&y) {
                    row[..body_x].fill([0; 4]);
                    row[body_x + painted_width..width as usize].fill([0; 4]);
                } else {
                    row[..width as usize].fill([0; 4]);
                }
            }
        }
        if let Some(raster) = raster {
            let scale_x = size as f64 / body_width as f64;
            let scale_y = size as f64 / body_height as f64;
            for y in 0..painted_height {
                let (x, v) = raster.row(painted_body.left, painted_body.top + y as i32);
                let (mut u, mut v) = (x * scale_x, v * scale_y);
                let (du, dv) = (raster.step_x * scale_x, raster.step_y * scale_y);
                let start = offset + y * stride;
                for pixel in &mut target[start..start + painted_width] {
                    *pixel = if (0. ..size as f64).contains(&u) && (0. ..size as f64).contains(&v) {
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
            for y in 0..body_height {
                let src_offset = (y * size / body_height) * size;
                let src_row = &source[src_offset..src_offset + size];
                let start = offset + y * stride;
                let row = &mut target[start..start + body_width];
                if body_width == size && !mirror {
                    row.copy_from_slice(src_row);
                } else {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let u = x * size / body_width;
                        *pixel = src_row[if mirror { size - 1 - u } else { u }];
                    }
                }
            }
        }
        if tint != BodyTint::None {
            for y in 0..painted_height {
                let start = offset + y * stride;
                for pixel in &mut target[start..start + painted_width] {
                    *pixel = tint.apply(*pixel);
                }
            }
        }
        let mut painted = painted_body;
        for (rect, sprite) in overlays {
            let offset =
                (rect.top - bounds.top) as usize * stride + (rect.left - bounds.left) as usize;
            let sprite_width = sprite.width as usize;
            let overlaps = rect.left < painted.right
                && painted.left < rect.right
                && rect.top < painted.bottom
                && painted.top < rect.bottom;
            for (y, row) in sprite.pixels().chunks_exact(sprite_width).enumerate() {
                let start = offset + y * stride;
                let dest = &mut target[start..start + sprite_width];
                if overlaps {
                    for (pixel, &overlay) in dest.iter_mut().zip(row) {
                        *pixel = over(overlay, *pixel);
                    }
                } else {
                    dest.copy_from_slice(row);
                }
            }
            painted = union(painted, rect);
        }
        Ok((bounds, bitmap))
    }
}

fn union(a: RECT, b: RECT) -> RECT {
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
}
