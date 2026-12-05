use std::{
    cell::RefCell,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{AlphaBlend, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC},
};

use crate::{motion::Action, window::Bitmap, Result};

/// Longest edge of a generated row tile. The list draws tiles at 16–27 logical
/// pixels, so 96 stays sharp through 300% DPI while costing 36 KiB each.
pub(super) const TILE_EDGE: u32 = 96;
/// Only one first-frame decode is in flight at a time; scrolling while it runs
/// cannot pile requests up, and the next visible row is asked for afterwards.
const PENDING_LIMIT: usize = 1;
/// Hard bound on decoded tiles (64 × 36 KiB ≈ 2.3 MiB).
const CACHE_TILES: usize = 64;
const CACHE_BYTES: usize = 3 * 1024 * 1024;
const FAILED_PATHS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub(super) enum Thumbnail {
    Wave,
    Meal,
    Imported,
}

/// What one library row draws and which media file it probes.
///
/// Every row carries a path, including the built-in clips, so the worker can
/// report their size and duration. Built-in rows keep drawing the bundled art;
/// imported rows draw their decoded first frame.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RowArt {
    path: PathBuf,
    bundled: Option<Thumbnail>,
}

impl RowArt {
    fn of(action: &Action) -> Self {
        Self {
            path: action.source.path.clone(),
            bundled: bundled_of(action),
        }
    }

    fn matches(&self, action: &Action) -> bool {
        self.path == action.source.path && self.bundled == bundled_of(action)
    }
}

fn bundled_of(action: &Action) -> Option<Thumbnail> {
    match action.id.as_str() {
        "wave" => Some(Thumbnail::Wave),
        "eat_in" => Some(Thumbnail::Meal),
        _ => None,
    }
}

pub(super) struct Thumbnails {
    items: [Bitmap; 3],
    posters: [Bitmap; 2],
    cache: RefCell<Cache>,
}

struct Tile {
    path: PathBuf,
    bitmap: Bitmap,
    /// Native media dimensions reported by the decoder, not the tile canvas.
    size: [u32; 2],
    /// Total clip length reported by the decoder, when it is known.
    duration: Option<Duration>,
}

#[derive(Default)]
struct Cache {
    rows: Vec<RowArt>,
    tiles: Vec<Tile>,
    /// Decode requests already dispatched but not answered yet.
    pending: Vec<PathBuf>,
    failed: Vec<PathBuf>,
    bytes: usize,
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
            cache: RefCell::default(),
        })
    }

    pub(super) fn paint_poster(&self, dc: HDC, rectangle: RECT, kind: Thumbnail) {
        paint_bitmap(dc, rectangle, &self.posters[kind as usize]);
    }

    /// Mirrors the visible library rows. The owned paths are only rebuilt when
    /// the row set or an imported source actually changes.
    pub(super) fn sync_actions(&self, actions: &[(&Action, usize)]) {
        let mut cache = self.cache.borrow_mut();
        if cache.rows.len() == actions.len()
            && cache
                .rows
                .iter()
                .zip(actions)
                .all(|(row, (action, _))| row.matches(action))
        {
            return;
        }
        cache.rows.clear();
        cache
            .rows
            .extend(actions.iter().map(|(action, _)| RowArt::of(action)));
    }

    /// Draws row `index`. Built-ins keep their bundled art; imported rows use a
    /// decoded first frame when available, else the video glyph. Painting never
    /// starts a decode.
    pub(super) fn paint_row(&self, dc: HDC, rectangle: RECT, index: usize) {
        let cache = self.cache.borrow();
        let glyph = &self.items[Thumbnail::Imported as usize];
        let bitmap = match cache.rows.get(index) {
            Some(row) => match row.bundled {
                Some(kind) => &self.items[kind as usize],
                None => cache
                    .tiles
                    .iter()
                    .find(|tile| tile.path == row.path)
                    .map_or(glyph, |tile| &tile.bitmap),
            },
            None => glyph,
        };
        paint_bitmap(dc, rectangle, bitmap);
    }

    /// Media still missing for the rows currently on screen, one at a time so
    /// scrolling cannot accumulate work. Built-in rows are included so their
    /// duration is probed even though they keep the bundled art.
    pub(super) fn visible_requests(&self, range: Range<usize>) -> Vec<PathBuf> {
        let mut cache = self.cache.borrow_mut();
        if cache.pending.len() >= PENDING_LIMIT {
            return Vec::new();
        }
        let mut requests = Vec::new();
        for index in range {
            let Some(row) = cache.rows.get(index) else {
                continue;
            };
            let path = row.path.clone();
            if cache.tiles.iter().any(|tile| tile.path == path)
                || cache.pending.iter().any(|kept| *kept == path)
                || cache.failed.iter().any(|failed| *failed == path)
                || requests.iter().any(|kept: &PathBuf| *kept == path)
            {
                continue;
            }
            cache.pending.push(path.clone());
            requests.push(path);
            if cache.pending.len() >= PENDING_LIMIT {
                break;
            }
        }
        requests
    }

    /// Stores a decoded first frame and the media's native dimensions. The
    /// canvas may be any square size (the 192 px preview frame is reused as-is);
    /// it is box-filtered down to a tile. A zero size keeps a previously known
    /// one for the same path.
    pub(super) fn store(
        &self,
        path: &Path,
        canvas: u32,
        pixels: &[u8],
        size: [u32; 2],
        duration: Option<Duration>,
    ) -> bool {
        let mut cache = self.cache.borrow_mut();
        cache.pending.retain(|kept| kept != path);
        let Some(bitmap) = still_bitmap(canvas, pixels) else {
            if !cache.failed.iter().any(|failed| failed == path) {
                cache.failed.push(path.to_path_buf());
                if cache.failed.len() > FAILED_PATHS {
                    cache.failed.remove(0);
                }
            }
            return false;
        };
        cache.failed.retain(|failed| failed != path);
        let previous = cache.tiles.iter().find(|tile| tile.path == path);
        let known = if size[0] > 0 && size[1] > 0 {
            size
        } else {
            previous.map_or([0; 2], |tile| tile.size)
        };
        let duration = duration.or_else(|| previous.and_then(|tile| tile.duration));
        if let Some(index) = cache.tiles.iter().position(|tile| tile.path == path) {
            let old = cache.tiles.remove(index);
            cache.bytes = cache.bytes.saturating_sub(tile_bytes(&old.bitmap));
        }
        cache.bytes += tile_bytes(&bitmap);
        cache.tiles.push(Tile {
            path: path.to_path_buf(),
            bitmap,
            size: known,
            duration,
        });
        while cache.tiles.len() > CACHE_TILES || cache.bytes > CACHE_BYTES {
            let old = cache.tiles.remove(0);
            cache.bytes = cache.bytes.saturating_sub(tile_bytes(&old.bitmap));
        }
        true
    }

    /// Native media size learned from a decoded first frame, if it is still
    /// cached. Built-in clips use their manifest canvas instead.
    pub(super) fn size(&self, path: &Path) -> Option<[u32; 2]> {
        self.cache
            .borrow()
            .tiles
            .iter()
            .find(|tile| tile.path == path)
            .map(|tile| tile.size)
            .filter(|size| size[0] > 0 && size[1] > 0)
    }

    /// Total clip length learned from the first decode, if it is still cached.
    pub(super) fn duration(&self, path: &Path) -> Option<Duration> {
        self.cache
            .borrow()
            .tiles
            .iter()
            .find(|tile| tile.path == path)
            .and_then(|tile| tile.duration)
    }

    /// Remembers a failed decode so scrolling does not retry it every pass.
    pub(super) fn mark_failed(&self, path: &Path) {
        let mut cache = self.cache.borrow_mut();
        cache.pending.retain(|kept| kept != path);
        if cache.failed.iter().any(|failed| failed == path) {
            return;
        }
        cache.failed.push(path.to_path_buf());
        if cache.failed.len() > FAILED_PATHS {
            cache.failed.remove(0);
        }
    }
}

