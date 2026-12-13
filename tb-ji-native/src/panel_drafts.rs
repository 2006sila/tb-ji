use super::*;

impl Panel {
    /// Whether the action editor or any cached draft still holds values that
    /// differ from the catalog. Closing the settings window must ask first.
    pub fn has_action_drafts(&self, catalog: &crate::motion::Catalog) -> bool {
        let current = self.action_editor_id();
        if let Some(index) = catalog.index_by_id(&current) {
            if draft_changed(&self.editor_draft(), catalog, index) {
                return true;
            }
        }
        self.action_drafts.borrow().iter().any(|(id, draft)| {
            *id != current
                && catalog
                    .index_by_id(id)
                    .is_some_and(|index| draft_changed(draft, catalog, index))
        })
    }

    /// Every action whose editor fields or cached draft differ from the
    /// catalog, paired with the options those values would save. Catalog order
    /// keeps the prompt and the save pass deterministic.
    pub(crate) fn pending_action_edits(
        &self,
        catalog: &crate::motion::Catalog,
    ) -> Vec<(usize, std::result::Result<ActionOptions, String>)> {
        let mut drafts = self.action_drafts.borrow().clone();
        let editor_id = self.action_editor_id();
        if !editor_id.is_empty() {
            let editor = self.editor_draft();
            match drafts
                .iter()
                .position(|entry| entry.0.as_str() == editor_id.as_str())
            {
                Some(index) => drafts[index].1 = editor,
                None => drafts.push((editor_id, editor)),
            }
        }
        let mut pending = Vec::new();
        for (index, action) in catalog.actions.iter().enumerate() {
            if action.removed {
                continue;
            }
            let Some(draft) = drafts
                .iter()
                .find(|entry| entry.0.as_str() == action.id.as_str())
                .map(|entry| &entry.1)
            else {
                continue;
            };
            if !draft_changed(draft, catalog, index) {
                continue;
            }
            pending.push((index, draft_options(draft, &action.options)));
        }
        pending
    }

    /// Drops every cached draft and reloads the editor from the catalog.
    pub(crate) fn discard_action_edits(&self, catalog: &crate::motion::Catalog) {
        self.action_drafts.borrow_mut().clear();
        let id = self.action_editor_id();
        if id.is_empty() {
            return;
        }
        let Some(index) = catalog.index_by_id(&id) else {
            return;
        };
        let (_, has_imported) = self.action_imported.get();
        self.show_action(Some(&catalog.actions[index]), has_imported, false);
        let action = &catalog.actions[index];
        let next = action
            .options
            .next
            .clone()
            .filter(|id| id != &action.id && catalog.index_by_id(id).is_some());
        let row = self
            .action_successors
            .borrow()
            .iter()
            .position(|choice| choice.as_deref() == next.as_deref())
            .unwrap_or(0);
        unsafe { SendMessageW(self.item(ACTION_NEXT), CB_SETCURSEL, row, 0) };
    }
}

/// Parses a draft exactly the way `Panel::action_options` parses the live
/// editor. Only the catalog-owned fields the editor does not show are carried
/// over from the saved options, so immediate enable/category changes survive.
pub(super) fn draft_options(
    draft: &ActionDraft,
    saved: &ActionOptions,
) -> std::result::Result<ActionOptions, String> {
    let optional_text = |text: &str| (!text.trim().is_empty()).then(|| text.to_owned());
    let parse = |text: &str, name: &str| {
        text.trim()
            .parse::<u16>()
            .map_err(|_| format!("{name}须为非负整数。"))
    };
    let foot = match (optional_text(&draft.foot_x), optional_text(&draft.foot_y)) {
        (None, None) => None,
        (Some(x), Some(y)) => Some([parse(&x, "脚点 X")?, parse(&y, "脚点 Y")?]),
        _ => return Err("请同时填写脚点 X 和 Y，或将两项都留空。".into()),
    };
    let trigger = draft.trigger.ok_or_else(|| "请选择触发方式。".to_owned())?;
    let options = ActionOptions {
        label: optional_text(&draft.label),
        foot,
        scale: parse(&draft.scale, "缩放")?,
        weight: parse(&draft.weight, "权重")?,
        speed_percent: draft.speed_percent,
        category: saved.category,
        autonomous: saved.autonomous,
        cooldown_seconds: saved.cooldown_seconds,
        period: saved.period,
        festival: saved.festival,
        no_mirror: draft.no_mirror,
        trigger: ACTION_TRIGGERS[trigger].0,
        next: draft.successor.clone(),
        disabled: saved.disabled,
        ..ActionOptions::default()
    };
    options.validate()?;
    Ok(options)
}

/// The editor always shows a builtin's catalog label, not the stored override
/// label, and it cannot show a successor that no longer resolves. Compare
/// against that same view so untouched values never count as a draft.
fn shown_options(catalog: &crate::motion::Catalog, index: usize) -> ActionOptions {
    let action = &catalog.actions[index];
    let mut options = action.options.clone();
    if action.imported {
        options.label = options.label.filter(|label| !label.trim().is_empty());
    } else {
        options.label = Some(action.label.clone());
    }
    options.next = action
        .options
        .next
        .clone()
        .filter(|id| id != &action.id && catalog.index_by_id(id).is_some());
    options
}

fn draft_changed(draft: &ActionDraft, catalog: &crate::motion::Catalog, index: usize) -> bool {
    match draft_options(draft, &catalog.actions[index].options) {
        Ok(options) => options != shown_options(catalog, index),
        Err(_) => true,
    }
}
