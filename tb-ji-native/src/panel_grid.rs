use super::*;
use crate::motion::Action;

pub const INTERACT: i32 = pages::NAV_FIRST + 1;
pub const MODE_HINT: i32 = 700;
pub const PAGE: i32 = 701;
pub const CLICK_NAMES: i32 = 760;
pub const IDLE_NAMES: i32 = 761;
pub const SLEEP_NOTE: i32 = 762;
pub const CHOOSE_CLICK: i32 = 706;
pub const CHOOSE_IDLE: i32 = 707;
pub const FIRST: i32 = 710;
pub const DETAILS: i32 = FIRST;
pub const PREV: i32 = 711;
pub const NEXT: i32 = 712;
const STATUS: i32 = 713;
const HEAD: i32 = 714;
const BATCH_COLUMN: i32 = 28;
pub const BATCH_FIRST: i32 = 1740;
pub const BATCH_ROW_END: i32 = BATCH_FIRST + COUNT as i32;
const BATCH_HEAD: i32 = BATCH_ROW_END;
pub const BATCH_SELECT_PAGE: i32 = BATCH_HEAD + 1;
pub const BATCH_CLEAR: i32 = BATCH_HEAD + 2;
pub const BATCH_ENABLE: i32 = BATCH_HEAD + 3;
pub const BATCH_DISABLE: i32 = BATCH_HEAD + 4;
pub const BATCH_SLOWER: i32 = BATCH_HEAD + 5;
pub const BATCH_FASTER: i32 = BATCH_HEAD + 6;
pub const BATCH_SPEED_100: i32 = BATCH_HEAD + 7;
pub const BATCH_SPEED_200: i32 = BATCH_HEAD + 8;
const BATCH_STATUS: i32 = BATCH_HEAD + 9;
pub const BATCH_END: i32 = BATCH_STATUS + 1;
const COLUMNS: [&str; 6] = [
    "动作名称 · 点开编辑",
    "启用",
    "点击",
    "空闲",
    "收藏",
    "试播",
];
pub const ROWS: i32 = 720;
const COUNT: usize = 6;
pub const END: i32 = ROWS + COUNT as i32 * 6;

pub(super) fn is_row(id: i32) -> bool {
    (ROWS..END).contains(&id) || (BATCH_FIRST..BATCH_ROW_END).contains(&id)
}

pub(super) fn layout(width: i32, height: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let left = 180;
    let right = width - 26;
    let bottom = pages::page_cards(width, height).settings.bottom - 41;
    place(ACTION_QUERY_LABEL, left, 105, 62, 22);
    place(ACTION_QUERY, left + 64, 100, right - left - 370, 28);
    place(ACTION_FILTER, right - 298, 100, 92, 280);
    place(AUTO_GRID, right - 198, 100, 92, 28);
    place(DETAILS, right - 98, 100, 98, 28);
    let bar_top = bottom - 34;
    let step = ((bar_top - 6 - 161) / COUNT as i32).min(56);
    let cell = ((right - left - BATCH_COLUMN) / 8).min(94);
    place(BATCH_HEAD, left, 137, BATCH_COLUMN, 22);
    for col in 0..6 {
        let x = if col == 0 {
            left + BATCH_COLUMN
        } else {
            right - (6 - col) * cell
        };
        let w = if col == 0 {
            right - left - BATCH_COLUMN - 5 * cell - 5
        } else {
            cell
        };
        place(HEAD + col, x, 137, w, 22);
        for row in 0..COUNT as i32 {
            place(
                ROWS + row * 6 + col,
                x + 2,
                161 + row * step,
                w - 4,
                step - 5,
            );
        }
    }
    for row in 0..COUNT as i32 {
        place(
            BATCH_FIRST + row,
            left + 2,
            161 + row * step,
            BATCH_COLUMN - 4,
            step - 5,
        );
    }
    let gap = 4;
    let bar = 26;
    let speed_200 = right - 48;
    let speed_100 = speed_200 - gap - 48;
    let faster = speed_100 - gap - 46;
    let slower = faster - gap - 46;
    let disable = slower - gap - 44;
    let enable = disable - gap - 44;
    let clear = enable - gap - 42;
    let select = clear - gap - 56;
    place(BATCH_STATUS, left, bar_top, select - left - gap, bar);
    place(BATCH_SELECT_PAGE, select, bar_top, 56, bar);
    place(BATCH_CLEAR, clear, bar_top, 42, bar);
    place(BATCH_ENABLE, enable, bar_top, 44, bar);
    place(BATCH_DISABLE, disable, bar_top, 44, bar);
    place(BATCH_SLOWER, slower, bar_top, 46, bar);
    place(BATCH_FASTER, faster, bar_top, 46, bar);
    place(BATCH_SPEED_100, speed_100, bar_top, 48, bar);
    place(BATCH_SPEED_200, speed_200, bar_top, 48, bar);
    place(STATUS, left, bottom + 4, right - left - 146, 22);
    place(PREV, right - 140, bottom, 66, 28);
    place(NEXT, right - 68, bottom, 68, 28);
}

