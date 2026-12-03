use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::{c_void, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr,
    rc::Rc,
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::Shell::{DragQueryFileW, HDROP},
};

use crate::{recycle_ui::Card, speech::Priority, window::Bitmap, Pet, Result};

pub(super) const MAX_ITEMS: usize = 30;
const TITLE: &str = "TB 姬文件回收";
/// Routed through `Pet::command`; outside the tray/menu and focus ranges.
pub(super) const CANCEL: u32 = 0x0c01;
pub(super) const CONFIRM: u32 = 0x0c02;

/// A dropped batch: the first [`MAX_ITEMS`] unique paths and how many further
/// unique paths the drop contained.
#[derive(Default)]
struct Batch {
    paths: Vec<PathBuf>,
    overflow: usize,
}

type PendingPaths = RefCell<Batch>;

extern "C" {
    fn tbji_recycle_register(
        window: HWND,
        receive: unsafe extern "C" fn(*mut c_void, HDROP) -> i32,
        context: *mut c_void,
        handle: *mut *mut c_void,
    ) -> i32;
    fn tbji_recycle_enable(handle: *mut c_void, enabled: i32);
    fn tbji_recycle_preview(handle: *mut c_void) -> i32;
    fn tbji_recycle_unregister(handle: *mut c_void);
    fn tbji_recycle_item(path: *const u16) -> i32;
}

pub(super) struct Receiver {
    handle: *mut c_void,
    paths: Rc<PendingPaths>,
    held: Batch,
    card: Card,
}

impl Receiver {
    pub(super) fn register(hwnd: HWND) -> io::Result<Self> {
        let paths = Rc::<PendingPaths>::default();
        let mut handle = ptr::null_mut();
        // The callback borrows the queue on this thread until unregister.
        let context = Rc::as_ptr(&paths).cast_mut().cast();
        let result = unsafe { tbji_recycle_register(hwnd, receive, context, &mut handle) };
        check_hresult(result)?;
        Ok(Self {
            handle,
            paths,
            held: Batch::default(),
            card: Card::default(),
        })
    }

    pub(super) fn enable(&self, enabled: bool) {
        unsafe { tbji_recycle_enable(self.handle, i32::from(enabled)) };
    }

    /// Count of items in a currently hovered drag, capped at [`MAX_ITEMS`].
    ///
    /// The OLE preview exposes a file count but no identities, so it cannot
    /// dedupe or count unique overflow; this stays count-only.
    fn count(&self) -> u32 {
        (unsafe { tbji_recycle_preview(self.handle) } as u32).min(MAX_ITEMS as u32)
    }

    fn take(&self) -> Batch {
        std::mem::take(&mut *self.paths.borrow_mut())
    }

    /// Keep the dropped batch while the modeless question is open.
    fn hold(&mut self, batch: Batch, now: Instant) {
        self.card.ask(batch.paths.len(), batch.overflow, now);
        self.held = batch;
    }

    fn release(&mut self) -> Batch {
        self.card.hide();
        std::mem::take(&mut self.held)
    }

    fn dismiss(&mut self) {
        self.card.hide();
        self.held = Batch::default();
    }

    pub(super) fn pending(&self) -> bool {
        self.card.pending()
    }

    fn showing(&self) -> bool {
        self.card.showing()
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.card.next()
    }

    /// Drops a forgotten question at its deadline so it stops holding paths;
    /// the card's expiry is what re-arms receiving.
    fn expired(&mut self, now: Instant) -> bool {
        let expired = self.card.expired(now);
        if expired {
            self.held = Batch::default();
        }
        expired
    }

    fn result(&mut self, succeeded: usize, failed: usize, overflow: usize, now: Instant) {
        self.card.result(succeeded, failed, overflow, now);
    }

    /// Card bounds and sprite for the current frame, or nothing while idle.
    pub(super) fn overlay(
        &mut self,
        body: RECT,
        area: RECT,
        dpi: u32,
        focus: Option<RECT>,
    ) -> io::Result<Option<(RECT, &Bitmap)>> {
        self.card.overlay(body, area, dpi, focus)
    }

    pub(super) fn hit(&self, point: POINT) -> Option<u32> {
        self.card.hit(point)
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        unsafe { tbji_recycle_unregister(self.handle) };
    }
}

