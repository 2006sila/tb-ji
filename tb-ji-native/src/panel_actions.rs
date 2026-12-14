use super::*;

impl Panel {
    pub(crate) fn action_query(&self) -> String {
        self.text(ACTION_QUERY)
    }

    pub(super) fn search_changed(&self, previous: &RefCell<(String, usize)>) -> bool {
        let search = (
            self.action_query(),
            self.combo_index(ACTION_FILTER).unwrap(),
        );
        let mut saved = previous.borrow_mut();
        let changed = *saved != search;
        *saved = search;
        changed
    }

    pub(crate) fn action_filter(&self) -> crate::action_library::Filter {
        crate::action_library::Filter::from_index(self.combo_index(ACTION_FILTER).unwrap_or(0))
    }

    pub(crate) fn set_library_clips(&self, clips: Vec<usize>) {
        let mut old = self.action_clips.borrow_mut();
        if *old != clips {
            *old = clips;
            unsafe { InvalidateRect(self.item(ACTION_SELECT), ptr::null(), 0) };
        }
    }

    pub(crate) fn action_clip(&self, row: usize) -> Option<usize> {
        self.action_clips.borrow().get(row).copied()
    }

    pub(crate) fn set_action_favorite(&self, favorite: bool) {
        let label = if favorite { "取消收藏" } else { "收藏" };
        let button = self.item(ACTION_FAVORITE);
        unsafe {
            SetWindowTextW(button, window::wide(label).as_ptr());
            InvalidateRect(button, ptr::null(), 0);
        }
    }

    fn thumbnail_range(&self, gallery: bool) -> std::ops::Range<usize> {
        if gallery {
            self.gallery_range()
        } else {
            let list = self.item(ACTION_SELECT);
            unsafe {
                let count = SendMessageW(list, LB_GETCOUNT, 0, 0).max(0) as usize;
                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
                let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as u32;
                let mut rc = RECT::default();
                GetClientRect(list, &mut rc);
                top..count.min(top + (rc.bottom.max(0) as u32).div_ceil(height) as usize)
            }
        }
    }

    pub(crate) fn schedule_thumbnails(&self, worker: &crate::video::Worker) {
        if !self.thumbnails.viewport_changed.replace(false) {
            return;
        }
        let gallery = self.current_page() == gallery::PAGE;
        if !(gallery || self.showing_actions()) || unsafe { IsIconic(self.hwnd) } != 0 {
            return;
        }
        let range = self.thumbnail_range(gallery);
        if let Some(path) = self.thumbnails.next_request(range, gallery) {
            if !worker.thumbnail(path.clone()) {
                eprintln!("缩略图解码线程已停止");
                self.thumbnails.mark_failed(&path);
            }
        }
    }

    pub(crate) fn forget_thumbnail(&self, path: &std::path::Path) {
        self.thumbnails.forget(path);
    }

    pub(crate) fn awaiting_thumbnail(&self, path: &std::sync::Arc<std::path::Path>) -> bool {
        self.thumbnails.pending(path)
    }

    pub(crate) fn store_library_thumbnail(
        &self,
        path: &std::path::Path,
        result: Result<crate::video::ClipThumbnail, String>,
    ) {
        match result {
            Ok(thumb)
                if self.thumbnails.store(
                    path,
                    thumb.frame.canvas,
                    &thumb.frame.pixels,
                    thumb.size,
                    thumb.duration,
                ) =>
            {
                let gallery = self.current_page() == gallery::PAGE;
                if gallery || self.showing_actions() {
                    for (slot, index) in self.thumbnail_range(gallery).enumerate() {
                        if !self.thumbnails.needs_tile(index, path) {
                            continue;
                        }
                        unsafe {
                            if gallery {
                                InvalidateRect(
                                    self.item(gallery::FIRST + slot as i32),
                                    ptr::null(),
                                    0,
                                );
                            } else {
                                let list = self.item(ACTION_SELECT);
                                let mut rect = RECT::default();
                                if SendMessageW(
                                    list,
                                    LB_GETITEMRECT,
                                    index,
                                    &mut rect as *mut _ as isize,
                                ) != LB_ERR as isize
                                {
                                    InvalidateRect(list, &rect, 0);
                                }
                            }
                        }
                    }
                }
            }
            Ok(_) => self.thumbnails.mark_failed(path),
            Err(error) => {
                eprintln!("无法解码动作缩略图：{error}");
                self.thumbnails.mark_failed(path);
            }
        }
    }

