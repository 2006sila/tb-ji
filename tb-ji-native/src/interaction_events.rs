use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::HWND;

use crate::{
    dialog::{self, Form},
    speech::Priority,
    Pet, Result,
};

const RULES: usize = 4;
const MAX_COOLDOWN_SECONDS: u32 = 86_400;
const MAX_LINE_CHARS: usize = 120;
const MAX_FOCUS_LINE_CHARS: usize = 18;
const ACTION_PAGE_SIZE: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Trigger {
    Click,
    Stroke,
    FocusEnd,
    WorkDone,
}

impl Trigger {
    fn index(self) -> usize {
        match self {
            Self::Click => 0,
            Self::Stroke => 1,
            Self::FocusEnd => 2,
            Self::WorkDone => 3,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Click => "点击",
            Self::Stroke => "摸头",
            Self::FocusEnd => "专注结束",
            Self::WorkDone => "工作完成",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Click => "点击角色时触发，台词显示在气泡中。",
            Self::Stroke => "摸头时触发，台词显示在气泡中。",
            Self::FocusEnd => "专注倒计时结束时触发，台词显示在专注卡片。",
            Self::WorkDone => "脚本任务完成时触发，台词显示在气泡中。",
        }
    }
}

const TRIGGERS: [Trigger; RULES] = [
    Trigger::Click,
    Trigger::Stroke,
    Trigger::FocusEnd,
    Trigger::WorkDone,
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Rule {
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_id: Option<String>,
    line: String,
    cooldown_seconds: u32,
}

impl Rule {
    fn has_line(&self) -> bool {
        !self.line.trim().is_empty()
    }

    fn is_empty(&self) -> bool {
        !self.has_line() && self.action_id.is_none()
    }
}

/// One optional interaction rule per trigger. Missing fields and older
/// settings files yield no rules, so nothing is taken over until configured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Rules {
    click: Rule,
    stroke: Rule,
    focus_end: Rule,
    work_done: Rule,
}

impl Rules {
    fn get(&self, trigger: Trigger) -> &Rule {
        match trigger {
            Trigger::Click => &self.click,
            Trigger::Stroke => &self.stroke,
            Trigger::FocusEnd => &self.focus_end,
            Trigger::WorkDone => &self.work_done,
        }
    }

    fn get_mut(&mut self, trigger: Trigger) -> &mut Rule {
        match trigger {
            Trigger::Click => &mut self.click,
            Trigger::Stroke => &mut self.stroke,
            Trigger::FocusEnd => &mut self.focus_end,
            Trigger::WorkDone => &mut self.work_done,
        }
    }

    /// Clears a deleted action from every rule. Usable speech stays in place;
    /// a rule left with neither action nor speech is switched off.
    pub(super) fn forget_action(&mut self, id: &str) {
        for trigger in TRIGGERS {
            let rule = self.get_mut(trigger);
            if rule.action_id.as_deref() == Some(id) {
                rule.action_id = None;
                if !rule.has_line() {
                    rule.enabled = false;
                }
            }
        }
    }

