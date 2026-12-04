use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{AlphaBlend, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC},
};

use crate::{window::Bitmap, Result};

#[derive(Clone, Copy)]
#[repr(usize)]
pub(super) enum Thumbnail {
    Wave,
    Meal,
    Imported,
}

pub(super) struct Thumbnails {
    items: [Bitmap; 3],
    posters: [Bitmap; 2],
}

impl Thumbnails {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            items: [
                load(include_bytes!("../assets/action-wave-thumbnail.png"))?,
                load(include_bytes!("../assets/action-meal-thumbnail.png"))?,
                video_glyph()?,
            ],
            posters: [
                load(include_bytes!("../assets/action-wave-poster.png"))?,
                load(include_bytes!("../assets/action-meal-poster.png"))?,
            ],
        })
    }

    pub(super) fn paint(&self, dc: HDC, rectangle: RECT, kind: Thumbnail) {
        paint_bitmap(dc, rectangle, &self.items[kind as usize]);
    }

    pub(super) fn paint_poster(&self, dc: HDC, rectangle: RECT, kind: Thumbnail) {
        paint_bitmap(dc, rectangle, &self.posters[kind as usize]);
    }
}

fn paint_bitmap(dc: HDC, rectangle: RECT, bitmap: &Bitmap) {
    let available_width = rectangle.right - rectangle.left;
    let available_height = rectangle.bottom - rectangle.top;
    if available_width <= 0 || available_height <= 0 {
        return;
    }
    let width = available_width
        .min(available_height * bitmap.width / bitmap.height)
        .max(1);
    let height = available_height
        .min(available_width * bitmap.height / bitmap.width)
        .max(1);
    let left = rectangle.left + (available_width - width) / 2;
    let top = rectangle.top + (available_height - height) / 2;
    unsafe {
        AlphaBlend(
            dc,
            left,
            top,
            width,
            height,
            bitmap.dc,
            0,
            0,
            bitmap.width,
            bitmap.height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        );
    }
}

fn load(png: &[u8]) -> Result<Bitmap> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8();
    let mut bitmap = Bitmap::new(image.width() as i32, image.height() as i32)?;
    for (dest, src) in bitmap.pixels_mut().iter_mut().zip(image.pixels()) {
        let [r, g, b, a] = src.0;
        let scale = |value| ((u16::from(value) * u16::from(a) + 127) / 255) as u8;
        *dest = [scale(b), scale(g), scale(r), a];
    }
    Ok(bitmap)
}

fn video_glyph() -> Result<Bitmap> {
    const SIZE: usize = 48;
    const INK: [u8; 4] = [0x98, 0x7a, 0x83, 255];
    let mut bitmap = Bitmap::new(SIZE as i32, SIZE as i32)?;
    let pixels = bitmap.pixels_mut();
    pixels.fill([0; 4]);
    for y in 15..33 {
        let row = &mut pixels[y * SIZE + 12..y * SIZE + 36];
        if (17..31).contains(&y) {
            row[..2].fill(INK);
            row[22..].fill(INK);
        } else {
            row.fill(INK);
        }
    }
    for (y, width) in [1, 2, 3, 4, 3, 2, 1].into_iter().enumerate() {
        let start = (21 + y) * SIZE + 22;
        pixels[start..start + width].fill(INK);
    }
    Ok(bitmap)
}