impl Panel {
    pub(super) fn create_grid(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<()> {
        for (id, label) in [
            (CLICK_NAMES, ""),
            (MODE_HINT, ""),
            (IDLE_NAMES, ""),
            (
                SLEEP_NOTE,
                "空闲等待时间在「互动行为」中调整。随机睡姿只选完整且启用的套组。梦话需开启台词。",
            ),
            (STATUS, ""),
            (BATCH_STATUS, ""),
        ] {
            self.control(instance, "STATIC", label, id, SS_NOPREFIX)?;
        }
        for (id, label) in [
            (CHOOSE_CLICK, "选择点击动作"),
            (CHOOSE_IDLE, "选择空闲动作"),
            (DETAILS, "导入动作"),
            (PREV, "上一页"),
            (NEXT, "下一页"),
            (BATCH_SELECT_PAGE, "选本页"),
            (BATCH_CLEAR, "清空"),
            (BATCH_ENABLE, "启用"),
            (BATCH_DISABLE, "停用"),
            (BATCH_SLOWER, "-10%"),
            (BATCH_FASTER, "+10%"),
            (BATCH_SPEED_100, "100%"),
            (BATCH_SPEED_200, "200%"),
        ] {
            self.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (i, title) in COLUMNS.iter().enumerate() {
            self.control(instance, "STATIC", title, HEAD + i as i32, SS_CENTER as u32)?;
        }
        self.control(instance, "STATIC", "多选", BATCH_HEAD, SS_CENTER as u32)?;
        Ok(())
    }

    pub(super) fn create_grid_rows(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<()> {
        let rows = (BATCH_FIRST..BATCH_ROW_END).chain(ROWS..END);
        for id in rows.clone() {
            let col = (id - ROWS) % 6;
            let check = id >= BATCH_FIRST || (1..=4).contains(&col);
            let style = if check { BS_AUTOCHECKBOX as u32 } else { 0 };
            let label = if !check && col == 5 { "试播" } else { "" };
            if let Err(error) = self.control(instance, "BUTTON", label, id, WS_TABSTOP | style) {
                for created in rows.take_while(|&created| created != id).chain([id]) {
                    let item = self.item(created);
                    if !item.is_null() {
                        unsafe { DestroyWindow(item) };
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn current_page(&self) -> i32 {
        unsafe { GetWindowLongPtrW(self.hwnd, 0) as i32 }
    }

    fn grid_text(&self, id: i32, text: &str) {
        unsafe {
            SetWindowTextW(self.item(id), window::wide(text).as_ptr());
        }
    }

    pub(crate) fn interaction_names(&self, actions: &[Action]) {
        for (field, trigger) in [(CLICK_NAMES, Trigger::Click), (IDLE_NAMES, Trigger::Idle)] {
            let mut names = String::from("已选 · ");
            let mut total = 0;
            let mut shown = 0;
            for action in actions
                .iter()
                .filter(|a| a.enabled() && a.options.trigger.includes(trigger))
            {
                total += 1;
                if shown + 1 == total && names.chars().count() + action.label.chars().count() <= 34
                {
                    if shown > 0 {
                        names.push('、');
                    }
                    names.push_str(&action.label);
                    shown += 1;
                }
            }
            if total == 0 {
                names = "暂无启用的动作".into();
            } else if shown < total {
                names.push_str(&format!("… 共 {total} 个动作"));
            }
            self.grid_text(field, &names);
        }
    }

    pub(crate) fn focus_column(&self, requested: i32) {
        let (column, heading) = match requested {
            CHOOSE_CLICK => (2, "选择点击动作"),
            CHOOSE_IDLE => (3, "选择空闲动作"),
            _ => return self.grid_text(pages::HEADING, "动作中心"),
        };
        self.grid_text(pages::HEADING, heading);
        for row in 0..COUNT as i32 {
            let item = self.item(ROWS + row * 6 + column);
            unsafe {
                if IsWindowVisible(item) != 0
                    && windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(item) != 0
                {
                    SetFocus(item);
                    break;
                }
            }
        }
    }

    pub(crate) fn reset_grid(&self) {
        self.grid_offset.set(0);
        *self.grid_search.borrow_mut() = Default::default();
        unsafe {
            SendMessageW(self.item(ACTION_FILTER), CB_SETCURSEL, 0, 0);
            SetWindowTextW(self.item(ACTION_QUERY), window::wide("").as_ptr());
        }
    }

    pub(crate) fn grid_error(&self, message: &str) {
        self.grid_text(STATUS, message);
    }

    pub(crate) fn select_grid_target(&self, clip: usize) {
        let row = self.action_clips.borrow().iter().position(|&c| c == clip);
        select_action_row(self.item(ACTION_SELECT), row);
    }
    pub(crate) fn grid_clip(&self, field: i32) -> Option<usize> {
        self.action_clip(self.grid_offset.get() + ((field - ROWS) / 6) as usize)
    }

    pub(crate) fn sync_trigger(&self, action: &Action) {
        let selection = ACTION_TRIGGERS
            .iter()
            .position(|(t, _)| *t == action.options.trigger)
            .unwrap();
        if self.action_editor_id() == action.id {
            unsafe {
                SendMessageW(self.item(ACTION_TRIGGER), CB_SETCURSEL, selection, 0);
            }
        }
        if let Some(draft) = self.action_drafts.borrow_mut().get_mut(&action.id) {
            draft.trigger = Some(selection);
        }
    }

    pub(crate) fn sync_speed(&self, id: &str, speed: u16) {
        if self.action_editor_id() == id {
            self.set_action_speed(speed);
        }
        if let Some(draft) = self.action_drafts.borrow_mut().get_mut(id) {
            draft.speed_percent = speed;
        }
    }

    pub(crate) fn fill_grid(
        &self,
        actions: &[Action],
        settings: &Settings,
        visible: Vec<usize>,
        field: i32,
    ) {
        let count = visible.len();
        let last = count.saturating_sub(1) / COUNT * COUNT;
        // The search controls are shared with the action page, so every fill
        // has to notice a change and reset the page to the first result.
        let changed = self.search_changed(&self.grid_search);
        let offset = match field {
            PREV => self.grid_offset.get().saturating_sub(COUNT),
            NEXT => self.grid_offset.get() + COUNT,
            _ if changed => 0,
            _ => self.grid_offset.get(),
        }
        .min(last);
        self.grid_offset.set(offset);
        self.grid_text(
            STATUS,
            &if count == 0 {
                "没有匹配的动作".into()
            } else {
                format!(
                    "第 {} / {} 页　共 {count} 个动作",
                    offset / COUNT + 1,
                    last / COUNT + 1
                )
            },
        );
        unsafe {
            EnableWindow(self.item(PREV), i32::from(offset > 0));
            EnableWindow(self.item(NEXT), i32::from(offset < last));
            for row in 0..COUNT {
                let base = ROWS + row as i32 * 6;
                let clip = visible.get(offset + row);
                for id in base..base + 6 {
                    ShowWindow(
                        self.item(id),
                        if clip.is_some() { SW_SHOWNA } else { SW_HIDE },
                    );
                }
                let Some(&clip) = clip else { continue };
                let a = &actions[clip];
                self.grid_text(base, &a.label);
                let trigger = a.options.trigger;
                for (col, on) in [
                    (1, a.enabled()),
                    (2, trigger.includes(Trigger::Click)),
                    (3, trigger.includes(Trigger::Idle)),
                    (4, settings.action_library.is_favorite(&a.id)),
                ] {
                    let item = self.item(base + col);
                    SendMessageW(item, BM_SETCHECK, on as usize, 0);
                    EnableWindow(
                        item,
                        i32::from(
                            !self.action_busy.get()
                                && (col == 1 || col == 4 || a.editable() && !trigger.is_sleep()),
                        ),
                    );
                    self.grid_text(
                        base + col,
                        &format!("{} {}", a.label, COLUMNS[col as usize]),
                    );
                }
            }
        }
        self.set_library_clips(visible);
        self.sync_batch();
    }

    pub(crate) fn batch_row(&self, field: i32) -> Option<usize> {
        let row = (field - BATCH_FIRST) as usize;
        if row >= COUNT {
            return None;
        }
        self.action_clip(self.grid_offset.get() + row)
    }

    fn batch_page(&self) -> Vec<usize> {
        let offset = self.grid_offset.get();
        let clips = self.action_clips.borrow();
        clips.iter().skip(offset).take(COUNT).copied().collect()
    }

    pub(crate) fn batch_targets(&self) -> (Vec<usize>, usize) {
        let selection = self.batch_selection.borrow();
        let targets = self
            .action_clips
            .borrow()
            .iter()
            .copied()
            .filter(|clip| selection.contains(clip))
            .collect();
        (targets, selection.len())
    }

    pub(crate) fn batch_toggle(&self, clip: usize) {
        {
            let mut selection = self.batch_selection.borrow_mut();
            if let Some(position) = selection.iter().position(|&selected| selected == clip) {
                selection.remove(position);
            } else {
                selection.push(clip);
            }
        }
        self.sync_batch();
    }

    pub(crate) fn batch_select_page(&self) -> usize {
        let mut added = 0;
        {
            let clips = self.batch_page();
            let mut selection = self.batch_selection.borrow_mut();
            for clip in clips {
                if !selection.contains(&clip) {
                    selection.push(clip);
                    added += 1;
                }
            }
        }
        self.sync_batch();
        added
    }

    pub(crate) fn batch_clear(&self) -> usize {
        let count = {
            let mut selection = self.batch_selection.borrow_mut();
            let count = selection.len();
            selection.clear();
            count
        };
        self.sync_batch();
        count
    }

    pub(crate) fn batch_message(&self, message: &str) {
        self.grid_text(BATCH_STATUS, message);
    }

    pub(crate) fn sync_batch(&self) {
        let visible = self.action_clips.borrow();
        let selection = self.batch_selection.borrow();
        let offset = self.grid_offset.get();
        let busy = self.action_busy.get();
        let total = selection.len();
        let shown = selection
            .iter()
            .filter(|clip| visible.contains(*clip))
            .count();
        let page = visible.len().saturating_sub(offset).min(COUNT);
        let page_selected = visible
            .iter()
            .skip(offset)
            .take(COUNT)
            .filter(|clip| selection.contains(*clip))
            .count();
        unsafe {
            for row in 0..COUNT {
                let id = BATCH_FIRST + row as i32;
                let clip = visible.get(offset + row);
                EnableWindow(self.item(id), i32::from(!busy && clip.is_some()));
                SendMessageW(
                    self.item(id),
                    BM_SETCHECK,
                    clip.is_some_and(|clip| selection.contains(clip)) as usize,
                    0,
                );
                ShowWindow(
                    self.item(id),
                    if clip.is_some() { SW_SHOWNA } else { SW_HIDE },
                );
            }
            for id in [
                BATCH_ENABLE,
                BATCH_DISABLE,
                BATCH_SLOWER,
                BATCH_FASTER,
                BATCH_SPEED_100,
                BATCH_SPEED_200,
            ] {
                EnableWindow(self.item(id), i32::from(!busy && shown > 0));
            }
            EnableWindow(self.item(BATCH_SELECT_PAGE), i32::from(!busy && page > 0));
            EnableWindow(self.item(BATCH_CLEAR), i32::from(!busy && total > 0));
        }
        let status = match total {
            0 => "未选择动作".to_string(),
            count if shown < count => format!("已选 {count} 个（列表 {shown}）"),
            count if page_selected < count => format!("已选 {count} 个（含其他页）"),
            count => format!("已选 {count} 个动作"),
        };
        self.grid_text(BATCH_STATUS, &status);
    }
}