/// Keeps the first [`MAX_ITEMS`] unique (ASCII case-insensitive) paths and
/// counts further unique paths as overflow, so duplicates are never reported
/// as rejected items.
fn collect(names: impl IntoIterator<Item = OsString>) -> Batch {
    let mut batch = Batch::default();
    let mut seen = HashSet::new();
    for name in names {
        let path = PathBuf::from(name);
        if !seen.insert(path.as_os_str().to_ascii_lowercase()) {
            continue;
        }
        if batch.paths.len() < MAX_ITEMS {
            batch.paths.push(path);
        } else {
            batch.overflow += 1;
        }
    }
    batch
}

unsafe extern "C" fn receive(context: *mut c_void, drop: HDROP) -> i32 {
    let pending = unsafe { &*context.cast::<PendingPaths>() };
    let mut queue = pending.borrow_mut();
    if !queue.paths.is_empty() {
        return 0;
    }

    let count = unsafe { DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0) };
    let mut index = 0;
    let mut buffer = Vec::new();
    let names = std::iter::from_fn(|| {
        while index < count {
            let current = index;
            index += 1;
            let size = unsafe { DragQueryFileW(drop, current, ptr::null_mut(), 0) };
            buffer.resize(size as usize + 1, 0);
            let copied = unsafe { DragQueryFileW(drop, current, buffer.as_mut_ptr(), size + 1) };
            if copied != 0 {
                return Some(OsString::from_wide(&buffer[..copied as usize]));
            }
        }
        None
    });
    *queue = collect(names);
    i32::from(!queue.paths.is_empty())
}

fn check_hresult(result: i32) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(result))
    } else {
        Ok(())
    }
}

fn validate(path: &Path) -> io::Result<()> {
    let mut components = path.components();
    let local_drive = matches!(components.next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_)));
    if !local_drive
        || !path.is_absolute()
        || path.file_name().is_none()
        || components.any(|component| component == Component::ParentDir)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "需要本地文件或文件夹的绝对路径",
        ));
    }
    Ok(())
}

fn recycle(path: &Path) -> io::Result<()> {
    validate(path)?;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    check_hresult(unsafe { tbji_recycle_item(path.as_ptr()) })
}

pub(super) fn summary(succeeded: usize, failed: usize, overflow: usize) -> String {
    let mut message = if failed == 0 {
        format!("{succeeded} 个项目已送入回收站。")
    } else {
        format!("已回收 {succeeded} 项，失败 {failed} 项。")
    };
    if overflow != 0 {
        message.push_str(&format!(
            "\n另有 {overflow} 个项目超出单次 {MAX_ITEMS} 项上限，未处理。"
        ));
    }
    message
}

impl Pet {
    pub(super) fn sync_recycle(&mut self) {
        // Losing acceptance (hide, click-through, follow, master off) drops a
        // pending question; the files stay where they are.
        if !self.accepts_recycle() && self.recycle.showing() {
            self.recycle.dismiss();
            self.dirty = true;
        }
        self.recycle
            .enable(self.accepts_recycle() && !self.recycle.pending());
    }

    /// Mirrors the live OLE preview count into `drop_count`, redrawing on change.
    /// `desktop_tick` wakes the pet and suspends edge peek while a preview or a
    /// question is active; this only owns the visible hint count.
    pub(super) fn refresh_drop_feedback(&mut self) {
        let now = Instant::now();
        if self.recycle.expired(now) {
            // A timed-out question is gone; clear the held batch (done by
            // `expired`) and re-arm OLE receiving.
            self.sync_recycle();
            self.dirty = true;
        }
        let count = if self.accepts_recycle() && !self.recycle.pending() {
            self.recycle.count()
        } else {
            0
        };
        if self.drop_count != count {
            self.drop_count = count;
            self.dirty = true;
        }
    }

    fn accepts_recycle(&self) -> bool {
        self.visible
            && !self.store.settings.click_through
            && !self.store.settings.follow_mouse
            && self.store.settings.recycle_drop_enabled
    }

    pub(super) fn handle_recycle(&mut self) -> Result<()> {
        // Drops are refused while the question is open, so a queued batch is
        // left untouched rather than silently replaced.
        if self.recycle.pending() {
            return Ok(());
        }
        let batch = self.recycle.take();
        if batch.paths.is_empty() || !self.accepts_recycle() {
            return Ok(());
        }
        let now = Instant::now();
        self.wake_idle(now);
        self.dirty |= self.desktop.peek.reset(now);
        if self.drop_count != 0 {
            self.drop_count = 0;
            self.dirty = true;
        }
        if self.store.settings.recycle_drop_skip_confirmation {
            self.recycle_paths(&batch, now)?;
        } else {
            self.recycle.hold(batch, now);
            self.dirty = true;
        }
        self.sync_recycle();
        Ok(())
    }

