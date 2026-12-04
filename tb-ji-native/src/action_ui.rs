use std::{
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::{action_pack, file_picker::Operation, panel, video::Frame, Pet, Result};

pub(super) const PACK_READY: u32 = WM_APP + 31;
enum PackOutcome {
    Imported(Vec<PathBuf>),
    Exported(usize),
}

type PackResult = Result<PackOutcome, String>;

struct PackJob {
    result: mpsc::Receiver<PackResult>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for PackJob {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pack: Option<PackJob>,
    preview_open: bool,
    pub(super) remove_pending: Option<usize>,
}

impl State {
    pub(super) fn pack_busy(&self) -> bool {
        self.pack.is_some()
    }
}

pub(super) fn is_field(field: i32) -> bool {
    panel::ACTION_BACKGROUNDS.iter().any(|(id, _)| *id == field)
        || matches!(
            field,
            panel::ACTION_PAGE
                | panel::ACTION_PAGE_IMPORT
                | panel::ACTION_SELECT
                | panel::ACTION_PREVIEW
                | panel::ACTION_APPLY
                | panel::ACTION_PACK_IN
                | panel::ACTION_PACK_OUT
                | panel::ACTION_REMOVE
                | panel::ACTION_REFERENCE
        )
}

impl Pet {
    fn imported_clips(&self) -> impl Iterator<Item = usize> + '_ {
        self.catalog
            .actions
            .iter()
            .enumerate()
            .filter_map(|(index, action)| (action.imported && !action.removed).then_some(index))
    }

    fn editable_clips(&self) -> impl Iterator<Item = usize> + '_ {
        self.catalog
            .actions
            .iter()
            .enumerate()
            .filter_map(|(index, action)| action.editable().then_some(index))
    }

    fn selected_action(&self) -> Option<usize> {
        let row = self.panel.as_ref()?.action_index()?;
        self.editable_clips().nth(row)
    }

    pub(super) fn refresh_actions(&self, preferred: Option<usize>) {
        let Some(panel) = &self.panel else {
            return;
        };
        if !panel.showing_actions() {
            return;
        }
        let selected = preferred
            .or_else(|| self.selected_action())
            .or_else(|| self.editable_clips().next());
        let mut row = None;
        let list: Vec<_> = self
            .editable_clips()
            .enumerate()
            .map(|(index, clip)| {
                if selected == Some(clip) {
                    row = Some(index);
                }
                let segments = std::iter::successors(Some(clip), |&current| {
                    let next = self.catalog.after(current);
                    (next != self.catalog.idle && next != current).then_some(next)
                })
                .take(self.catalog.actions.len())
                .count();
                (&self.catalog.actions[clip], segments)
            })
            .collect();
        panel.refresh_actions(&list, row, preferred.is_none());
        panel.action_busy(self.action_ui.pack_busy() || self.media.action_importing);
    }

    pub(super) fn action_preview_deadline(&self) -> Option<Instant> {
        let panel = self
            .panel
            .as_ref()
            .filter(|panel| panel.showing_actions())?;
        panel.preview.borrow().action_deadline()
    }

    fn stop_action_preview(&mut self) {
        if self.action_ui.preview_open {
            if let Some(panel) = &self.panel {
                panel
                    .preview
                    .borrow_mut()
                    .stop_action(&self.worker.requests);
            }
            self.action_ui.preview_open = false;
            self.dirty = true;
        }
    }

    pub(super) fn leave_action_preview(&mut self) {
        if self
            .panel
            .as_ref()
            .is_none_or(|panel| !panel.showing_actions())
        {
            self.stop_action_preview();
            self.clear_action_removal();
        }
    }

    pub(super) fn action_preview_finished(
        &mut self,
        id: u64,
        result: Result<Option<Frame>, String>,
        total: Option<Duration>,
    ) {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return;
        };
        let mut preview = panel.preview.borrow_mut();
        if preview.action_finished(id, result, total, &self.worker.requests) {
            self.dirty = true;
            let error = preview.action_error().map(str::to_owned);
            drop(preview);
            if let Some(error) = error {
                eprintln!("动作预览失败：{error}");
                self.set_media_status("动作预览失败。请确认视频仍可解码。".into());
            }
        }
    }

    pub(super) fn action_field(&mut self, field: i32) -> Result<()> {
        let panel = self
            .panel
            .as_ref()
            .expect("action controls belong to settings");
        if field == panel::ACTION_PAGE {
            self.leave_action_preview();
            self.refresh_actions(None);
            self.refresh_media();
            self.dirty = true;
            return Ok(());
        }
        if !panel.showing_actions() {
            return Ok(());
        }
        match field {
            panel::ACTION_SELECT => {
                self.clear_action_removal();
                self.stop_action_preview();
                self.refresh_actions(None);
            }
            id if id == panel::ACTION_REFERENCE
                || panel::ACTION_BACKGROUNDS
                    .iter()
                    .any(|(background, _)| *background == id) =>
            {
                if id != panel::ACTION_REFERENCE {
                    panel.select_action_background(id);
                }
                panel
                    .preview
                    .borrow_mut()
                    .set_action_style(panel.action_preview_style());
                self.dirty = true;
            }
            panel::ACTION_PREVIEW => {
                let playing = panel.preview.borrow().action_playing();
                if playing {
                    self.stop_action_preview();
                } else if let Some(clip) = self.selected_action() {
                    match panel.action_options() {
                        Ok(options) => {
                            let action = &self.catalog.actions[clip];
                            panel.preview.borrow_mut().start_action(
                                action,
                                &options,
                                panel.action_preview_style(),
                                &self.catalog.fallback,
                                &self.worker.requests,
                            )?;
                            self.action_ui.preview_open = true;
                            self.dirty = true;
                        }
                        Err(error) => self.set_media_status(error),
                    }
                }
            }
            _ if self.action_ui.pack_busy() || self.media.action_importing => {}
            panel::ACTION_PAGE_IMPORT => {
                self.clear_action_removal();
                self.media_field(panel::ACTION_IMPORT, 0)?;
            }
            panel::ACTION_APPLY if self.action_ui.remove_pending.is_some() => {
                let clip = self.clear_action_removal().unwrap();
                self.remove_action(clip);
            }
            panel::ACTION_APPLY => {
                if let Some(clip) = self.selected_action() {
                    let result = panel
                        .action_options()
                        .map_err(Into::into)
                        .and_then(|options| {
                            if self.catalog.actions[clip].imported {
                                self.catalog.update_imported(clip, options)
                            } else {
                                self.catalog.update_builtin(clip, options, &mut self.store)
                            }
                        });
                    match result {
                        Ok(()) => {
                            self.clear_successor();
                            if self
                                .displayed
                                .as_ref()
                                .is_some_and(|(shown, _)| *shown == Some(clip))
                            {
                                self.reanchor_to_edge()?;
                            }
                            self.refresh_peek_frame(Instant::now());
                            self.dirty = true;
                            self.refresh_actions(Some(clip));
                            self.set_media_status("已保存动作设置。".into());
                        }
                        Err(error) => self.set_media_status(format!("无法保存动作：{error}")),
                    }
                }
            }
            panel::ACTION_PACK_IN | panel::ACTION_PACK_OUT => {
                self.clear_action_removal();
                self.open_file_picker(Operation::Pack {
                    export: field == panel::ACTION_PACK_OUT,
                });
            }
            panel::ACTION_REMOVE => {
                if self.clear_action_removal().is_none() {
                    self.request_action_removal();
                }
            }
            _ => unreachable!("unexpected action field"),
        }
        Ok(())
    }

    fn clear_action_removal(&mut self) -> Option<usize> {
        let clip = self.action_ui.remove_pending.take()?;
        if let Some(panel) = &self.panel {
            panel.confirm_action_removal(false);
            self.refresh_media();
        }
        Some(clip)
    }

    fn request_action_removal(&mut self) {
        let Some(clip) = self
            .selected_action()
            .filter(|&clip| self.catalog.actions[clip].imported)
        else {
            return;
        };
        if self.clip_in_use(clip) {
            self.set_media_status("动作正在播放或接力中，结束后再移除。".into());
            return;
        }
        self.action_ui.remove_pending = Some(clip);
        self.panel.as_ref().unwrap().confirm_action_removal(true);
        self.refresh_media();
    }

    fn remove_action(&mut self, clip: usize) {
        if self.clip_in_use(clip) {
            self.set_media_status("动作正在播放或接力中，结束后再移除。".into());
            return;
        }
        self.stop_action_preview();
        let result = self.catalog.remove_imported(clip);
        let next = if result.is_ok() {
            self.imported_clips()
                .next()
                .or_else(|| self.editable_clips().next())
        } else {
            Some(clip)
        };
        self.refresh_actions(next);
        self.set_media_status(match result {
            Ok(()) => "已移除动作。".into(),
            Err(error) => format!("移除动作失败：{error}"),
        });
    }

    pub(super) fn start_pack_job(&mut self, path: PathBuf, export: bool) {
        let files = if export {
            self.imported_clips()
                .map(|clip| self.catalog.actions[clip].source.path.clone())
                .collect()
        } else {
            Vec::new()
        };
        let directory = self.store.action_dir();
        let import_catalog = (!export).then(|| self.catalog.clone());
        let hwnd = self.hwnd as usize;
        let (sender, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("pet-action-pack".into())
            .spawn(move || {
                let result = match import_catalog {
                    Some(catalog) => {
                        action_pack::import(&path, &directory, catalog).map(PackOutcome::Imported)
                    }
                    None => action_pack::export(&path, &files).map(PackOutcome::Exported),
                };
                let _ = sender.send(result.map_err(|error| error.to_string()));
                unsafe {
                    PostMessageW(hwnd as _, PACK_READY, 0, 0);
                }
            });
        match worker {
            Ok(worker) => {
                self.action_ui.pack = Some(PackJob {
                    result,
                    worker: Some(worker),
                });
                self.set_media_status(
                    if export {
                        "正在导出动作包…"
                    } else {
                        "正在导入动作包…"
                    }
                    .into(),
                );
            }
            Err(error) => self.set_media_status(format!("无法启动动作包操作：{error}")),
        }
    }

    pub(super) fn receive_action_pack(&mut self) {
        let Some(job) = &self.action_ui.pack else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("动作包任务提前结束".into()),
        };
        self.action_ui.pack = None;
        let status = match result {
            Ok(PackOutcome::Imported(paths)) => {
                let count = paths.len();
                let first = self.catalog.actions.len();
                for path in paths {
                    self.catalog.add_imported(path);
                }
                self.refresh_actions((count > 0).then_some(first));
                format!("已导入 {count} 个动作。")
            }
            Ok(PackOutcome::Exported(1)) => "已导出动作包。".into(),
            Ok(PackOutcome::Exported(count)) => format!("已分卷导出，共 {count} 个动作包。"),
            Err(error) => format!("动作包操作失败：{error}"),
        };
        self.set_media_status(status);
    }
}
