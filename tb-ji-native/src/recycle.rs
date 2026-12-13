use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::{c_void, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr,
    rc::Rc,
    sync::mpsc::{self, TryRecvError},
    thread::{self, JoinHandle},
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::{
        Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE, VK_RETURN,
        },
        Shell::{DragQueryFileW, HDROP},
        WindowsAndMessaging::{PostMessageW, WM_NULL},
    },
};

use crate::{
    recycle_ui::Card,
    speech::Priority,
    window::{Bitmap, NotificationIcon},
    Pet, Result,
};

pub(super) const MAX_ITEMS: usize = 30;
const TITLE: &str = "TB 姬文件回收";
/// Routed through `Pet::command`; outside the tray/menu and focus ranges.
pub(super) const CANCEL: u32 = 0x0c01;
pub(super) const CONFIRM: u32 = 0x0c02;
pub(super) const CANCEL_REQUESTED: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 41;
const CANCEL_SHORTCUTS: [(i32, u16); 2] = [(0x7410, VK_ESCAPE), (0x7411, VK_RETURN)];

pub(super) fn is_cancel_shortcut(id: usize) -> bool {
    CANCEL_SHORTCUTS
        .iter()
        .any(|&(shortcut, _)| id == shortcut as usize)
}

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
    fn tbji_recycle_thread_init() -> i32;
    fn tbji_recycle_thread_uninit();
    fn tbji_recycle_item(path: *const u16) -> i32;
}

/// What one confirmed batch produced. Only the worker fills it in; only the
/// main thread turns it into notifications and cards.
struct Outcome {
    succeeded: usize,
    failed: usize,
    overflow: usize,
}

/// A confirmed batch running on its own STA thread. One job at a time keeps the
/// batch cap and the drop queue authoritative.
struct Job {
    outcome: mpsc::Receiver<Outcome>,
    thread: JoinHandle<()>,
    total: usize,
    overflow: usize,
}

pub(super) struct Receiver {
    hwnd: HWND,
    handle: *mut c_void,
    paths: Rc<PendingPaths>,
    held: Batch,
    cancel_shortcuts: [bool; 2],
    job: Option<Job>,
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
            hwnd,
            handle,
            paths,
            held: Batch::default(),
            cancel_shortcuts: [false; 2],
            job: None,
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

    /// Hands a confirmed batch to a dedicated STA thread and wakes the main
    /// loop with `WM_NULL` when it is done. COM is initialized inside the
    /// worker, so the shell never runs on the UI thread.
    fn start(&mut self, batch: Batch) -> io::Result<()> {
        debug_assert!(self.job.is_none(), "recycle batches never overlap");
        let total = batch.paths.len();
        let overflow = batch.overflow;
        let hwnd = self.hwnd as usize;
        let (sender, outcome) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("tbji-recycle".into())
            .spawn(move || {
                let outcome = match check_hresult(unsafe { tbji_recycle_thread_init() }) {
                    Ok(()) => {
                        let mut failed = 0;
                        for path in &batch.paths {
                            if let Err(error) = recycle(path) {
                                failed += 1;
                                eprintln!("无法将 {} 送入回收站：{error}", path.display());
                            }
                        }
                        unsafe { tbji_recycle_thread_uninit() };
                        Outcome {
                            succeeded: total - failed,
                            failed,
                            overflow,
                        }
                    }
                    Err(error) => {
                        eprintln!("无法初始化回收线程的 COM：{error}");
                        Outcome {
                            succeeded: 0,
                            failed: total,
                            overflow,
                        }
                    }
                };
                let _ = sender.send(outcome);
                unsafe { PostMessageW(hwnd as HWND, WM_NULL, 0, 0) };
            })?;
        self.job = Some(Job {
            outcome,
            thread,
            total,
            overflow,
        });
        Ok(())
    }

    /// A finished batch, if the worker has reported one.
    fn finished(&mut self) -> Option<Outcome> {
        let received = self.job.as_ref()?.outcome.try_recv();
        let outcome = match received {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => return Some(self.job.take().unwrap().wait()),
        };
        let job = self.job.take().unwrap();
        if job.thread.join().is_err() {
            eprintln!("回收线程异常终止");
        }
        Some(outcome)
    }

    /// Keep the dropped batch while the modeless question is open.
    fn hold(&mut self, batch: Batch, now: Instant) {
        self.card.ask(batch.paths.len(), batch.overflow, now);
        self.held = batch;
        // The drag source can keep keyboard focus after an OLE drop.
        for ((id, key), registered) in CANCEL_SHORTCUTS.into_iter().zip(&mut self.cancel_shortcuts)
        {
            *registered =
                unsafe { RegisterHotKey(self.hwnd, id, MOD_NOREPEAT, u32::from(key)) } != 0;
            if !*registered {
                eprintln!(
                    "无法注册文件回收取消键 {key}：{}",
                    io::Error::last_os_error()
                );
            }
        }
    }

    fn unregister_cancel_shortcuts(&mut self) {
        for ((id, _), registered) in CANCEL_SHORTCUTS.into_iter().zip(&mut self.cancel_shortcuts) {
            if std::mem::take(registered) && unsafe { UnregisterHotKey(self.hwnd, id) } == 0 {
                eprintln!(
                    "无法注销文件回收取消键 {id}：{}",
                    io::Error::last_os_error()
                );
            }
        }
    }