    pub(crate) fn set_action_details(&self, action: Option<&crate::motion::Action>) {
        let details = action.map(|action| {
            let path = &action.source.path;
            let duration = self.thumbnails.duration(path);
            let speed = self.action_speed();
            if let Some(original) = duration.filter(|_| speed != 100) {
                return crate::action_library::format_duration(crate::motion::playback_duration(
                    original, speed,
                ));
            }
            crate::action_library::format_clip(
                self.thumbnails.size(path).unwrap_or(action.source.canvas),
                duration,
            )
        });
        unsafe {
            SetWindowTextW(
                self.item(pages::ACTION_PREVIEW_NAME),
                window::wide(details.as_deref().unwrap_or("")).as_ptr(),
            );
        }
    }

    pub(crate) fn action_editor_id(&self) -> String {
        self.text(ACTION_ID)
    }

    pub fn action_index(&self) -> Option<usize> {
        usize::try_from(unsafe { SendMessageW(self.item(ACTION_SELECT), LB_GETCURSEL, 0, 0) }).ok()
    }

    pub fn refresh_actions(
        &self,
        actions: &[(&crate::motion::Action, usize)],
        selected: Option<usize>,
        preserve_editor: bool,
        has_imported: bool,
    ) {
        let list = self.item(ACTION_SELECT);
        self.thumbnails
            .sync_actions(actions.iter().map(|&(action, _)| action));
        self.sync_action_rows(list, actions, selected);
        let action = selected.map(|index| actions[index].0);
        self.show_action(action, has_imported, preserve_editor);
    }

    /// Moves the action selection and reloads the editor's target without
    /// touching the list rows or their scroll position.
    pub(crate) fn select_action(
        &self,
        action: Option<&crate::motion::Action>,
        selected: Option<usize>,
        preserve_editor: bool,
    ) {
        select_action_row(self.item(ACTION_SELECT), selected);
        let (_, has_imported) = self.action_imported.get();
        self.show_action(action, has_imported, preserve_editor);
    }

    pub(super) fn show_action(
        &self,
        action: Option<&crate::motion::Action>,
        has_imported: bool,
        preserve_editor: bool,
    ) {
        self.preview
            .borrow_mut()
            .set_poster(action.and_then(thumbnails::bundled_of));
        self.action_imported
            .set((action.is_some_and(|action| action.imported), has_imported));
        self.action_editable
            .set(action.is_some_and(crate::motion::Action::editable));
        self.set_action_enabled(action.is_some_and(crate::motion::Action::enabled));
        let id = action.map(|action| action.id.as_str());
        let current_id = self.text(ACTION_ID);
        let same_target = id.is_some_and(|id| current_id == id);
        if preserve_editor && same_target {
            self.action_busy(self.action_busy.get());
            return;
        }
        if !current_id.is_empty() && !same_target {
            self.capture_action_draft(&current_id);
        }
        if same_target {
            if let Some(id) = id {
                self.discard_action_draft(id);
            }
        }
        let draft = id.and_then(|id| self.action_draft(id));
        if let (Some(id), Some(draft)) = (id, draft) {
            unsafe { SetWindowTextW(self.item(ACTION_ID), window::wide(id).as_ptr()) };
            self.restore_action_draft(&draft);
            self.action_busy(self.action_busy.get());
            return;
        }
        let options = action.map(|action| &action.options);
        let label = action.and_then(|action| {
            if action.imported {
                action.options.label.as_deref()
            } else {
                Some(action.label.as_str())
            }
        });
        let foot = options.and_then(|options| options.foot);
        let scale = options.map(|options| options.scale.to_string());
        let weight = options.map(|options| options.weight.to_string());
        self.set_action_speed(options.map_or(100, |o| o.speed_percent));
        let foot_x = foot.map(|[x, _]| x.to_string());
        let foot_y = foot.map(|[_, y]| y.to_string());
        let trigger = options.and_then(|options| {
            ACTION_TRIGGERS
                .iter()
                .position(|(trigger, _)| *trigger == options.trigger)
        });
        unsafe {
            for (field, value) in [
                (ACTION_ID, id),
                (ACTION_LABEL, label),
                (ACTION_FOOT_X, foot_x.as_deref()),
                (ACTION_FOOT_Y, foot_y.as_deref()),
                (ACTION_SCALE, scale.as_deref()),
                (ACTION_WEIGHT, weight.as_deref()),
            ] {
                SetWindowTextW(self.item(field), window::wide(value.unwrap_or("")).as_ptr());
            }
            SendMessageW(
                self.item(ACTION_TRIGGER),
                CB_SETCURSEL,
                trigger.unwrap_or(usize::MAX),
                0,
            );
            SendMessageW(
                self.item(ACTION_NO_MIRROR),
                BM_SETCHECK,
                usize::from(options.is_some_and(|options| options.no_mirror)),
                0,
            );
        }
        self.action_busy(self.action_busy.get());
    }

