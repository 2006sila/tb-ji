//! Playback history: the actions that actually started playing, newest first.
//!
//! Only the action ID, trigger source and local timestamp are stored. Labels
//! are resolved from the current catalog when the history is shown, so a
//! renamed action shows its new label without a settings migration. Removing
//! an action drops its records, and moving a backup's conflicting imported
//! actions rewrites their IDs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{FILETIME, HWND, SYSTEMTIME};

use crate::{
    dialog::{self, Form},
    motion::Action,
    Pet, Result,
};

/// Maximum number of playback records kept in the settings file.
pub const LIMIT: usize = 50;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    #[default]
    Manual,
    Click,
    Autonomous,
    Idle,
    Event,
}

impl Reason {
    pub const ALL: [Reason; 5] = [
        Reason::Manual,
        Reason::Click,
        Reason::Autonomous,
        Reason::Idle,
        Reason::Event,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "手动",
            Self::Click => "点击",
            Self::Autonomous => "自主",
            Self::Idle => "闲置",
            Self::Event => "事件",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub reason: Reason,
    pub unix_seconds: u64,
}

/// Bounded playback history, newest record first.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Memory {
    pub entries: Vec<Entry>,
}

impl Memory {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Records one actual playback start at the front of the history.
    pub fn record(&mut self, id: &str, reason: Reason, unix_seconds: u64) {
        if id.trim().is_empty() {
            return;
        }
        self.entries.insert(
            0,
            Entry {
                id: id.to_owned(),
                reason,
                unix_seconds,
            },
        );
        self.entries.truncate(LIMIT);
    }

    /// Drops every record of an action that no longer exists.
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|entry| entry.id != id);
    }

    /// Rewrites imported action IDs that were renamed while restoring a
    /// backup. `renames` maps old file stems to their restored stems, matching
    /// the other settings that reference `imported:<stem>` IDs.
    pub fn rewrite_actions(&mut self, renames: &BTreeMap<String, String>) {
        if renames.is_empty() {
            return;
        }
        for entry in &mut self.entries {
            let Some(stem) = entry.id.strip_prefix("imported:") else {
                continue;
            };
            if let Some(replacement) = renames.get(stem) {
                entry.id = format!("imported:{replacement}");
            }
        }
    }

    /// Drops blank records and enforces the retention limit on loaded data.
    pub fn sanitize(&mut self) {
        self.entries.retain(|entry| !entry.id.trim().is_empty());
        self.entries.truncate(LIMIT);
    }
}

const EPOCH_DIFFERENCE_SECONDS: u64 = 11_644_473_600;

#[allow(non_snake_case)]
#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToLocalFileTime(lpFileTime: *const FILETIME, lpLocalFileTime: *mut FILETIME) -> i32;
    fn FileTimeToSystemTime(lpFileTime: *const FILETIME, lpSystemTime: *mut SYSTEMTIME) -> i32;
}