    fn release(&mut self) -> Batch {
        self.card.hide();
        self.unregister_cancel_shortcuts();
        std::mem::take(&mut self.held)
    }

    fn dismiss(&mut self) {
        self.card.hide();
        self.unregister_cancel_shortcuts();
        self.held = Batch::default();
    }

    /// True while a question is open or a confirmed batch is still being
    /// recycled. Both keep OLE receiving disabled, so batches never overlap.
    pub(super) fn pending(&self) -> bool {
        self.card.pending() || self.job.is_some()
    }

    /// True only while the confirmation card waits for an answer.
    fn asking(&self) -> bool {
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
            self.unregister_cancel_shortcuts();
        }
        expired
    }

    fn result(&mut self, succeeded: usize, failed: usize, overflow: usize, now: Instant) {
        self.card.result(succeeded, failed, overflow, now);
    }

    /// Leaving the focus decision releases the speech area back to ordinary
    /// bubbles. Only a result card that stood in for the bubble is dropped; an
    /// open confirmation question and a confirmed batch still running are kept.
    pub(super) fn dismiss_result(&mut self) {
        self.card.dismiss_result();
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

impl Job {
    /// Blocks until the batch reports. A worker that died before reporting is
    /// surfaced as a whole-batch failure instead of dropping confirmed paths.
    fn wait(self) -> Outcome {
        let outcome = match self.outcome.recv() {
            Ok(outcome) => outcome,
            Err(_) => {
                eprintln!("回收线程未返回结果，{} 个已确认项目状态未知", self.total);
                Outcome {
                    succeeded: 0,
                    failed: self.total,
                    overflow: self.overflow,
                }
            }
        };
        if self.thread.join().is_err() {
            eprintln!("回收线程异常终止");
        }
        outcome
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.unregister_cancel_shortcuts();
        // Exit waits for a confirmed batch and reports it on stderr because the
        // window is gone: an unfinished recycle is never silently abandoned.
        if let Some(job) = self.job.take() {
            eprintln!("程序退出，等待已确认的回收批次完成…");
            let outcome = job.wait();
            eprintln!(
                "退出时回收结果：{}",
                summary(outcome.succeeded, outcome.failed, outcome.overflow)
            );
        }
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
        if let Some(outcome) = self.recycle.finished() {
            let now = Instant::now();
            self.dirty = true;
            self.sync_recycle();
            self.report_recycle(outcome, now)?;
            return Ok(());
        }
        // Drops are refused while the question or a confirmed batch is active,
        // so a queued batch is left untouched rather than silently replaced.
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
            self.start_recycle(batch, now)?;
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
        if !self.recycle.asking() {
            return Ok(());
        }
        let batch = self.recycle.release();
        self.dirty = true;
        if confirmed {
            self.start_recycle(batch, now)?;
        } else {
            self.say("好，文件留在原处。", now, Priority::Ambient)?;
        }
        self.sync_recycle();
        Ok(())
    }

    fn start_recycle(&mut self, batch: Batch, now: Instant) -> Result<()> {
        let total = batch.paths.len();
        let overflow = batch.overflow;
        if let Err(error) = self.recycle.start(batch) {
            eprintln!("无法启动回收线程：{error}");
            return self.report_recycle(
                Outcome {
                    succeeded: 0,
                    failed: total,
                    overflow,
                },
                now,
            );
        }
        Ok(())
    }

    /// Main-thread completion: notifications, the focus-safe result card, and
    /// the spoken summary. Called only after the worker reports.
    fn report_recycle(&mut self, outcome: Outcome, now: Instant) -> Result<()> {
        let message = summary(outcome.succeeded, outcome.failed, outcome.overflow);
        // Overflow items were never processed, so they are as reportable as
        // failed ones; success is the only state that earns the plain icon.
        let clean = outcome.failed == 0 && outcome.overflow == 0;
        let icon = if clean {
            NotificationIcon::RecycleDone
        } else {
            NotificationIcon::RecycleWarning
        };
        self.play_event_logged(if clean {
            "recycle_done"
        } else {
            "recycle_warning"
        });
        match self.tray.notify(icon, TITLE, &message) {
            Ok(()) => eprintln!("已向 Windows 提交回收结果：{message}"),
            Err(error) => eprintln!("{message} 通知提交失败：{error}"),
        }
        // The focus decision owns the speech bubble area; the result card keeps
        // the outcome visible without covering the three focus buttons.
        if self.focus_pending() {
            self.recycle
                .result(outcome.succeeded, outcome.failed, outcome.overflow, now);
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

    #[test]
    fn a_worker_that_dies_without_reporting_fails_the_whole_batch() {
        let (sender, outcome) = mpsc::channel::<Outcome>();
        drop(sender);
        let job = Job {
            outcome,
            thread: thread::spawn(|| {}),
            total: 3,
            overflow: 2,
        };
        let outcome = job.wait();
        assert_eq!(
            (outcome.succeeded, outcome.failed, outcome.overflow),
            (0, 3, 2)
        );
    }
}
