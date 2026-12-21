use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::HWND;

use crate::{
    config::Settings,
    dialog::{self, Form},
    panel, Pet, Result,
};

const CUSTOM_SLOTS: usize = 3;
const WORK_INTERVAL_SECONDS: u16 = 120;
const LIVELY_INTERVAL_SECONDS: u16 = 20;
const LOW_SPEECH_MINUTES: f64 = 30.;
const NORMAL_SPEECH_MINUTES: f64 = 8.;

/// The only settings a mode owns. Click behaviour, sleep, reminders, avatar,
/// actions, position and companion data are deliberately absent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Snapshot {
    autonomy_enabled: bool,
    autonomy_interval_seconds: u16,
    wander_enabled: bool,
    speech_enabled: bool,
    speech_interval_minutes: f64,
    proximity_reaction_enabled: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            autonomy_enabled: true,
            autonomy_interval_seconds: 60,
            wander_enabled: false,
            speech_enabled: true,
            speech_interval_minutes: NORMAL_SPEECH_MINUTES,
            proximity_reaction_enabled: true,
        }
    }
}

impl Snapshot {
    fn capture(settings: &Settings) -> Self {
        Self {
            autonomy_enabled: settings.autonomy_enabled,
            autonomy_interval_seconds: settings.autonomy_interval_seconds,
            wander_enabled: settings.wander_enabled,
            speech_enabled: settings.speech_enabled,
            speech_interval_minutes: settings.speech_interval_minutes,
            proximity_reaction_enabled: settings.proximity_reaction_enabled,
        }
    }

    fn write(&self, settings: &mut Settings) {
        settings.autonomy_enabled = self.autonomy_enabled;
        settings.autonomy_interval_seconds = self.autonomy_interval_seconds;
        settings.wander_enabled = self.wander_enabled;
        settings.speech_enabled = self.speech_enabled;
        settings.speech_interval_minutes = self.speech_interval_minutes;
        settings.proximity_reaction_enabled = self.proximity_reaction_enabled;
    }

    fn summary(&self) -> String {
        format!(
            "活动{}({}秒) 巡游{} 对话{}({}分) 靠近{}",
            on_off(self.autonomy_enabled),
            self.autonomy_interval_seconds,
            on_off(self.wander_enabled),
            on_off(self.speech_enabled),
            minutes(self.speech_interval_minutes),
            on_off(self.proximity_reaction_enabled),
        )
    }
}

/// Quiet only turns the four switches off and keeps the user's intervals.
fn builtin(id: u32, current: &Snapshot) -> Option<(&'static str, Snapshot)> {
    match id {
        100 => Some((
            "工作",
            Snapshot {
                autonomy_enabled: true,
                autonomy_interval_seconds: WORK_INTERVAL_SECONDS,
                wander_enabled: false,
                speech_enabled: true,
                speech_interval_minutes: LOW_SPEECH_MINUTES,
                proximity_reaction_enabled: true,
            },
        )),
        101 => Some((
            "娱乐",
            Snapshot {
                autonomy_enabled: true,
                autonomy_interval_seconds: LIVELY_INTERVAL_SECONDS,
                wander_enabled: true,
                speech_enabled: true,
                speech_interval_minutes: NORMAL_SPEECH_MINUTES,
                proximity_reaction_enabled: true,
            },
        )),
        102 => Some((
            "安静",
            Snapshot {
                autonomy_enabled: false,
                wander_enabled: false,
                speech_enabled: false,
                proximity_reaction_enabled: false,
                ..current.clone()
            },
        )),
        _ => None,
    }
}

/// Persisted mode state: three custom slots plus the snapshot captured before
/// the last switch, so the previous settings survive a restart.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Modes {
    slots: [Option<Snapshot>; CUSTOM_SLOTS],
    previous: Option<Snapshot>,
}

impl Modes {
    pub(super) fn has_slot(&self, i: usize) -> bool {
        i < CUSTOM_SLOTS && self.slots[i].is_some()
    }

    pub(super) fn can_restore(&self) -> bool {
        self.previous.is_some()
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "开启"
    } else {
        "关闭"
    }
}

