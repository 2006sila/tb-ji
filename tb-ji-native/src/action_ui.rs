use std::{
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::{
    action_library::{self, Filter},
    action_pack,
    action_runtime::configured_sleep_clips,
    action_seam::PreviewClip,
    file_picker::Operation,
    motion::ActionOptions,
    panel,
    video::Frame,
    Pet, Result,
};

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
                | panel::ACTION_GROUP
                | panel::ACTION_SEAM
                | panel::ACTION_SEAM_PREV
                | panel::ACTION_SEAM_NEXT
                | panel::ACTION_QUERY
                | panel::ACTION_FILTER
                | panel::ACTION_FAVORITE
                | panel::ACTION_ENABLED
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

    fn library_clips(&self) -> impl Iterator<Item = usize> + '_ {
        self.catalog
            .actions
            .iter()
            .enumerate()
            .filter_map(|(index, action)| {
                (index != self.catalog.idle
                    && !action.removed
                    && !(action.imported && action.hidden))
                    .then_some(index)
            })
    }

    fn selected_action(&self) -> Option<usize> {
        let panel = self.panel.as_ref()?;
        panel.action_clip(panel.action_index()?)
    }

    /// The action currently loaded in the editor, which differs from the list
    /// row during an `LBN_SELCHANGE` notification.
    fn action_editor_target(&self) -> Option<usize> {
        let id = self.panel.as_ref()?.action_editor_id();
        self.catalog
            .actions
            .iter()
            .position(|action| !action.removed && action.id == id)
    }

    pub(super) fn refresh_actions(&mut self, preferred: Option<usize>) {
        let Some(panel) = &self.panel else {
            return;
        };
        if !panel.showing_actions() {
            return;
        }
        let previous = self.action_editor_target();
        let candidates: Vec<_> = self.library_clips().collect();
        let visible = action_library::visible(
            &self.catalog.actions,
            &candidates,
            &panel.action_query(),
            panel.action_filter(),
            &self.store.settings.action_library,
        );
        let visible_row = |clip| visible.iter().position(|&index| index == clip);
        let row = preferred
            .and_then(visible_row)
            .or_else(|| previous.and_then(visible_row))
            .or_else(|| (!visible.is_empty()).then_some(0));
        let selected = row.map(|row| visible[row]);
        let preserve_editor = preferred.is_none() || preferred != selected;
        if self.action_ui.remove_pending.is_some() && self.action_ui.remove_pending != selected {
            self.clear_action_removal();
        }
        if previous != selected {
            self.stop_action_preview();
        }
        let panel = self.panel.as_ref().unwrap();
        let list: Vec<_> = visible
            .iter()
            .copied()
            .map(|clip| {
                let segments = std::iter::successors(Some(clip), |&current| {
                    let next = self.catalog.after(current);
                    (next != self.catalog.idle && next != current).then_some(next)
                })
                .take(self.catalog.actions.len())
                .count();
                (&self.catalog.actions[clip], segments)
            })
            .collect();
        panel.refresh_actions(
            &list,
            row,
            preserve_editor,
            self.imported_clips().next().is_some(),
        );
        panel.set_library_clips(visible);
        self.refresh_library_selection();
        panel.action_busy(self.action_ui.pack_busy() || self.media.action_importing);
        self.refresh_action_successors(previous, preserve_editor);
    }

    /// Selection-only refresh: the rows and their scroll position stay as they
    /// are, only the editor and preview target move to the clicked action.
    fn refresh_action_selection(&self) {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return;
        };
        let previous = self.action_editor_target();
        let selected = panel
            .action_index()
            .and_then(|row| panel.action_clip(row).map(|clip| (row, clip)));
        panel.select_action(
            selected.map(|(_, clip)| &self.catalog.actions[clip]),
            selected.map(|(row, _)| row),
            true,
        );
        panel.action_busy(self.action_ui.pack_busy() || self.media.action_importing);
        self.refresh_library_selection();
        self.refresh_action_successors(previous, true);
    }

    pub(super) fn record_library_play(&mut self, clip: usize) {
        let action = &self.catalog.actions[clip];
        if clip != self.catalog.idle && self.store.settings.action_library.mark_recent(&action.id) {
            self.changed();
            if self.panel.as_ref().is_some_and(|panel| {
                panel.showing_actions() && panel.action_filter() == Filter::Recent
            }) {
                self.refresh_actions(None);
            }
        }
    }

    pub(super) fn refresh_library_selection(&self) {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return;
        };
        let selected = self
            .selected_action()
            .map(|clip| &self.catalog.actions[clip]);
        let favorite = selected
            .is_some_and(|action| self.store.settings.action_library.is_favorite(&action.id));
        panel.set_action_details(selected);
        panel.set_action_favorite(favorite);
    }

    /// Restore the live or cached successor by ID when rebuilding the picker.
    fn refresh_action_successors(&self, previous: Option<usize>, preserve: bool) {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return;
        };
        let Some(clip) = self.selected_action() else {
            panel.set_action_successors(&[], None);
            return;
        };
        let action = &self.catalog.actions[clip];
        let selected = if preserve && previous == Some(clip) {
            panel.action_successor()
        } else {
            panel
                .draft_action_successor(&action.id)
                .unwrap_or_else(|| action.options.next.clone())
        };
        panel.set_action_successors(
            &self.successor_choices(clip, selected.as_deref()),
            selected.as_deref(),
        );
    }

    fn successor_choices(
        &self,
        clip: usize,
        selected: Option<&str>,
    ) -> Vec<(Option<String>, String)> {
        let mut choices: Vec<(Option<String>, String)> = vec![(None, "（不接续）".to_string())];
        let bindings = &self.catalog.bindings;
        if bindings.sleep.is_some_and(|sleep| sleep.contains(&clip))
            || bindings.wander == Some(clip)
            || bindings.drag == Some(clip)
            || bindings.work_done == Some(clip)
        {
            return choices;
        }
        for (index, action) in self.catalog.actions.iter().enumerate() {
            if index == clip
                || action.removed
                || (action.imported && action.hidden && selected != Some(action.id.as_str()))
                || bindings.sleep.is_some_and(|sleep| sleep.contains(&index))
                || self.chain_reaches(index, clip)
            {
                continue;
            }
            choices.push((
                Some(action.id.clone()),
                format!("{}（{}）", action.label, action.id),
            ));
        }
        choices
    }

    fn chain_reaches(&self, start: usize, target: usize) -> bool {
        let mut current = start;
        for _ in 0..self.catalog.actions.len() {
            if current == target {
                return true;
            }
            let Some(next) = self.catalog.actions[current].options.next.as_deref() else {
                return false;
            };
            let Some(index) = self
                .catalog
                .actions
                .iter()
                .position(|action| !action.removed && action.id == next)
            else {
                return false;
            };
            current = index;
        }
        true
    }

    pub(super) fn action_preview_deadline(&self) -> Option<Instant> {
        let panel = self
            .panel
            .as_ref()
            .filter(|panel| panel.showing_actions())?;
        panel.preview.borrow().action_deadline()
    }

    fn stop_action_preview(&mut self) {
        let stopped = self.panel.as_ref().is_some_and(|panel| {
            panel
                .preview
                .borrow_mut()
                .stop_previews(&self.worker.requests)
        });
        if stopped {
            self.dirty = true;
            self.show_seam_status(false);
        }
        self.refresh_seam_nav();
    }

    fn refresh_seam_nav(&self) {
        if let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) {
            panel.refresh_seam_nav();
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
            let error = preview
                .action_error()
                .or_else(|| preview.seam_error())
                .map(str::to_owned);
            drop(preview);
            self.refresh_seam_nav();
            if let Some(error) = error {
                eprintln!("动作预览失败：{error}");
                self.set_media_status("动作预览失败。请确认视频仍可解码。".into());
            }
        }
    }

    pub(super) fn action_field(&mut self, field: i32) -> Result<()> {
        if field == panel::ACTION_APPLY
            && self
                .panel
                .as_ref()
                .is_some_and(|panel| panel.preview.borrow().seam_active())
        {
            self.stop_action_preview();
        }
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
                self.refresh_action_selection();
            }
            panel::ACTION_QUERY | panel::ACTION_FILTER => {
                self.clear_action_removal();
                self.stop_action_preview();
                self.refresh_actions(None);
                self.dirty = true;
            }
            panel::ACTION_FAVORITE => {
                if let Some(clip) = self.selected_action() {
                    let action = &self.catalog.actions[clip];
                    if self
                        .store
                        .settings
                        .action_library
                        .toggle_favorite(&action.id)
                    {
                        self.changed();
                        self.refresh_actions(None);
                    }
                }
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
                if panel.preview.borrow().action_playing() {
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
                            self.refresh_seam_nav();
                            self.show_seam_status(false);
                            self.dirty = true;
                        }
                        Err(error) => self.set_media_status(error),
                    }
                }
            }
            _ if self.action_ui.pack_busy() || self.media.action_importing => {}
            panel::ACTION_ENABLED => {
                if let Some(clip) = self.action_editor_target() {
                    let enabled = panel.action_enabled();
                    match self.catalog.set_enabled(clip, enabled, &mut self.store) {
                        Ok(()) => {
                            if !enabled {
                                self.stop_disabled_action(clip)?;
                            }
                            self.reconsider_sleep_action(clip);
                            self.refresh_actions(None);
                            let status = if enabled {
                                "已启用动作。"
                            } else {
                                "已停用动作。"
                            };
                            self.set_media_status(status.into());
                        }
                        Err(error) => {
                            panel.set_action_enabled(self.catalog.actions[clip].enabled());
                            self.set_media_status(format!("无法保存动作启用状态：{error}"));
                        }
                    }
                }
            }
            panel::ACTION_GROUP => self.start_group_preview(),
            panel::ACTION_SEAM => self.toggle_seam_preview(),
            panel::ACTION_SEAM_PREV => self.step_seam(-1),
            panel::ACTION_SEAM_NEXT => self.step_seam(1),
            panel::ACTION_PAGE_IMPORT => {
                self.clear_action_removal();
                self.media_field(panel::ACTION_IMPORT, 0)?;
            }
            panel::ACTION_APPLY if self.action_ui.remove_pending.is_some() => {
                let clip = self.clear_action_removal().unwrap();
                if self.selected_action() == Some(clip) {
                    self.remove_action(clip);
                } else {
                    self.set_media_status("当前选中的动作已变更，请重新发起移除。".into());
                }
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
                            self.discard_action_draft(clip);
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

    fn render_options(options: &ActionOptions) -> ActionOptions {
        ActionOptions {
            foot: options.foot,
            scale: options.scale,
            no_mirror: options.no_mirror,
            ..ActionOptions::default()
        }
    }

    fn next_clip(&self, id: Option<&str>) -> usize {
        id.and_then(|id| self.catalog.index_by_id(id))
            .unwrap_or(self.catalog.idle)
    }

    fn preview_chain(&self, start: usize, draft_next: Option<&str>) -> Vec<usize> {
        if draft_next.is_none() {
            if let Some(group) = self.sleep_preview_group(start) {
                return group.to_vec();
            }
        }
        let mut chain = vec![start];
        if start == self.catalog.idle {
            return chain;
        }
        let mut current = start;
        for _ in 0..self.catalog.actions.len() {
            let next = if current == start {
                self.next_clip(draft_next)
            } else {
                self.catalog.after(current)
            };
            if next == current || chain.contains(&next) {
                break;
            }
            chain.push(next);
            current = next;
            if current == self.catalog.idle {
                break;
            }
        }
        chain
    }

    fn sleep_preview_group(&self, start: usize) -> Option<[usize; 3]> {
        configured_sleep_clips(&self.catalog, |group| group[0] == start).or(self
            .catalog
            .bindings
            .sleep
            .filter(|group| group[0] == start))
    }

    fn group_preview_data(
        &self,
    ) -> std::result::Result<Option<(Vec<PreviewClip>, (u8, bool))>, String> {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return Ok(None);
        };
        let Some(clip) = self.selected_action() else {
            return Ok(None);
        };
        let draft = panel.action_options()?;
        let style = panel.action_preview_style();
        let clips = self
            .preview_chain(clip, draft.next.as_deref())
            .into_iter()
            .enumerate()
            .map(|(index, current)| {
                let action = &self.catalog.actions[current];
                let options = if index == 0 { &draft } else { &action.options };
                PreviewClip {
                    source: action.source.clone(),
                    options: Self::render_options(options),
                }
            })
            .collect();
        Ok(Some((clips, style)))
    }

    fn start_group_preview(&mut self) {
        let group_playing = self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.preview.borrow().action_group_playing());
        if group_playing {
            self.stop_action_preview();
            self.dirty = true;
            return;
        }
        match self.group_preview_data() {
            Ok(Some((clips, style))) => {
                self.stop_action_preview();
                let result = self.panel.as_ref().map(|panel| {
                    panel.preview.borrow_mut().start_group(
                        &clips,
                        style,
                        &self.catalog.fallback,
                        &self.worker.requests,
                    )
                });
                match result {
                    Some(Ok(())) => {
                        self.dirty = true;
                    }
                    Some(Err(error)) => self.set_media_status(format!("无法预览动作组：{error}")),
                    None => {}
                }
                self.refresh_seam_nav();
            }
            Ok(None) => {}
            Err(error) => self.set_media_status(error),
        }
    }

    fn seam_preview_data(
        &self,
    ) -> std::result::Result<Option<(PreviewClip, PreviewClip, (u8, bool))>, String> {
        let Some(panel) = self.panel.as_ref().filter(|panel| panel.showing_actions()) else {
            return Ok(None);
        };
        let Some(clip) = self.selected_action() else {
            return Ok(None);
        };
        let draft = panel.action_options()?;
        let style = panel.action_preview_style();
        let a = &self.catalog.actions[clip];
        let next = if draft.next.is_none() {
            self.sleep_preview_group(clip)
                .map_or(self.catalog.idle, |group| group[1])
        } else {
            self.next_clip(draft.next.as_deref())
        };
        let b = &self.catalog.actions[next];
        Ok(Some((
            PreviewClip {
                source: a.source.clone(),
                options: Self::render_options(&draft),
            },
            PreviewClip {
                source: b.source.clone(),
                options: Self::render_options(&b.options),
            },
            style,
        )))
    }

    fn toggle_seam_preview(&mut self) {
        let active = self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.preview.borrow().seam_active());
        self.stop_action_preview();
        if active {
            self.dirty = true;
            return;
        }
        match self.seam_preview_data() {
            Ok(Some((a, b, style))) => {
                let result = self.panel.as_ref().map(|panel| {
                    panel
                        .preview
                        .borrow_mut()
                        .start_seam(a, b, style, &self.worker.requests)
                });
                match result {
                    Some(Ok(())) => {
                        self.dirty = true;
                    }
                    Some(Err(error)) => self.set_media_status(format!("无法打开接缝对比：{error}")),
                    None => {}
                }
                self.refresh_seam_nav();
            }
            Ok(None) => {}
            Err(error) => self.set_media_status(error),
        }
    }

    fn step_seam(&mut self, delta: i32) {
        let stepped = self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.preview.borrow_mut().seam_step(delta));
        if stepped {
            self.show_seam_status(true);
            self.dirty = true;
        }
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
        let status = match self.catalog.remove_imported(clip) {
            Ok(()) => {
                let next = self
                    .imported_clips()
                    .next()
                    .or_else(|| self.library_clips().next());
                self.refresh_actions(next);
                self.discard_action_draft(clip);
                "已移除动作。".into()
            }
            Err(error) => format!("移除动作失败：{error}"),
        };
        self.set_media_status(status);
    }

    fn discard_action_draft(&self, clip: usize) {
        self.panel
            .as_ref()
            .unwrap()
            .discard_action_draft(&self.catalog.actions[clip].id);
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
            Ok(PackOutcome::Imported(paths)) if paths.is_empty() => {
                "动作已存在，无需重复导入。".into()
            }
            Ok(PackOutcome::Imported(paths)) => {
                let count = paths.len();
                let first = self.catalog.actions.len();
                for path in paths {
                    self.catalog.add_imported(path);
                }
                if let Err(error) = self
                    .catalog
                    .reconcile_bundled_sleep(&self.store.settings.builtin_actions)
                {
                    eprintln!("无法核对重复的睡眠素材：{error}");
                }
                self.refresh_actions(Some(first));
                format!("已导入 {count} 个动作。")
            }
            Ok(PackOutcome::Exported(1)) => "已导出动作包。".into(),
            Ok(PackOutcome::Exported(count)) => format!("已分卷导出，共 {count} 个动作包。"),
            Err(error) => format!("动作包操作失败：{error}"),
        };
        self.set_media_status(status);
    }
}
