use std::{
    cell::{Cell, OnceCell, RefCell},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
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
/// Hard bound on decoded tiles (64 × 36 KiB ≈ 2.3 MiB).
const CACHE_TILES: usize = 64;
const _: () = assert!(CACHE_TILES * TILE_EDGE as usize * TILE_EDGE as usize * 4 <= 3 * 1024 * 1024);
const FAILED_PATHS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Thumbnail(usize);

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

pub(super) fn bundled_of(action: &Action) -> Option<Thumbnail> {
    // Horizontal square cells in action-covers.png, independent of catalog order.
    const IDS: [&str; 45] = [
        "wave",
        "eat_in",
        "eat",
        "eat_out",
        "nod",
        "blink_smile",
        "daydream",
        "work_done_wave",
        "stretch",
        "look_around",
        "curtsy",
        "nap",
        "march",
        "happy_jump",
        "shy",
        "sleep_in",
        "sleep_loop",
        "sleep_out",
        "pout",
        "bubbles",
        "turn",
        "star_jump",
        "crouch",
        "knock",
        "cube",
        "drag_in",
        "drag_loop",
        "drag_out",
        "toy_car",
        "game_rage",
        "startled",
        "sneak_snack",
        "toe_tap",
        "yawn",
        "doze_startle",
        "crab_step",
        "hum",
        "palm_glow",
        "thinking",
        "mirror",
        "spin_dance",
        "cute_dance",
        "run_left",
        "violin",
        "water_blaster",
    ];
    IDS.iter().position(|id| *id == action.id).map(Thumbnail)
}

pub(super) struct Thumbnails {
    glyph: Bitmap,
    covers: OnceCell<Bitmap>,
    cache: RefCell<Cache>,
    pub(super) viewport_changed: Cell<bool>,
}

struct Tile {
    path: PathBuf,
    // Bundled covers already live in the atlas. Only their metadata is needed.
    bitmap: Option<Bitmap>,
    /// Native media dimensions reported by the decoder, not the tile canvas.
    size: [u32; 2],
    /// Total clip length reported by the decoder, when it is known.
    duration: Option<Duration>,
}

#[derive(Default)]
struct Cache {
    rows: Vec<RowArt>,
    tiles: Vec<Tile>,
    // At most one decode in flight. Recheck the current viewport on completion.
    pending: Option<Arc<Path>>,
    failed: Vec<PathBuf>,
}

impl Thumbnails {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            glyph: video_glyph()?,
            covers: OnceCell::new(),
            cache: RefCell::default(),
            viewport_changed: Cell::new(true),
        })
    }

    // Decode before showing either owner-drawn view, never inside WM_DRAWITEM.
    pub(super) fn load_covers(&self) -> Result<()> {
        if self.covers.get().is_none() {
            let covers = load(include_bytes!("../assets/action-covers.png"))?;
            self.covers.get_or_init(|| covers);
        }
        Ok(())
    }

    pub(super) fn paint_poster(&self, dc: HDC, rectangle: RECT, kind: Thumbnail) {
        let covers = self
            .covers
            .get()
            .expect("action page loads its covers before paint");
        paint_bitmap(dc, rectangle, covers, kind.0 as i32);
    }

    /// Mirrors the visible library rows. The owned paths are only rebuilt when
    /// the row set or an imported source actually changes.
    pub(super) fn sync_actions<'a>(
        &self,
        actions: impl ExactSizeIterator<Item = &'a Action> + Clone,
    ) {
        let mut cache = self.cache.borrow_mut();
        if cache.rows.len() == actions.len()
            && cache
                .rows
                .iter()
                .zip(actions.clone())
                .all(|(row, action)| row.matches(action))
        {
            return;
        }
        self.viewport_changed.set(true);
        cache.rows.clear();
        cache.rows.extend(actions.map(RowArt::of));
    }

    /// Draws row `index`. Built-ins keep their bundled art; imported rows use a
    /// decoded first frame when available, else the video glyph. Painting never
    /// starts a decode.
    pub(super) fn paint_row(&self, dc: HDC, rectangle: RECT, index: usize) {
        let cache = self.cache.borrow();
        let glyph = &self.glyph;
        let bitmap = match cache.rows.get(index) {
            Some(row) => match row.bundled {
                Some(kind) => return self.paint_poster(dc, rectangle, kind),
                None => cache
                    .tiles
                    .iter()
                    .find(|tile| tile.path == row.path)
                    .and_then(|tile| tile.bitmap.as_ref())
                    .unwrap_or(glyph),
            },
            None => glyph,
        };
        paint_bitmap(dc, rectangle, bitmap, 0);
    }

    /// Media still missing for the rows currently on screen, one at a time so
    /// scrolling cannot accumulate work. Built-in rows are included so their
    /// duration is probed even though they keep the bundled art.
    pub(super) fn next_request(&self, range: Range<usize>, gallery: bool) -> Option<Arc<Path>> {
        let mut cache = self.cache.borrow_mut();
        if cache.pending.is_some() {
            return None;
        }
        let row = range
            .filter_map(|index| cache.rows.get(index))
            .find(|row| {
                !(gallery && row.bundled.is_some())
                    && !cache.tiles.iter().any(|tile| {
                        tile.path == row.path && (row.bundled.is_some() || tile.bitmap.is_some())
                    })
                    && !cache.failed.contains(&row.path)
            })?;
        let path = Arc::<Path>::from(row.path.as_path());
        cache.pending = Some(Arc::clone(&path));
        Some(path)
    }

    pub(super) fn needs_tile(&self, index: usize, path: &Path) -> bool {
        self.cache
            .borrow()
            .rows
            .get(index)
            .is_some_and(|row| row.bundled.is_none() && row.path == path)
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
        if cache.pending.as_deref() == Some(path) {
            cache.pending = None;
        }
        self.viewport_changed.set(true);
        let mut rows = cache.rows.iter().filter(|row| row.path == path);
        let only_bundled = rows.next().is_some_and(|row| row.bundled.is_some())
            && rows.all(|row| row.bundled.is_some());
        let bitmap = if only_bundled {
            None
        } else {
            let Some(bitmap) = still_bitmap(canvas, pixels) else {
                return false;
            };
            Some(bitmap)
        };
        cache.failed.retain(|failed| failed != path);
        let previous = cache.tiles.iter().find(|tile| tile.path == path);
        let known = if size[0] > 0 && size[1] > 0 {
            size
        } else {
            previous.map_or([0; 2], |tile| tile.size)
        };
        let duration = duration.or_else(|| previous.and_then(|tile| tile.duration));
        cache.tiles.retain(|tile| tile.path != path);
        cache.tiles.push(Tile {
            path: path.to_path_buf(),
            bitmap,
            size: known,
            duration,
        });
        if cache.tiles.len() > CACHE_TILES {
            cache.tiles.remove(0);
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

    pub(super) fn forget(&self, path: &Path) {
        let mut cache = self.cache.borrow_mut();
        cache.tiles.retain(|tile| tile.path != path);
        cache.failed.retain(|failed| failed != path);
        if cache.pending.as_deref() == Some(path) {
            cache.pending = None;
        }
        self.viewport_changed.set(true);
    }

    pub(super) fn pending(&self, path: &Arc<Path>) -> bool {
        // Removing and reimporting the same filename must not accept a stale frame.
        self.cache
            .borrow()
            .pending
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, path))
    }

    /// Remembers a failed decode so scrolling does not retry it every pass.
    pub(super) fn mark_failed(&self, path: &Path) {
        let mut cache = self.cache.borrow_mut();
        if cache.pending.as_deref() == Some(path) {
            cache.pending = None;
        }
        self.viewport_changed.set(true);
        if cache.failed.iter().any(|failed| failed == path) {
            return;
        }
        cache.failed.push(path.to_path_buf());
        if cache.failed.len() > FAILED_PATHS {
            cache.failed.remove(0);
        }
    }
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