/// Formats a Unix timestamp in the current local time zone.
fn format_local(unix_seconds: u64) -> String {
    let Some(ticks) = unix_seconds
        .checked_add(EPOCH_DIFFERENCE_SECONDS)
        .and_then(|seconds| seconds.checked_mul(10_000_000))
    else {
        return "时间无效".into();
    };
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut time = SYSTEMTIME::default();
    let converted = unsafe {
        FileTimeToLocalFileTime(&file, &mut local) != 0
            && FileTimeToSystemTime(&local, &mut time) != 0
    };
    if !converted {
        return "时间无效".into();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

fn action_text(entry: &Entry, action: Option<&Action>) -> String {
    match action.filter(|action| !action.removed) {
        Some(action) if action.label.trim().is_empty() || action.label == entry.id => {
            entry.id.clone()
        }
        Some(action) => format!("{}（{}）", action.label, entry.id),
        None => format!("{}（已移除或不存在）", entry.id),
    }
}

fn matching_entries(memory: &Memory, filter: Option<Reason>) -> impl Iterator<Item = &Entry> {
    memory
        .entries
        .iter()
        .take(LIMIT)
        .filter(move |entry| filter.is_none_or(|reason| entry.reason == reason))
}

fn summary_text(memory: &Memory, filter: Option<Reason>) -> String {
    let total = memory.entries.len().min(LIMIT);
    match filter {
        None => format!("共 {total} 条 · 最近在前 · 最多保留 {LIMIT} 条 · 本地时间"),
        Some(reason) => {
            let shown = matching_entries(memory, Some(reason)).count();
            format!(
                "「{}」来源 {shown} 条／全部 {total} 条 · 最近在前",
                reason.label()
            )
        }
    }
}

fn history_text(actions: &[Action], memory: &Memory, filter: Option<Reason>) -> String {
    let entries: Vec<&Entry> = matching_entries(memory, filter).collect();
    if entries.is_empty() {
        return match filter {
            None => "暂无播放记录。\n\n动作实际开始播放后会记录在这里。".into(),
            Some(reason) => format!("没有「{}」来源的播放记录。", reason.label()),
        };
    }
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let action = actions
                .iter()
                .find(|action| action.id == entry.id && !action.removed);
            format!(
                "{:>2}.  {}  [{}]  {}",
                index + 1,
                format_local(entry.unix_seconds),
                entry.reason.label(),
                action_text(entry, action)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const ID_LIST: u16 = 101;
const ID_FILTER_ALL: u16 = 110;
const ID_FILTER_FIRST: u16 = 111;
const ID_FILTER_LAST: u16 = ID_FILTER_FIRST + Reason::ALL.len() as u16 - 1;
const ID_CLEAR: u16 = 120;

enum Choice {
    Filter(Option<Reason>),
    Clear,
}

fn confirm_clear(owner: HWND, count: usize, dark: bool) -> Result<bool> {
    let mut form = Form::styled("清空播放历史", 334, 116, dark);
    form.heading("确认清空播放历史？", 16, 14, 302, 22);
    form.caption(
        &format!("将删除全部 {count} 条播放记录，此操作无法撤销。"),
        16,
        42,
        302,
        14,
    );
    form.primary(1, "确认清空", 172, 74, 72, 20);
    form.button(2, "取消", 252, 74, 66, 20);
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

impl Pet {
    pub(crate) fn show_play_history(&mut self) -> Result<()> {
        let mut filter: Option<Reason> = None;
        loop {
            let dark = self.store.settings.settings_studio;
            let summary = summary_text(&self.store.settings.play_history, filter);
            let body = history_text(
                &self.catalog.actions,
                &self.store.settings.play_history,
                filter,
            );
            let mut form = Form::styled("播放历史", 350, 245, dark);
            form.heading("播放历史", 14, 10, 322, 16);
            form.caption(&summary, 14, 27, 322, 14);

            let filter_buttons = std::iter::once((ID_FILTER_ALL, None)).chain(
                Reason::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, reason)| (ID_FILTER_FIRST + index as u16, Some(reason))),
            );
            for (index, (id, reason)) in filter_buttons.enumerate() {
                let active = reason == filter;
                let label = match reason {
                    Some(reason) if active => format!("【{}】", reason.label()),
                    Some(reason) => reason.label().to_owned(),
                    None if active => "【全部】".to_owned(),
                    None => "全部".to_owned(),
                };
                let x = 14 + index as i16 * 54;
                form.button(id, &label, x, 44, 52, 19);
            }

            form.notes(ID_LIST, &body, 14, 68, 322, 146);
            form.button(ID_CLEAR, "清空历史", 14, 218, 72, 21);
            form.caption("清空后立即保存", 94, 222, 168, 14);
            form.primary(2, "关闭", 270, 218, 66, 21);

            let owner = self.tool_owner();
            let mut choice = None;
            let opened = form.run(owner, |_, id| {
                if id == ID_FILTER_ALL {
                    choice = Some(Choice::Filter(None));
                    return true;
                }
                if (ID_FILTER_FIRST..=ID_FILTER_LAST).contains(&id) {
                    choice = Some(Choice::Filter(Some(
                        Reason::ALL[(id - ID_FILTER_FIRST) as usize],
                    )));
                    return true;
                }
                if id == ID_CLEAR {
                    choice = Some(Choice::Clear);
                    return true;
                }
                false
            });
            if let Err(error) = opened {
                dialog::error(owner, &format!("无法打开播放历史：{error}"));
                return Ok(());
            }
            match choice {
                Some(Choice::Filter(next)) => filter = next,
                Some(Choice::Clear) => {
                    let count = self.store.settings.play_history.len();
                    if count == 0 {
                        continue;
                    }
                    let confirmed = match confirm_clear(owner, count, dark) {
                        Ok(confirmed) => confirmed,
                        Err(error) => {
                            dialog::error(owner, &format!("无法打开清空确认：{error}"));
                            continue;
                        }
                    };
                    if !confirmed {
                        continue;
                    }
                    let previous = std::mem::take(&mut self.store.settings.play_history);
                    let was_dirty = self.store.dirty;
                    self.store.dirty = true;
                    if let Err(error) = self.store.save() {
                        self.store.settings.play_history = previous;
                        self.store.dirty = was_dirty;
                        dialog::error(owner, &format!("无法保存播放历史：{error}"));
                    }
                }
                None => break,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::motion::{ActionOptions, Playback, Source};

    fn action(id: &str, label: &str) -> Action {
        Action {
            id: id.into(),
            label: label.into(),
            source: Source {
                path: PathBuf::from(format!("{id}.webm")),
                canvas: [640, 640],
                foot: [320, 616],
            },
            playback: Playback::Once,
            options: ActionOptions::default(),
            imported: id.starts_with("imported:"),
            hidden: false,
            removed: false,
        }
    }

    #[test]
    fn record_keeps_newest_first_and_caps_at_limit() {
        let mut memory = Memory::default();
        assert!(memory.is_empty());
        for index in 0..LIMIT + 5 {
            memory.record(
                &format!("clip{index}"),
                Reason::Manual,
                1_700_000_000 + index as u64,
            );
        }
        assert_eq!(memory.len(), LIMIT);
        assert_eq!(memory.entries.first().unwrap().id, "clip54");
        assert_eq!(memory.entries.first().unwrap().unix_seconds, 1_700_000_054);
        assert_eq!(memory.entries.last().unwrap().id, "clip5");
        assert!(memory
            .entries
            .iter()
            .all(|entry| entry.reason == Reason::Manual));
    }

    #[test]
    fn record_keeps_repeated_plays_and_drops_blank_ids() {
        let mut memory = Memory::default();
        memory.record("wave", Reason::Click, 10);
        memory.record("wave", Reason::Event, 20);
        memory.record("", Reason::Idle, 30);
        memory.record("   ", Reason::Autonomous, 40);
        assert_eq!(memory.len(), 2);
        assert_eq!(memory.entries[0].reason, Reason::Event);
        assert_eq!(memory.entries[0].unix_seconds, 20);
        assert_eq!(memory.entries[1].reason, Reason::Click);
        assert_eq!(memory.entries[1].id, "wave");
    }

    #[test]
    fn remove_drops_every_record_of_the_action_only() {
        let mut memory = Memory::default();
        memory.record("wave", Reason::Manual, 1);
        memory.record("imported:foo", Reason::Click, 2);
        memory.record("wave", Reason::Event, 3);
        memory.remove("wave");
        assert_eq!(memory.len(), 1);
        assert_eq!(memory.entries[0].id, "imported:foo");
        memory.remove("missing");
        assert_eq!(memory.len(), 1);
    }

    #[test]
    fn rewrite_actions_updates_imported_stems_only() {
        let mut memory = Memory::default();
        memory.record("wave", Reason::Manual, 1);
        memory.record("imported:foo", Reason::Click, 2);
        memory.record("imported:foo", Reason::Event, 3);
        memory.record("imported:keep", Reason::Idle, 4);
        memory.record("foo", Reason::Autonomous, 5);
        let renames = BTreeMap::from([("foo".to_owned(), "foo_2".to_owned())]);
        memory.rewrite_actions(&renames);
        let ids: Vec<&str> = memory
            .entries
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "foo",
                "imported:keep",
                "imported:foo_2",
                "imported:foo_2",
                "wave"
            ]
        );
        assert_eq!(memory.entries[2].reason, Reason::Event);
        assert_eq!(memory.entries[2].unix_seconds, 3);
        memory.rewrite_actions(&BTreeMap::new());
        assert_eq!(memory.len(), 5);
    }

    #[test]
    fn sanitize_removes_blank_entries_and_truncates_loaded_history() {
        let mut memory = Memory::default();
        for index in 0..LIMIT + 2 {
            memory.entries.push(Entry {
                id: if index == 1 {
                    "   ".into()
                } else {
                    format!("clip{index}")
                },
                reason: Reason::Click,
                unix_seconds: index as u64,
            });
        }
        assert_eq!(memory.len(), LIMIT + 2);
        memory.sanitize();
        assert_eq!(memory.len(), LIMIT);
        assert_eq!(memory.entries[0].id, "clip0");
        assert_eq!(memory.entries.last().unwrap().id, "clip50");
        assert!(memory
            .entries
            .iter()
            .all(|entry| !entry.id.trim().is_empty()));
        assert_eq!(memory.entries[1].id, "clip2");
    }

    #[test]
    fn serde_round_trip_keeps_reason_and_timestamp() {
        let mut memory = Memory::default();
        for (index, reason) in Reason::ALL.into_iter().enumerate() {
            memory.record("imported:foo", reason, 1_700_000_000 + index as u64);
        }
        let json = serde_json::to_string(&memory).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["entries"][0]["reason"], "event");
        assert_eq!(value["entries"][0]["unixSeconds"], 1_700_000_004);
        let decoded: Memory = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.entries, memory.entries);
        let empty: Memory = serde_json::from_str("{}").unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn display_uses_newest_first_filter_and_current_catalog_labels() {
        let mut actions = vec![action("wave", "挥手"), action("imported:foo", "新名字")];
        let mut removed = action("gone", "旧名字");
        removed.removed = true;
        actions.push(removed);

        let mut memory = Memory::default();
        memory.record("vanished", Reason::Idle, 1_700_000_070);
        memory.record("wave", Reason::Click, 1_700_000_080);
        memory.record("imported:foo", Reason::Autonomous, 1_700_000_090);
        memory.record("gone", Reason::Event, 1_700_000_100);

        let text = history_text(&actions, &memory, None);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with(" 1."));
        assert!(lines[0].contains("[事件]"));
        assert!(lines[0].contains("gone（已移除或不存在）"));
        assert!(!lines[0].contains("旧名字"));
        assert!(lines[1].contains("新名字（imported:foo）"));
        assert!(lines[1].contains("[自主]"));
        assert!(lines[2].contains("挥手（wave）"));
        assert!(lines[2].contains("[点击]"));
        assert!(lines[3].contains("vanished（已移除或不存在）"));
        let stamps: Vec<&str> = lines.iter().map(|line| &line[5..24]).collect();
        assert!(stamps.iter().all(|stamp| stamp.len() == 19));
        assert!(stamps[0] > stamps[1] && stamps[1] > stamps[2] && stamps[2] > stamps[3]);

        let clicks = history_text(&actions, &memory, Some(Reason::Click));
        assert_eq!(clicks.lines().count(), 1);
        assert!(clicks.contains("挥手（wave）"));
        assert!(history_text(&actions, &Memory::default(), None).contains("暂无播放记录"));
        assert!(history_text(&actions, &memory, Some(Reason::Manual))
            .contains("没有「手动」来源的播放记录"));
    }

    #[test]
    fn summary_counts_filtered_records_and_limit() {
        let mut memory = Memory::default();
        memory.record("a", Reason::Click, 1);
        memory.record("b", Reason::Idle, 2);
        memory.record("c", Reason::Click, 3);
        assert!(summary_text(&memory, None).contains("共 3 条"));
        let clicks = summary_text(&memory, Some(Reason::Click));
        assert!(clicks.contains("「点击」来源 2 条"));
        assert!(clicks.contains("全部 3 条"));
    }

    #[test]
    fn local_time_formats_valid_timestamp_and_rejects_overflow() {
        let formatted = format_local(1_700_000_000);
        assert_eq!(formatted.len(), 19);
        assert_eq!(&formatted[4..5], "-");
        assert_eq!(&formatted[7..8], "-");
        assert_eq!(&formatted[10..11], " ");
        assert_eq!(&formatted[13..14], ":");
        assert_eq!(&formatted[16..17], ":");
        assert_eq!(format_local(u64::MAX), "时间无效");
    }
}