    /// Mirrors the catalog into the owner-draw list box. A pure selection change
    /// touches no rows; a renamed row is replaced at its index; only a changed
    /// row count resets the content. The scroll offset survives a rebuild unless
    /// the selected row would be left off the visible page.
    fn sync_action_rows(
        &self,
        list: HWND,
        actions: &[(&crate::motion::Action, usize)],
        selected: Option<usize>,
    ) {
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) }.max(0) as usize;
        let cached_len = self.action_rows.borrow().len();
        if count == actions.len() && cached_len == actions.len() {
            let mut cached = self.action_rows.borrow_mut();
            let mut changed = false;
            for (index, &(action, segments)) in actions.iter().enumerate() {
                let old = &cached[index];
                let relabel = old.label != action.label
                    || old.imported != action.imported
                    || old.segments != segments
                    || old.trigger != action.options.trigger
                    || old.disabled != action.options.disabled;
                if !relabel {
                    continue;
                }
                changed = true;
                replace_action_row(list, index, &action_label(action, segments));
                let old = &mut cached[index];
                old.label = action.label.clone();
                old.imported = action.imported;
                old.segments = segments;
                old.trigger = action.options.trigger;
                old.disabled = action.options.disabled;
            }
            drop(cached);
            if changed {
                unsafe { InvalidateRect(list, ptr::null(), 0) };
            }
            select_action_row(list, selected);
            return;
        }
        unsafe {
            let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            // WM_SETREDRAW(TRUE) also sets WS_VISIBLE. Keep hidden lists hidden.
            let visible_list = IsWindowVisible(list) != 0;
            if visible_list {
                SendMessageW(list, WM_SETREDRAW, 0, 0);
            }
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            SendMessageW(list, LB_INITSTORAGE, actions.len(), 0);
            for &(action, segments) in actions {
                let label = window::wide(&action_label(action, segments));
                SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
            }
            SendMessageW(list, LB_SETCURSEL, selected.unwrap_or(usize::MAX), 0);
            let mut area = RECT::default();
            GetClientRect(list, &mut area);
            let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
            let visible = ((area.bottom - area.top) / height).max(1) as usize;
            SendMessageW(
                list,
                LB_SETTOPINDEX,
                restored_top(top, selected, actions.len(), visible),
                0,
            );
            if visible_list {
                SendMessageW(list, WM_SETREDRAW, 1, 0);
                InvalidateRect(list, ptr::null(), 0);
            }
        }
        *self.action_rows.borrow_mut() = actions
            .iter()
            .map(|&(action, segments)| ActionRow {
                label: action.label.clone(),
                imported: action.imported,
                segments,
                trigger: action.options.trigger,
                disabled: action.options.disabled,
            })
            .collect();
    }

    pub(crate) fn set_action_successors(
        &self,
        choices: &[(Option<String>, String)],
        selected: Option<&str>,
    ) {
        let combo = self.item(ACTION_NEXT);
        let mut ids = self.action_successors.borrow_mut();
        ids.clear();
        unsafe { SendMessageW(combo, CB_RESETCONTENT, 0, 0) };
        for (id, label) in choices {
            add_combo_text(combo, label);
            ids.push(id.clone());
        }
        let row = ids
            .iter()
            .position(|id| id.as_deref() == selected)
            .unwrap_or(0);
        unsafe { SendMessageW(combo, CB_SETCURSEL, row, 0) };
    }

    pub(crate) fn action_successor(&self) -> Option<String> {
        let row = self.combo_index(ACTION_NEXT)?;
        self.action_successors.borrow()[row].clone()
    }

    pub(super) fn action_draft(&self, id: &str) -> Option<ActionDraft> {
        self.action_drafts.borrow().get(id).cloned()
    }

    pub(super) fn editor_draft(&self) -> ActionDraft {
        ActionDraft {
            label: self.text(ACTION_LABEL),
            foot_x: self.text(ACTION_FOOT_X),
            foot_y: self.text(ACTION_FOOT_Y),
            scale: self.text(ACTION_SCALE),
            weight: self.text(ACTION_WEIGHT),
            speed_percent: self.action_speed(),
            trigger: self.combo_index(ACTION_TRIGGER),
            no_mirror: unsafe { SendMessageW(self.item(ACTION_NO_MIRROR), BM_GETCHECK, 0, 0) != 0 },
            successor: self.action_successor(),
        }
    }

    pub(super) fn capture_action_draft(&self, id: &str) {
        let draft = self.editor_draft();
        let mut drafts = self.action_drafts.borrow_mut();
        if let Some(saved) = drafts.get_mut(id) {
            *saved = draft;
        } else {
            drafts.insert(id.to_owned(), draft);
        }
    }

    /// Restores a captured draft. The successor picker still holds the previous
    /// action's choices, so its row is only advisory; the owner rebuilds it.
    pub(super) fn restore_action_draft(&self, draft: &ActionDraft) {
        self.set_action_speed(draft.speed_percent);
        unsafe {
            for (field, value) in [
                (ACTION_LABEL, draft.label.as_str()),
                (ACTION_FOOT_X, draft.foot_x.as_str()),
                (ACTION_FOOT_Y, draft.foot_y.as_str()),
                (ACTION_SCALE, draft.scale.as_str()),
                (ACTION_WEIGHT, draft.weight.as_str()),
            ] {
                SetWindowTextW(self.item(field), window::wide(value).as_ptr());
            }
            SendMessageW(
                self.item(ACTION_TRIGGER),
                CB_SETCURSEL,
                draft.trigger.unwrap_or(usize::MAX),
                0,
            );
            SendMessageW(
                self.item(ACTION_NO_MIRROR),
                BM_SETCHECK,
                usize::from(draft.no_mirror),
                0,
            );
        }
        let row = self
            .action_successors
            .borrow()
            .iter()
            .position(|next| next.as_deref() == draft.successor.as_deref());
        unsafe {
            SendMessageW(
                self.item(ACTION_NEXT),
                CB_SETCURSEL,
                row.unwrap_or(usize::MAX),
                0,
            );
        }
    }

    pub fn discard_action_draft(&self, id: &str) {
        self.action_drafts.borrow_mut().remove(id);
    }

    pub fn draft_action_successor(&self, id: &str) -> Option<Option<String>> {
        self.action_drafts
            .borrow()
            .get(id)
            .map(|draft| draft.successor.clone())
    }

    pub(crate) fn refresh_seam_nav(&self) {
        self.apply_seam_navigation();
    }

    pub(super) fn apply_seam_navigation(&self) {
        let ready = self.preview.borrow().seam_ready();
        let enabled = ready && !self.action_busy.get() && self.action_index().is_some();
        for id in [ACTION_SEAM_PREV, ACTION_SEAM_NEXT] {
            unsafe { EnableWindow(self.item(id), i32::from(enabled)) };
        }
    }

    pub fn action_options(&self, saved: &ActionOptions) -> Result<ActionOptions, String> {
        if self.action_index().is_none() {
            return Err("请选择要编辑的动作。".into());
        }
        drafts::draft_options(&self.editor_draft(), saved)
    }

    pub(super) fn set_action_speed(&self, value: u16) {
        unsafe {
            SendMessageW(self.item(ACTION_SPEED), TBM_SETPOS, 1, value as isize);
        }
        speed_label(self.hwnd, value as isize);
    }

    pub(super) fn action_speed(&self) -> u16 {
        unsafe { SendMessageW(self.item(ACTION_SPEED), TBM_GETPOS, 0, 0) as u16 }
    }

    pub(crate) fn action_enabled(&self) -> bool {
        unsafe { SendMessageW(self.item(ACTION_ENABLED), BM_GETCHECK, 0, 0) != 0 }
    }

    pub(crate) fn set_action_enabled(&self, enabled: bool) {
        unsafe {
            SendMessageW(
                self.item(ACTION_ENABLED),
                BM_SETCHECK,
                usize::from(enabled),
                0,
            )
        };
    }

    pub fn action_preview_style(&self) -> (u8, bool) {
        let bg = ACTION_BACKGROUNDS
            .iter()
            .position(|(id, _)| unsafe { SendMessageW(self.item(*id), BM_GETCHECK, 0, 0) != 0 })
            .expect("one preview background is selected") as u8;
        let reference =
            unsafe { SendMessageW(self.item(ACTION_REFERENCE), BM_GETCHECK, 0, 0) != 0 };
        (bg, reference)
    }

    pub(crate) fn select_action_background(&self, selected: i32) {
        for (id, _) in ACTION_BACKGROUNDS {
            unsafe { SendMessageW(self.item(id), BM_SETCHECK, usize::from(id == selected), 0) };
        }
    }

    pub fn showing_actions(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, 0) == ACTION_PAGE as isize }
    }

    pub(crate) fn action_preview_target(&self) -> (HWND, u32) {
        (self.item(pages::PREVIEW), layout_dpi(self.hwnd))
    }

    pub(crate) fn confirm_action_removal(&self, pending: bool) {
        for (id, label) in if pending {
            [(ACTION_REMOVE, "取消移除"), (ACTION_APPLY, "确认移除")]
        } else {
            [(ACTION_REMOVE, "移除动作"), (ACTION_APPLY, "应用修改")]
        } {
            let button = self.item(id);
            unsafe {
                SetWindowTextW(button, window::wide(label).as_ptr());
                InvalidateRect(button, ptr::null(), 0);
            }
        }
    }

    pub fn action_busy(&self, busy: bool) {
        self.action_busy.set(busy);
        let list = self.item(ACTION_SELECT);
        let has_actions = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) > 0 };
        let selected = !busy && self.action_index().is_some();
        let editable = selected && self.action_editable.get();
        let (selected_imported, has_imported) = self.action_imported.get();
        unsafe {
            for id in [ACTION_IMPORT, ACTION_PAGE_IMPORT, ACTION_PACK_IN] {
                EnableWindow(self.item(id), i32::from(!busy));
            }
            EnableWindow(self.item(ACTION_SELECT), i32::from(!busy && has_actions));
            EnableWindow(self.item(ACTION_SCROLL), i32::from(!busy && has_actions));
            for id in [ACTION_QUERY, ACTION_FILTER] {
                EnableWindow(self.item(id), i32::from(!busy));
            }
            EnableWindow(self.item(ACTION_FAVORITE), i32::from(selected));
            EnableWindow(self.item(ACTION_PACK_OUT), i32::from(!busy && has_imported));
            EnableWindow(
                self.item(ACTION_REMOVE),
                i32::from(editable && selected_imported),
            );
            for id in ACTION_FIELDS {
                let enabled =
                    if [ACTION_PREVIEW, ACTION_GROUP, ACTION_SEAM, ACTION_APPLY].contains(&id) {
                        selected
                    } else {
                        editable
                    };
                EnableWindow(self.item(id), i32::from(enabled));
            }
            for id in ACTION_BACKGROUNDS.map(|(id, _)| id).into_iter().chain([
                ACTION_REFERENCE,
                ACTION_ENABLED,
                ACTION_SPEED,
            ]) {
                EnableWindow(self.item(id), i32::from(selected));
            }
        }
        self.apply_seam_navigation();
    }
}