fn paint_bitmap(dc: HDC, rectangle: RECT, bitmap: &Bitmap, cell: i32) {
    let available_width = rectangle.right - rectangle.left;
    let available_height = rectangle.bottom - rectangle.top;
    if available_width <= 0 || available_height <= 0 {
        return;
    }
    let width = available_width.min(available_height);
    let height = width;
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
            cell * bitmap.height,
            0,
            bitmap.height,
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
    use super::*;

    #[test]
    fn reimporting_same_name_discards_old_art_and_late_responses() {
        let thumbnails = Thumbnails::new().unwrap();
        let path = Path::new("dance.webm");
        thumbnails.cache.borrow_mut().rows.push(RowArt {
            path: path.into(),
            bundled: None,
        });
        let stale = thumbnails.next_request(0..1, true).unwrap();
        thumbnails.forget(path);
        let current = thumbnails.next_request(0..1, true).unwrap();
        assert!(!thumbnails.pending(&stale));
        assert!(thumbnails.pending(&current));
        assert!(thumbnails.store(
            path,
            1,
            &[0, 1, 2, 255],
            [320, 320],
            Some(Duration::from_secs(2))
        ));
        assert!(thumbnails.next_request(0..1, true).is_none());
        thumbnails.forget(path);
        assert_eq!(thumbnails.duration(path), None);
        assert_eq!(thumbnails.size(path), None);
        assert_eq!(thumbnails.next_request(0..1, true).as_deref(), Some(path));
    }

    #[test]
    fn gallery_requests_art_after_the_editor_cached_only_metadata_for_the_same_media() {
        let thumbnails = Thumbnails::new().unwrap();
        let path = Path::new("shared.webm");
        thumbnails.cache.borrow_mut().rows.push(RowArt {
            path: path.into(),
            bundled: Some(Thumbnail(0)),
        });
        let editor_request = thumbnails.next_request(0..1, false).unwrap();
        assert!(thumbnails.store(&editor_request, 1, &[0, 1, 2, 255], [1, 1], None));
        thumbnails.cache.borrow_mut().rows.push(RowArt {
            path: path.into(),
            bundled: None,
        });

        let gallery_request = thumbnails.next_request(1..2, true).unwrap();
        assert_eq!(gallery_request.as_ref(), path);
        assert!(thumbnails.store(&gallery_request, 1, &[0, 1, 2, 255], [1, 1], None));
        assert!(thumbnails.next_request(1..2, true).is_none());
    }

    #[test]
    fn bundled_covers_match_every_visible_builtin_action() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
        let catalog = crate::motion::Catalog::load(&manifest).unwrap();
        let atlas = image::load_from_memory_with_format(
            include_bytes!("../assets/action-covers.png"),
            image::ImageFormat::Png,
        )
        .unwrap();
        assert!(atlas.height() > 0);
        assert_eq!(
            atlas.width() % atlas.height(),
            0,
            "cover atlas must be a strip of square cells"
        );
        let cells = (atlas.width() / atlas.height()) as usize;
        let mut covered = Vec::new();
        for action in &catalog.actions {
            let Some(thumbnail) = bundled_of(action) else {
                assert!(action.internal() || action.id == "idle", "{}", action.id);
                continue;
            };
            covered.push(thumbnail.0);
        }
        covered.sort_unstable();
        assert_eq!(covered, (0..cells).collect::<Vec<_>>());
    }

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
