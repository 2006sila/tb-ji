use std::{
    cell::RefCell,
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

const MAX_ITEMS: usize = 30;
const TITLE: &str = "TB 姬文件回收";
/// Routed through `Pet::command`; outside the tray/menu and focus ranges.
pub(super) const CANCEL: u32 = 0x0c01;
pub(super) const CONFIRM: u32 = 0x0c02;
type PendingPaths = RefCell<Vec<PathBuf>>;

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
    held: Vec<PathBuf>,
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
            held: Vec::new(),
            card: Card::default(),
        })
    }

    pub(super) fn enable(&self, enabled: bool) {
        unsafe { tbji_recycle_enable(self.handle, i32::from(enabled)) };
    }

    /// Items a currently hovered drag would recycle; capped like [`receive`].
    fn count(&self) -> u32 {
        (unsafe { tbji_recycle_preview(self.handle) } as u32).min(MAX_ITEMS as u32)
    }

    fn take(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.paths.borrow_mut())
    }

    /// Keep the dropped batch while the modeless question is open.
    fn hold(&mut self, paths: Vec<PathBuf>) {
        self.card.ask(paths.len() as u32);
        self.held = paths;
    }

    fn release(&mut self) -> Vec<PathBuf> {
        self.card.hide();
        std::mem::take(&mut self.held)
    }

    fn dismiss(&mut self) {
        self.card.hide();
        self.held.clear();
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

    fn expired(&mut self, now: Instant) -> bool {
        self.card.expired(now)
    }

    fn result(&mut self, succeeded: usize, failed: usize, now: Instant) {
        self.card.result(succeeded, failed, now);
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

unsafe extern "C" fn receive(context: *mut c_void, drop: HDROP) -> i32 {
    let mut paths = unsafe { &*context.cast::<PendingPaths>() }.borrow_mut();
    if !paths.is_empty() {
        return 0;
    }

    let count = unsafe { DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0) };
    let mut buffer = Vec::new();
    for index in 0..count {
        let size = unsafe { DragQueryFileW(drop, index, ptr::null_mut(), 0) };
        buffer.resize(size as usize + 1, 0);
        let copied = unsafe { DragQueryFileW(drop, index, buffer.as_mut_ptr(), size + 1) };
        if copied == 0 {
            continue;
        }
        let path = OsString::from_wide(&buffer[..copied as usize]);
        if paths
            .iter()
            .any(|item| item.as_os_str().eq_ignore_ascii_case(&path))
        {
            continue;
        }
        paths.push(path.into());
        if paths.len() == MAX_ITEMS {
            break;
        }
    }
    i32::from(!paths.is_empty())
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

pub(super) fn summary(succeeded: usize, failed: usize) -> String {
    if failed == 0 {
        format!("{succeeded} 个项目已送入回收站。")
    } else {
        format!("已回收 {succeeded} 项，失败 {failed} 项。")
    }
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
        let paths = self.recycle.take();
        if paths.is_empty() || !self.accepts_recycle() {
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
            self.recycle_paths(&paths, now)?;
        } else {
            self.recycle.hold(paths);
            self.dirty = true;
        }
        self.sync_recycle();
        Ok(())
    }

    /// Resolves the modeless question. Returns whether one was open.
    pub(super) fn recycle_confirm(&mut self, confirmed: bool) -> Result<bool> {
        if !self.recycle.pending() {
            return Ok(false);
        }
        let paths = self.recycle.release();
        self.dirty = true;
        self.sync_recycle();
        let now = Instant::now();
        if confirmed {
            self.recycle_paths(&paths, now)?;
        } else {
            self.say("好，文件留在原处。", now, Priority::Ambient)?;
        }
        Ok(true)
    }

    fn recycle_paths(&mut self, paths: &[PathBuf], now: Instant) -> Result<()> {
        let mut failed = 0;
        for path in paths {
            if let Err(error) = recycle(path) {
                failed += 1;
                eprintln!("无法将 {} 送入回收站：{error}", path.display());
            }
        }
        let succeeded = paths.len() - failed;
        let message = summary(succeeded, failed);
        match self.tray.notify(TITLE, &message) {
            Ok(()) => eprintln!("已向 Windows 提交回收结果：{message}"),
            Err(error) => eprintln!("{message} 通知提交失败：{error}"),
        }
        // The focus decision owns the speech bubble area; the result card keeps
        // the outcome visible without covering the three focus buttons.
        if self.focus_pending() {
            self.recycle.result(succeeded, failed, now);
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
    fn summaries_match_result_counts() {
        assert_eq!(summary(2, 0), "2 个项目已送入回收站。");
        assert_eq!(summary(1, 2), "已回收 1 项，失败 2 项。");
        assert_eq!(summary(0, 1), "已回收 0 项，失败 1 项。");
    }
}