fn minutes(value: f64) -> String {
    if value.fract() == 0. {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// Every option whose stored value differs, with its before and after value.
fn diff_lines(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut lines = Vec::new();
    if before.autonomy_enabled != after.autonomy_enabled {
        lines.push(format!(
            "自主活动：{} → {}",
            on_off(before.autonomy_enabled),
            on_off(after.autonomy_enabled)
        ));
    }
    if before.autonomy_interval_seconds != after.autonomy_interval_seconds {
        lines.push(format!(
            "自主活动间隔：{} 秒 → {} 秒",
            before.autonomy_interval_seconds, after.autonomy_interval_seconds
        ));
    }
    if before.wander_enabled != after.wander_enabled {
        lines.push(format!(
            "自主巡游：{} → {}",
            on_off(before.wander_enabled),
            on_off(after.wander_enabled)
        ));
    }
    if before.speech_enabled != after.speech_enabled {
        lines.push(format!(
            "主动对话（随机自言自语）：{} → {}",
            on_off(before.speech_enabled),
            on_off(after.speech_enabled)
        ));
    }
    if before.speech_interval_minutes != after.speech_interval_minutes {
        lines.push(format!(
            "主动对话间隔（台词间隔）：{} 分钟 → {} 分钟",
            minutes(before.speech_interval_minutes),
            minutes(after.speech_interval_minutes)
        ));
    }
    if before.proximity_reaction_enabled != after.proximity_reaction_enabled {
        lines.push(format!(
            "鼠标靠近反应：{} → {}",
            on_off(before.proximity_reaction_enabled),
            on_off(after.proximity_reaction_enabled)
        ));
    }
    lines
}

/// Shows the exact options that will change and returns only after the user
/// confirms; an already matching snapshot still gets an explicit notice.
fn confirm_changes(
    owner: HWND,
    title: &str,
    confirm: &str,
    before: &Snapshot,
    after: &Snapshot,
    dark: bool,
) -> Result<bool> {
    let lines = diff_lines(before, after);
    let rows = lines.len() as i16;
    let button_y = 68 + rows * 16;
    let mut form = Form::styled("确认切换", 334, 102 + rows * 16, dark);
    form.heading(title, 16, 14, 302, 22);
    if lines.is_empty() {
        form.caption("当前设置已符合，无需变更。", 16, 42, 302, 14);
        form.primary(1, "知道了", 254, button_y, 64, 18);
    } else {
        form.caption("将调整以下设置：", 16, 42, 302, 14);
        for (i, line) in lines.iter().enumerate() {
            form.caption(line, 20, 62 + i as i16 * 16, 298, 14);
        }
        form.primary(1, confirm, 254, button_y, 64, 18);
        form.button(2, "取消", 182, button_y, 64, 18);
    }
    let mut confirmed = false;
    form.run(owner, |_, id| {
        if id == 1 {
            confirmed = true;
            return true;
        }
        false
    })?;
    Ok(confirmed)
}

fn notice(owner: HWND, title: &str, heading: &str, dark: bool) -> Result<()> {
    let mut form = Form::styled(title, 300, 106, dark);
    form.heading(heading, 16, 14, 268, 22);
    form.caption("当前设置已保存，可随时应用。", 16, 42, 268, 14);
    form.primary(1, "知道了", 218, 68, 66, 18);
    form.run(owner, |_, id| id == 1)?;
    Ok(())
}

enum Choice {
    Save(usize),
    Apply(usize),
    Builtin(u32),
    Restore,
}

impl Pet {
    pub(super) fn preset_command(&mut self, id: u32) -> Result<()> {
        if let Err(error) = self.run_preset_command(id) {
            eprintln!("模式操作失败：{error}");
            dialog::error(self.tool_owner(), &format!("模式操作失败：{error}"));
        }
        Ok(())
    }

    fn run_preset_command(&mut self, id: u32) -> Result<()> {
        match id {
            100..=102 => {
                let current = Snapshot::capture(&self.store.settings);
                let (name, target) = builtin(id, &current).expect("built-in preset id");
                let owner = self.tool_owner();
                self.apply_mode(owner, &format!("应用「{name}」模式"), target)
            }
            103..=105 => {
                let index = (id - 103) as usize;
                let Some(target) = self.store.settings.modes.slots[index].clone() else {
                    return Ok(());
                };
                let owner = self.tool_owner();
                self.apply_mode(owner, &format!("应用「自定义 {}」", index + 1), target)
            }
            106 => {
                let owner = self.tool_owner();
                self.restore_mode(owner)
            }
            107 => self.manage_modes(),
            _ => Ok(()),
        }
    }

    fn apply_mode(&mut self, owner: HWND, title: &str, target: Snapshot) -> Result<()> {
        let before = Snapshot::capture(&self.store.settings);
        let dark = self.store.settings.settings_studio;
        if !confirm_changes(owner, title, "应用", &before, &target, dark)? || before == target {
            return Ok(());
        }
        self.commit_mode(&before, &target, Some(before.clone()))
    }

    fn restore_mode(&mut self, owner: HWND) -> Result<()> {
        let Some(previous) = self.store.settings.modes.previous.clone() else {
            return Ok(());
        };
        let before = Snapshot::capture(&self.store.settings);
        let dark = self.store.settings.settings_studio;
        if !confirm_changes(owner, "恢复切换前设置", "恢复", &before, &previous, dark)? {
            return Ok(());
        }
        self.commit_mode(&before, &previous, None)
    }

    fn commit_mode(
        &mut self,
        before: &Snapshot,
        target: &Snapshot,
        restore: Option<Snapshot>,
    ) -> Result<()> {
        // Commit the preset and its undo point together before touching playback.
        let was_dirty = self.store.dirty;
        let old = std::mem::replace(&mut self.store.settings.modes.previous, restore);
        target.write(&mut self.store.settings);
        self.store.dirty = true;
        if let Err(error) = self.store.save() {
            before.write(&mut self.store.settings);
            self.store.settings.modes.previous = old;
            self.store.dirty = was_dirty;
            return Err(error);
        }
        self.dirty = true;
        self.refresh_mode_ui(before, target);
        if before.autonomy_enabled != target.autonomy_enabled
            || before.autonomy_interval_seconds != target.autonomy_interval_seconds
        {
            self.reset_autonomy();
        }
        if before.wander_enabled != target.wander_enabled {
            self.stop_walk_playback()?;
        }
        if before.speech_enabled != target.speech_enabled {
            self.speech_at = None;
            self.companion.reset_greetings();
        }
        if before.speech_interval_minutes != target.speech_interval_minutes {
            self.speech_at = None;
        }
        if before.proximity_reaction_enabled != target.proximity_reaction_enabled {
            self.desktop.next = None;
        }
        Ok(())
    }

    fn refresh_mode_ui(&self, before: &Snapshot, after: &Snapshot) {
        let Some(panel) = &self.panel else {
            return;
        };
        let allow_size = self.fixed_pixels.is_none();
        for (changed, field) in [
            (
                before.autonomy_enabled != after.autonomy_enabled,
                panel::AUTO_ENABLED,
            ),
            (
                before.autonomy_interval_seconds != after.autonomy_interval_seconds,
                panel::AUTO_INTERVAL,
            ),
            (
                before.wander_enabled != after.wander_enabled,
                panel::WANDER_ENABLED,
            ),
            (before.speech_enabled != after.speech_enabled, panel::SPEECH),
            (
                before.speech_interval_minutes != after.speech_interval_minutes,
                panel::SPEECH_INTERVAL,
            ),
            (
                before.proximity_reaction_enabled != after.proximity_reaction_enabled,
                panel::PROXIMITY,
            ),
        ] {
            if changed {
                panel.refresh_field(&self.store.settings, allow_size, field);
            }
        }
    }

    fn manage_modes(&mut self) -> Result<()> {
        let owner = self.tool_owner();
        loop {
            let can_restore = self.store.settings.modes.can_restore();
            let dark = self.store.settings.settings_studio;
            let mut choice = None;
            let mut form = Form::styled("配置预设", 334, 222, dark);
            form.heading("内置模式", 16, 13, 302, 16);
            for (i, (title, description)) in [
                ("工作", "偶尔互动，少打扰"),
                ("娱乐", "活跃互动，开启巡游"),
                ("安静", "关闭主动互动"),
            ]
            .into_iter()
            .enumerate()
            {
                form.card(
                    40 + i as u16,
                    title,
                    description,
                    16 + i as i16 * 103,
                    32,
                    96,
                    40,
                );
            }
            form.heading("自定义预设", 16, 83, 302, 14);
            for i in 0..CUSTOM_SLOTS {
                let y = 103 + i as i16 * 28;
                let title = format!("自定义 {}", i + 1);
                form.label(&title, 16, y, 46, 14);
                match &self.store.settings.modes.slots[i] {
                    Some(slot) => {
                        form.button(10 + i as u16, "更新", 216, y + 2, 46, 18);
                        form.button(20 + i as u16, "应用", 272, y + 2, 46, 18);
                        let summary = slot.summary();
                        form.caption(&summary, 16, y + 12, 196, 14);
                    }
                    None => {
                        form.button(10 + i as u16, "保存当前", 252, y + 2, 66, 18);
                        form.caption("未保存", 64, y, 85, 14);
                    }
                }
            }
            const FOOTER_Y: i16 = 190;
            if can_restore {
                form.button(30, "恢复切换前设置", 16, FOOTER_Y, 88, 19);
            }
            form.primary(2, "关闭", 252, FOOTER_Y, 66, 19);
            form.run(owner, |_, id| match id {
                10..=12 => {
                    choice = Some(Choice::Save((id - 10) as usize));
                    true
                }
                20..=22 => {
                    choice = Some(Choice::Apply((id - 20) as usize));
                    true
                }
                40..=42 => {
                    choice = Some(Choice::Builtin(100 + u32::from(id - 40)));
                    true
                }
                30 => {
                    choice = Some(Choice::Restore);
                    true
                }
                _ => false,
            })?;
            match choice {
                Some(Choice::Save(index)) => {
                    let was_empty = self.store.settings.modes.slots[index].is_none();
                    let stale = self.store.settings.modes.slots[index]
                        .replace(Snapshot::capture(&self.store.settings));
                    let was_dirty = self.store.dirty;
                    self.store.dirty = true;
                    if let Err(error) = self.store.save() {
                        self.store.settings.modes.slots[index] = stale;
                        self.store.dirty = was_dirty;
                        return Err(error);
                    }
                    let heading = if was_empty {
                        format!("已保存到自定义 {}", index + 1)
                    } else {
                        format!("已更新自定义 {}", index + 1)
                    };
                    notice(owner, "保存成功", &heading, dark)?;
                }
                Some(Choice::Apply(index)) => {
                    if let Some(target) = self.store.settings.modes.slots[index].clone() {
                        self.apply_mode(owner, &format!("应用「自定义 {}」", index + 1), target)?;
                    }
                }
                Some(Choice::Builtin(id)) => self.preset_command(id)?,
                Some(Choice::Restore) => self.restore_mode(owner)?,
                None => break,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings::default()
    }

    fn preset(id: u32) -> Snapshot {
        builtin(id, &Snapshot::default()).unwrap().1
    }

    #[test]
    fn builtins_match_their_documented_profiles() {
        let work = preset(100);
        assert!(work.autonomy_enabled && !work.wander_enabled);
        assert!(work.speech_enabled && work.autonomy_interval_seconds == WORK_INTERVAL_SECONDS);
        assert!(work.proximity_reaction_enabled);
        assert!(work.speech_interval_minutes > NORMAL_SPEECH_MINUTES);

        let fun = preset(101);
        assert!(fun.autonomy_enabled && fun.wander_enabled);
        assert!(fun.speech_enabled && fun.proximity_reaction_enabled);
        assert!(fun.autonomy_interval_seconds < work.autonomy_interval_seconds);
        assert_eq!(fun.speech_interval_minutes, NORMAL_SPEECH_MINUTES);

        let quiet = builtin(102, &work).unwrap().1;
        assert!(!quiet.autonomy_enabled);
        assert!(!quiet.wander_enabled);
        assert!(!quiet.speech_enabled);
        assert!(!quiet.proximity_reaction_enabled);
        assert_eq!(
            quiet.autonomy_interval_seconds,
            work.autonomy_interval_seconds
        );
        assert_eq!(quiet.speech_interval_minutes, work.speech_interval_minutes);

        assert!(builtin(103, &work).is_none());
    }

    #[test]
    fn modes_report_slots_and_restore_state() {
        let mut modes = Modes::default();
        assert!(!modes.can_restore());
        for i in 0..CUSTOM_SLOTS {
            assert!(!modes.has_slot(i));
        }
        assert!(!modes.has_slot(3));
        assert!(!modes.has_slot(usize::MAX));

        modes.slots[1] = Some(preset(100));
        assert!(!modes.has_slot(0));
        assert!(modes.has_slot(1));
        assert!(modes.has_slot(2) == false);

        modes.previous = Some(preset(101));
        assert!(modes.can_restore());
    }

    #[test]
    fn modes_round_trip_across_a_restart() {
        let mut modes = Modes {
            slots: Default::default(),
            previous: Some(preset(100)),
        };
        modes.slots[2] = Some(Snapshot {
            autonomy_enabled: false,
            autonomy_interval_seconds: 95,
            wander_enabled: true,
            speech_enabled: true,
            speech_interval_minutes: 12.5,
            proximity_reaction_enabled: false,
        });
        let json = serde_json::to_string(&modes).unwrap();
        let restored: Modes = serde_json::from_str(&json).unwrap();
        assert!(restored.can_restore());
        assert_eq!(restored.previous, modes.previous);
        assert!(restored.has_slot(2));
        assert!(!restored.has_slot(0));
        assert_eq!(restored.slots[2], modes.slots[2]);
    }

    #[test]
    fn missing_fields_fall_back_to_an_empty_store() {
        let restored: Modes = serde_json::from_str("{}").unwrap();
        assert!(!restored.can_restore());
        assert!(!restored.has_slot(0));
    }

    #[test]
    fn diff_lists_every_changed_option_with_old_and_new_values() {
        let mut before = Snapshot::default();
        before.autonomy_enabled = false;
        before.autonomy_interval_seconds = 45;
        before.wander_enabled = false;
        before.speech_enabled = true;
        before.speech_interval_minutes = 8.;
        before.proximity_reaction_enabled = true;
        let after = preset(101);
        let lines = diff_lines(&before, &after);
        assert_eq!(
            lines,
            vec![
                "自主活动：关闭 → 开启",
                "自主活动间隔：45 秒 → 20 秒",
                "自主巡游：关闭 → 开启",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
        );
    }

    #[test]
    fn quiet_lists_disabled_categories() {
        let before = preset(100);
        let after = builtin(102, &before).unwrap().1;
        let lines = diff_lines(&before, &after);
        assert!(lines.contains(&"自主活动：开启 → 关闭".to_owned()));
        assert!(lines.contains(&"主动对话（随机自言自语）：开启 → 关闭".to_owned()));
        assert!(lines.contains(&"鼠标靠近反应：开启 → 关闭".to_owned()));
        assert!(!lines.iter().any(|line| line.contains("间隔")));
        assert!(!lines.iter().any(|line| line.contains("自主巡游")));
        assert!(diff_lines(&after, &after).is_empty());
    }

    #[test]
    fn quiet_keeps_user_intervals() {
        let mut before = preset(100);
        before.autonomy_interval_seconds = 95;
        before.speech_interval_minutes = 12.5;
        let after = builtin(102, &before).unwrap().1;
        assert_eq!(after.autonomy_interval_seconds, 95);
        assert_eq!(after.speech_interval_minutes, 12.5);
        assert!(!after.autonomy_enabled);
        assert!(diff_lines(&before, &after)
            .iter()
            .all(|line| !line.contains("间隔") && !line.contains("分钟")));
    }

    #[test]
    fn snapshot_only_writes_mode_owned_fields() {
        let mut current = settings();
        current.click_mode = crate::config::ClickMode::Off;
        current.idle_state_enabled = true;
        current.avatar_path = Some("avatar.png".into());
        current.custom_lines = vec!["你好".into()];
        current.x = Some(123);
        current.y = Some(-45);
        let companion = current.companion.clone();
        let reminders = serde_json::to_value(&current.reminders).unwrap();
        let target = builtin(102, &Snapshot::capture(&current)).unwrap().1;
        target.write(&mut current);
        assert_eq!(Snapshot::capture(&current), target);
        assert_eq!(current.click_mode, crate::config::ClickMode::Off);
        assert!(current.idle_state_enabled);
        assert_eq!(
            current.avatar_path.as_deref(),
            Some(std::path::Path::new("avatar.png"))
        );
        assert_eq!(current.custom_lines, vec!["你好".to_owned()]);
        assert_eq!((current.x, current.y), (Some(123), Some(-45)));
        assert_eq!(current.companion, companion);
        assert_eq!(serde_json::to_value(&current.reminders).unwrap(), reminders);
    }

    #[test]
    fn summary_uses_compact_units() {
        let summary = preset(100).summary();
        assert_eq!(summary, "活动开启(120秒) 巡游关闭 对话开启(30分) 靠近开启");
    }
}