    /// Follows imported actions whose IDs changed during a backup restore.
    /// `renames` maps old file stems to restored stems, like playback history.
    pub(super) fn rewrite_actions(&mut self, renames: &BTreeMap<String, String>) {
        if renames.is_empty() {
            return;
        }
        for trigger in TRIGGERS {
            let rule = self.get_mut(trigger);
            let Some(id) = &mut rule.action_id else {
                continue;
            };
            let Some(stem) = id.strip_prefix("imported:") else {
                continue;
            };
            if let Some(replacement) = renames.get(stem) {
                *id = format!("imported:{replacement}");
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Skipped,
    Spoken,
    Played(u64),
}

impl Outcome {
    pub(super) fn handled(self) -> bool {
        !matches!(self, Self::Skipped)
    }
}

#[derive(Default)]
pub(super) struct State {
    last: [Option<Instant>; RULES],
}

fn cooldown_active(now: Instant, last: Option<Instant>, seconds: u32) -> bool {
    seconds > 0
        && last.is_some_and(|last| {
            now.saturating_duration_since(last) < Duration::from_secs(u64::from(seconds))
        })
}

impl Pet {
    fn interaction_action(&self, id: &str) -> Option<usize> {
        let clip = self.catalog.index_by_id(id)?;
        let action = &self.catalog.actions[clip];
        (action.listed() && action.editable() && !action.options.trigger.is_sleep()).then_some(clip)
    }

    fn rule_has_content(&self, rule: &Rule) -> bool {
        rule.has_line()
            || rule
                .action_id
                .as_deref()
                .is_some_and(|id| self.interaction_action(id).is_some())
    }

    fn interaction_ready(&self, trigger: Trigger) -> bool {
        match trigger {
            Trigger::Click | Trigger::Stroke | Trigger::FocusEnd => self.ready_for_binding(true),
            Trigger::WorkDone => self.ready_for_binding(false),
        }
    }

    pub(super) fn interaction_event(&mut self, trigger: Trigger, now: Instant) -> Result<Outcome> {
        let rule = self.store.settings.interaction_rules.get(trigger);
        if !rule.enabled {
            return Ok(Outcome::Skipped);
        }
        let line = rule.line.trim();
        let clip = rule
            .action_id
            .as_deref()
            .and_then(|id| self.interaction_action(id));
        if line.is_empty() && clip.is_none() {
            return Ok(Outcome::Skipped);
        }
        let index = trigger.index();
        if cooldown_active(
            now,
            self.interaction_events.last[index],
            rule.cooldown_seconds,
        ) {
            return Ok(Outcome::Skipped);
        }
        if !self.interaction_ready(trigger) {
            return Ok(Outcome::Skipped);
        }

        // The action and speech entry points do not dispatch interaction events.
        let line = line.to_owned();
        let request = match clip {
            Some(clip) => {
                Some(self.request_action_with_reason(clip, crate::play_history::Reason::Event)?)
            }
            None => None,
        };

        let mut spoken = false;
        if !line.is_empty() {
            match trigger {
                Trigger::FocusEnd => {
                    self.focus_event_line = Some(line);
                    spoken = true;
                }
                Trigger::Click | Trigger::Stroke | Trigger::WorkDone => {
                    let priority = if trigger == Trigger::WorkDone {
                        Priority::Notice
                    } else {
                        Priority::Click
                    };
                    if self.can_say(now, priority) {
                        self.say(line, now, priority)?;
                        spoken = true;
                    }
                }
            }
        }

        let outcome = match (request, spoken) {
            (Some(id), _) => Outcome::Played(id),
            (None, true) => {
                self.interrupt_ambient()?;
                Outcome::Spoken
            }
            (None, false) => return Ok(Outcome::Skipped),
        };
        self.interaction_events.last[index] = Some(now);
        Ok(outcome)
    }

    fn commit_rules(&mut self, next: Rules) -> Result<()> {
        let was_dirty = self.store.dirty;
        let previous = std::mem::replace(&mut self.store.settings.interaction_rules, next);
        self.store.dirty = true;
        if let Err(error) = self.store.save() {
            self.store.settings.interaction_rules = previous;
            self.store.dirty = was_dirty;
            return Err(error);
        }
        self.dirty = true;
        Ok(())
    }

    fn commit_rule(&mut self, trigger: Trigger, rule: Rule) -> Result<()> {
        let mut next = self.store.settings.interaction_rules.clone();
        *next.get_mut(trigger) = rule;
        if next == self.store.settings.interaction_rules {
            return Ok(());
        }
        self.commit_rules(next)?;
        self.interaction_events.last[trigger.index()] = None;
        Ok(())
    }

    pub(super) fn edit_interaction_events(&mut self) -> Result<()> {
        if let Err(error) = self.manage_interaction_events() {
            dialog::error(self.tool_owner(), &format!("互动事件操作失败：{error}"));
        }
        Ok(())
    }

    fn manage_interaction_events(&mut self) -> Result<()> {
        let owner = self.tool_owner();
        let mut pending_preview = None;
        loop {
            let dark = self.store.settings.settings_studio;
            let rules = &self.store.settings.interaction_rules;
            let mut form = Form::styled("自定义互动事件", 352, 198, dark);
            form.caption("选择触发条件，设置动作、台词和冷却时间。", 16, 11, 320, 14);
            for (row, trigger) in TRIGGERS.iter().enumerate() {
                let y = 32 + row as i16 * 34;
                let rule = rules.get(*trigger);
                form.heading(trigger.label(), 16, y + 3, 55, 15);
                if rule.is_empty() {
                    form.caption(trigger.hint(), 75, y + 3, 200, 16);
                    form.button(100 + row as u16, "设置", 283, y, 53, 18);
                    continue;
                }
                form.caption(&self.rule_summary(rule), 75, y, 98, 31);
                form.button(100 + row as u16, "编辑", 175, y, 37, 18);
                form.button(
                    110 + row as u16,
                    if rule.enabled { "停用" } else { "启用" },
                    217,
                    y,
                    37,
                    18,
                );
                form.button(120 + row as u16, "试播", 259, y, 37, 18);
                form.button(130 + row as u16, "删除", 301, y, 35, 18);
            }
            form.primary(1, "关闭", 270, 166, 66, 19);

            let mut step = None;
            let result = form.run(owner, |_, id| {
                step = match id {
                    100..=103 => Some(RowStep::Edit((id - 100) as usize)),
                    110..=113 => Some(RowStep::Toggle((id - 110) as usize)),
                    120..=123 => Some(RowStep::Preview((id - 120) as usize)),
                    130..=133 => Some(RowStep::Delete((id - 130) as usize)),
                    1 => Some(RowStep::Close),
                    _ => None,
                };
                step.is_some()
            });
            if let Err(error) = result {
                dialog::error(owner, &format!("无法打开互动事件规则：{error}"));
                return Ok(());
            }
            match step {
                None | Some(RowStep::Close) => break,
                Some(RowStep::Edit(index)) => {
                    let trigger = TRIGGERS[index];
                    match self.edit_rule(trigger)? {
                        EditReturn::Preview(rule) => {
                            pending_preview = Some((trigger, rule));
                            break;
                        }
                        EditReturn::Closed => continue,
                    }
                }
                Some(RowStep::Toggle(index)) => {
                    let trigger = TRIGGERS[index];
                    let mut next = rules.clone();
                    let rule = next.get_mut(trigger);
                    if !rule.enabled && !self.rule_has_content(rule) {
                        dialog::error(owner, "这条规则还没有可用的动作或台词，请先编辑后再启用。");
                        continue;
                    }
                    rule.enabled = !rule.enabled;
                    let disabled = !rule.enabled;
                    if let Err(error) = self.commit_rules(next) {
                        dialog::error(owner, &format!("无法保存互动事件规则：{error}"));
                        continue;
                    }
                    if disabled {
                        self.interaction_events.last[index] = None;
                    }
                }
                Some(RowStep::Preview(index)) => {
                    let trigger = TRIGGERS[index];
                    pending_preview = Some((trigger, rules.get(trigger).clone()));
                    break;
                }
                Some(RowStep::Delete(index)) => {
                    let trigger = TRIGGERS[index];
                    if !confirm_delete(owner, trigger, dark)? {
                        continue;
                    }
                    let mut next = rules.clone();
                    *next.get_mut(trigger) = Rule::default();
                    if let Err(error) = self.commit_rules(next) {
                        dialog::error(owner, &format!("无法保存互动事件规则：{error}"));
                        continue;
                    }
                    self.interaction_events.last[index] = None;
                }
            }
        }
        if let Some((trigger, rule)) = pending_preview {
            self.preview_rule(owner, trigger, &rule)?;
        }
        Ok(())
    }

    fn edit_rule(&mut self, trigger: Trigger) -> Result<EditReturn> {
        let mut draft = self.store.settings.interaction_rules.get(trigger).clone();
        let owner = self.tool_owner();
        loop {
            let dark = self.store.settings.settings_studio;
            let current_action = self.action_choice_text(draft.action_id.as_deref());
            let mut form = Form::styled(&format!("互动事件 · {}", trigger.label()), 380, 242, dark);
            form.heading(&format!("互动事件 · {}", trigger.label()), 16, 13, 348, 18);
            form.caption(trigger.hint(), 16, 35, 348, 14);
            form.check(100, "启用这条规则", 16, 63, 140, 16);
            form.label("台词", 16, 91, 44, 14);
            form.edit(101, &draft.line, 64, 87, 300, 18);
            form.caption(
                if trigger == Trigger::FocusEnd {
                    "留空则只播放动作；专注卡片建议 18 个字以内。"
                } else {
                    "留空则只播放动作；最多 120 个字。"
                },
                16,
                109,
                348,
                14,
            );
            form.label("冷却", 16, 136, 44, 14);
            form.edit(102, &draft.cooldown_seconds.to_string(), 64, 132, 48, 18);
            form.caption(
                "秒；0 表示不限制，同一规则两次触发的最短间隔。",
                122,
                135,
                242,
                14,
            );
            form.label("动作", 16, 162, 44, 14);
            form.button(103, &current_action, 64, 158, 246, 20);
            form.button(104, "清除", 314, 158, 50, 20);
            form.caption(
                "只可选择动作库中已启用、可点播的动作；未选动作时仅显示台词。",
                16,
                182,
                348,
                14,
            );
            form.button(3, "试播", 16, 208, 64, 20);
            form.primary(1, "保存", 252, 208, 54, 20);
            form.button(2, "取消", 314, 208, 50, 20);

            let mut step = None;
            let result = form.run(owner, |hwnd, id| {
                if id == 0 {
                    dialog::set_checked(hwnd, 100, draft.enabled);
                    return false;
                }
                if id == 104 {
                    draft.action_id = None;
                    dialog::set_text(hwnd, 103, "选择动作…");
                    return false;
                }
                if !matches!(id, 1 | 3 | 103) {
                    return false;
                }
                let cooldown = match parse_cooldown(&dialog::text(hwnd, 102)) {
                    Some(value) => value,
                    None => {
                        dialog::error(hwnd, "冷却请填写 0 到 86400 之间的整数秒；0 表示不限制。");
                        return false;
                    }
                };
                let mut candidate = draft.clone();
                candidate.enabled = dialog::checked(hwnd, 100);
                candidate.line = dialog::text(hwnd, 101).trim().to_owned();
                candidate.cooldown_seconds = cooldown;

                if id == 103 {
                    draft = candidate;
                    step = Some(EditStep::Pick);
                    return true;
                }
                let limit = if trigger == Trigger::FocusEnd {
                    MAX_FOCUS_LINE_CHARS
                } else {
                    MAX_LINE_CHARS
                };
                if candidate.line.chars().count() > limit {
                    dialog::error(
                        hwnd,
                        &format!("{}台词请控制在 {} 个字以内。", trigger.label(), limit),
                    );
                    return false;
                }
                if id == 3 {
                    if !self.rule_has_content(&candidate) {
                        dialog::error(hwnd, "请先填写台词或选择一个可用动作，再试播。");
                        return false;
                    }
                    draft = candidate;
                    step = Some(EditStep::Preview);
                    return true;
                }
                if candidate.enabled && !self.rule_has_content(&candidate) {
                    dialog::error(hwnd, "启用规则时请至少填写台词或选择一个可用动作。");
                    return false;
                }
                if let Err(error) = self.commit_rule(trigger, candidate) {
                    dialog::error(hwnd, &format!("无法保存互动事件规则：{error}"));
                    return false;
                }
                step = None;
                true
            });
            if let Err(error) = result {
                dialog::error(owner, &format!("无法打开互动事件编辑：{error}"));
                return Ok(EditReturn::Closed);
            }
            match step {
                None => return Ok(EditReturn::Closed),
                Some(EditStep::Preview) => return Ok(EditReturn::Preview(draft)),
                Some(EditStep::Pick) => {
                    if let Some(choice) =
                        self.pick_action(owner, dark, draft.action_id.as_deref())?
                    {
                        draft.action_id = choice;
                    }
                }
            }
        }
    }

    fn pick_action(
        &mut self,
        owner: HWND,
        dark: bool,
        current: Option<&str>,
    ) -> Result<Option<Option<String>>> {
        let choices: Vec<usize> = self
            .catalog
            .actions
            .iter()
            .enumerate()
            .filter(|(_, action)| {
                action.listed() && action.editable() && !action.options.trigger.is_sleep()
            })
            .map(|(clip, _)| clip)
            .collect();
        let current_row = current.and_then(|id| {
            choices
                .iter()
                .position(|&clip| self.catalog.actions[clip].id == id)
        });
        let mut page = current_row.map_or(0, |row| row / ACTION_PAGE_SIZE);
        loop {
            let pages = choices.len().max(1).div_ceil(ACTION_PAGE_SIZE);
            page = page.min(pages.saturating_sub(1));
            let start = page * ACTION_PAGE_SIZE;
            let slice = &choices[start..choices.len().min(start + ACTION_PAGE_SIZE)];
            let mut form = Form::styled("选择动作", 372, 280, dark);
            form.heading("选择动作", 16, 13, 340, 18);
            form.caption("仅列出动作库中已启用、可点播的动作。", 16, 35, 340, 14);
            if choices.is_empty() {
                form.caption("当前没有已启用的可点播动作。", 16, 78, 340, 14);
            }
            for (row, &clip) in slice.iter().enumerate() {
                let action = &self.catalog.actions[clip];
                let marker = if current == Some(action.id.as_str()) {
                    "当前 · "
                } else {
                    ""
                };
                form.button(
                    10 + row as u16,
                    &format!("{marker}{}", clipped(&action.label, 24)),
                    16,
                    60 + row as i16 * 28,
                    340,
                    24,
                );
            }
            form.button(8, "不播放动作", 16, 244, 88, 20);
            form.button(6, "上一页", 112, 244, 52, 20);
            form.caption(&format!("{} / {}", page + 1, pages), 170, 248, 58, 14);
            form.button(7, "下一页", 232, 244, 52, 20);
            form.primary(1, "返回", 304, 244, 52, 20);

            let mut picked = None;
            let result = form.run(owner, |_, id| match id {
                10..=15 => {
                    if let Some(&clip) = slice.get((id - 10) as usize) {
                        picked = Some(PickStep::Choose(self.catalog.actions[clip].id.clone()));
                        true
                    } else {
                        false
                    }
                }
                6 if page > 0 => {
                    picked = Some(PickStep::Page(-1));
                    true
                }
                7 if page + 1 < pages => {
                    picked = Some(PickStep::Page(1));
                    true
                }
                8 => {
                    picked = Some(PickStep::Clear);
                    true
                }
                1 => true,
                _ => false,
            });
            if let Err(error) = result {
                dialog::error(owner, &format!("无法打开动作选择：{error}"));
                return Ok(None);
            }
            match picked {
                Some(PickStep::Page(delta)) => {
                    page = (page as isize + delta) as usize;
                }
                Some(PickStep::Choose(id)) => return Ok(Some(Some(id))),
                Some(PickStep::Clear) => return Ok(Some(None)),
                None => return Ok(None),
            }
        }
    }

    fn preview_rule(&mut self, owner: HWND, trigger: Trigger, rule: &Rule) -> Result<()> {
        let line = rule.line.trim();
        let clip = rule
            .action_id
            .as_deref()
            .and_then(|id| self.interaction_action(id));
        if line.is_empty() && clip.is_none() {
            let message = if rule.action_id.is_some() {
                "规则中的动作当前不可用，且没有台词可试播。"
            } else {
                "这条规则还没有动作或台词可试播。"
            };
            dialog::error(owner, message);
            return Ok(());
        }
        if let Some(clip) = clip {
            if !self.interaction_ready(trigger) {
                dialog::error(
                    owner,
                    "当前状态无法试播动作，请等待当前动作结束或先让角色空闲。",
                );
                return Ok(());
            }
            if let Err(error) = self.request_action(clip) {
                dialog::error(owner, &format!("试播失败：{error}"));
                return Ok(());
            }
        }
        if !line.is_empty() {
            let now = Instant::now();
            let priority = if trigger == Trigger::WorkDone {
                Priority::Notice
            } else {
                Priority::Click
            };
            if self.can_say(now, priority) {
                self.say(line.to_owned(), now, priority)?;
            } else if clip.is_none() {
                dialog::error(owner, "当前无法显示台词，请等待气泡结束后再试播。");
            }
        }
        Ok(())
    }

    fn action_choice_text(&self, id: Option<&str>) -> String {
        let Some(id) = id else {
            return "选择动作…".to_owned();
        };
        let Some(clip) = self.catalog.index_by_id(id) else {
            return format!("不可用：{}", clipped(id, 16));
        };
        let label = clipped(&self.catalog.actions[clip].label, 16);
        if self.interaction_action(id).is_some() {
            format!("动作：{label}")
        } else {
            format!("不可用：{label}")
        }
    }

    fn rule_summary(&self, rule: &Rule) -> String {
        let content = match rule.action_id.as_deref() {
            Some(id) => self
                .interaction_action(id)
                .map(|clip| clipped(&self.catalog.actions[clip].label, 10))
                .unwrap_or_else(|| "动作不可用".to_owned()),
            None => clipped(rule.line.trim(), 10),
        };
        let state = if rule.enabled {
            "已启用"
        } else {
            "已停用"
        };
        format!("{content}\n{state} · {} 秒", rule.cooldown_seconds)
    }
}

enum EditReturn {
    Closed,
    Preview(Rule),
}

enum EditStep {
    Pick,
    Preview,
}

enum RowStep {
    Close,
    Edit(usize),
    Toggle(usize),
    Preview(usize),
    Delete(usize),
}

enum PickStep {
    Choose(String),
    Clear,
    Page(isize),
}

fn parse_cooldown(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|seconds| *seconds <= MAX_COOLDOWN_SECONDS)
}

fn clipped(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn confirm_delete(owner: HWND, trigger: Trigger, dark: bool) -> Result<bool> {
    let mut form = Form::styled("删除互动事件规则", 330, 112, dark);
    form.heading("删除互动事件规则", 16, 13, 298, 18);
    form.caption(
        &format!(
            "确定删除「{}」的规则吗？动作与台词都会清除。",
            trigger.label()
        ),
        16,
        40,
        298,
        28,
    );
    form.primary(1, "删除", 194, 80, 56, 20);
    form.button(2, "取消", 258, 80, 56, 20);
    Ok(form.run(owner, |_, id| id == 1)?)
}