fn tile_bytes(bitmap: &Bitmap) -> usize {
    (bitmap.width * bitmap.height).max(0) as usize * 4
}

fn still_bitmap(canvas: u32, pixels: &[u8]) -> Option<Bitmap> {
    let source = canvas as usize;
    if source == 0 || pixels.len() != source * source * 4 {
        return None;
    }
    let edge = source.min(TILE_EDGE as usize);
    let mut bitmap = Bitmap::new(edge as i32, edge as i32).ok()?;
    let dest = bitmap.pixels_mut();
    if edge == source {
        for (pixel, chunk) in dest.iter_mut().zip(pixels.chunks_exact(4)) {
            *pixel = [chunk[0], chunk[1], chunk[2], chunk[3]];
        }
        return Some(bitmap);
    }
    for y in 0..edge {
        let top = y * source / edge;
        let bottom = (((y + 1) * source + edge - 1) / edge).max(top + 1);
        for x in 0..edge {
            let left = x * source / edge;
            let right = (((x + 1) * source + edge - 1) / edge).max(left + 1);
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for row in top..bottom {
                let start = (row * source + left) * 4;
                for column in left..right {
                    let offset = start + (column - left) * 4;
                    for channel in 0..4 {
                        sum[channel] += u32::from(pixels[offset + channel]);
                    }
                    count += 1;
                }
            }
            let count = count.max(1);
            let pixel = &mut dest[y * edge + x];
            for channel in 0..4 {
                pixel[channel] = ((sum[channel] + count / 2) / count) as u8;
            }
        }
    }
    Some(bitmap)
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

#[cfg(test)]
mod tests {
    use super::still_bitmap;

    #[test]
    fn first_frame_tiles_downscale_to_the_longest_edge() {
        let canvas = 192u32;
        let mut pixels = vec![0u8; (canvas * canvas * 4) as usize];
        for (index, chunk) in pixels.chunks_exact_mut(4).enumerate() {
            chunk.copy_from_slice(&[0x10, 0x20, 0x30, u8::try_from(index % 251).unwrap()]);
        }
        let bitmap = still_bitmap(canvas, &pixels).expect("square frame fits a tile");
        assert_eq!((bitmap.width, bitmap.height), (96, 96));
        let tile = bitmap.pixels()[0];
        assert!(tile.iter().any(|channel| *channel != 0));
        assert!(still_bitmap(canvas, &pixels[..pixels.len() - 4]).is_none());
        assert!(still_bitmap(0, &[]).is_none());
    }
}