    /// Resolves the modeless question if one is open.
    pub(super) fn recycle_confirm(&mut self, confirmed: bool) -> Result<()> {
        // A click or key queued just before the deadline can dispatch after it:
        // expire first so timed-out paths are never recycled.
        let now = Instant::now();
        if self.recycle.expired(now) {
            self.sync_recycle();
            self.dirty = true;
            return Ok(());
        }
        if !self.recycle.pending() {
            return Ok(());
        }
        let batch = self.recycle.release();
        self.dirty = true;
        self.sync_recycle();
        if confirmed {
            self.recycle_paths(&batch, now)?;
        } else {
            self.say("好，文件留在原处。", now, Priority::Ambient)?;
        }
        Ok(())
    }

    fn recycle_paths(&mut self, batch: &Batch, now: Instant) -> Result<()> {
        let mut failed = 0;
        for path in &batch.paths {
            if let Err(error) = recycle(path) {
                failed += 1;
                eprintln!("无法将 {} 送入回收站：{error}", path.display());
            }
        }
        let succeeded = batch.paths.len() - failed;
        let message = summary(succeeded, failed, batch.overflow);
        match self.tray.notify(TITLE, &message) {
            Ok(()) => eprintln!("已向 Windows 提交回收结果：{message}"),
            Err(error) => eprintln!("{message} 通知提交失败：{error}"),
        }
        // The focus decision owns the speech bubble area; the result card keeps
        // the outcome visible without covering the three focus buttons.
        if self.focus_pending() {
            self.recycle.result(succeeded, failed, batch.overflow, now);
            self.dirty = true;
        }
        self.say(message, now, Priority::Notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_absolute_paths_with_a_name_are_recycled() {
        for path in [
            r"C:\Users\TB\Desktop\note.txt",
            r"D:\资料\文件夹",
            r"C:\a\b.txt",
        ] {
            assert!(validate(Path::new(path)).is_ok(), "{path}");
        }
        for path in [
            "note.txt",
            r"\note.txt",
            r"\\server\share\note.txt",
            r"C:\a\..\b.txt",
            r"C:\",
        ] {
            assert!(validate(Path::new(path)).is_err(), "{path}");
        }
    }

    #[test]
    fn batches_keep_the_cap_and_count_only_unique_overflow() {
        let fixture = |count: usize| {
            (0..count)
                .map(|index| OsString::from(format!(r"C:\fixture\{index}.txt")))
                .collect::<Vec<_>>()
        };

        let batch = collect(fixture(MAX_ITEMS));
        assert_eq!(batch.paths.len(), MAX_ITEMS);
        assert_eq!(batch.overflow, 0);

        let batch = collect(fixture(MAX_ITEMS + 1));
        assert_eq!(batch.paths.len(), MAX_ITEMS);
        assert_eq!(batch.overflow, 1);

        let mut names = fixture(MAX_ITEMS);
        names.push(OsString::from(r"C:\FIXTURE\0.TXT"));
        let batch = collect(names);
        assert_eq!(batch.paths.len(), MAX_ITEMS);
        assert_eq!(batch.overflow, 0, "duplicates are not overflow");

        let mut names = fixture(MAX_ITEMS - 1);
        names.push(OsString::from(r"C:\fixture\0.txt"));
        names.push(OsString::from(r"C:\fixture\last.txt"));
        let batch = collect(names);
        assert_eq!(batch.paths.len(), MAX_ITEMS);
        assert_eq!(batch.overflow, 0, "duplicates do not consume the cap");

        let mut names = fixture(MAX_ITEMS + 4);
        names.push(OsString::from(r"C:\fixture\0.txt"));
        names.push(OsString::from(r"C:\FIXTURE\1.TXT"));
        let batch = collect(names);
        assert_eq!(batch.paths.len(), MAX_ITEMS);
        assert_eq!(batch.overflow, 4);
    }

    #[test]
    fn summaries_match_result_counts() {
        assert_eq!(summary(2, 0, 0), "2 个项目已送入回收站。");
        assert_eq!(summary(1, 2, 0), "已回收 1 项，失败 2 项。");
        assert_eq!(summary(0, 1, 0), "已回收 0 项，失败 1 项。");
        assert_eq!(
            summary(MAX_ITEMS, 0, 5),
            "30 个项目已送入回收站。\n另有 5 个项目超出单次 30 项上限，未处理。"
        );
        assert_eq!(
            summary(1, 2, 3),
            "已回收 1 项，失败 2 项。\n另有 3 个项目超出单次 30 项上限，未处理。"
        );
    }
}
