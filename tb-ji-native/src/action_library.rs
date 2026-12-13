//! Search, filtering and ordering rules for the action library.
//!
//! Everything here is pure data so the panel only has to read the current
//! query, filter and [`LibraryMemory`] and ask for the rows to show. Favourites
//! and recently played IDs live in `Settings::action_library`; both lists are
//! bounded and de-duplicated here rather than in the window code.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::motion::{Action, Trigger};

/// How many recently played IDs are retained, newest first.
pub const RECENT_LIMIT: usize = 12;
/// Favourites are small strings; the cap only stops a corrupt file from
/// growing the settings without bound.
pub const FAVORITE_LIMIT: usize = 200;

/// The filter shown in the library's drop-down, in display order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Filter {
    #[default]
    All,
    Favorites,
    Recent,
    Trigger(Trigger),
}

pub const FILTERS: [Filter; 10] = [
    Filter::All,
    Filter::Favorites,
    Filter::Recent,
    Filter::Trigger(Trigger::Manual),
    Filter::Trigger(Trigger::Click),
    Filter::Trigger(Trigger::Idle),
    Filter::Trigger(Trigger::ClickIdle),
    Filter::Trigger(Trigger::SleepStart),
    Filter::Trigger(Trigger::SleepLoop),
    Filter::Trigger(Trigger::SleepEnd),
];

impl Filter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Favorites => "收藏",
            Self::Recent => "最近播放",
            Self::Trigger(Trigger::Manual) => "手动",
            Self::Trigger(Trigger::Click) => "点击",
            Self::Trigger(Trigger::Idle) => "空闲",
            Self::Trigger(Trigger::ClickIdle) => "点击＋空闲",
            Self::Trigger(Trigger::SleepStart) => "入睡",
            Self::Trigger(Trigger::SleepLoop) => "睡眠循环",
            Self::Trigger(Trigger::SleepEnd) => "醒来",
        }
    }

    pub fn from_index(index: usize) -> Self {
        FILTERS.get(index).copied().unwrap_or_default()
    }

    fn accepts(
        self,
        index: usize,
        action: &Action,
        memory: &LibraryMemory,
        sleep: Option<[usize; 3]>,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Favorites => memory.is_favorite(&action.id),
            Self::Recent => memory.recent_rank(&action.id).is_some(),
            Self::Trigger(trigger) => {
                let role = sleep.and_then(|group| group.iter().position(|&clip| clip == index));
                let effective = role.map_or(action.options.trigger, |i| {
                    [Trigger::SleepStart, Trigger::SleepLoop, Trigger::SleepEnd][i]
                });
                effective.includes(trigger)
            }
        }
    }
}

/// Candidate catalog rows that pass the query and filter, in display order.
///
/// `candidates` is the caller's already-permission-filtered set of catalog
/// indexes (the editable clips). The returned indexes point into `actions`, so
/// the panel can keep the real catalog index for every visible row. The recent
/// filter is ordered newest first; every other filter keeps catalog order.
/// `sleep` is `catalog.bindings.sleep`: its three clips join the matching
/// sleep filters by role even though their player trigger stays unchanged.
pub fn visible(
    actions: &[Action],
    candidates: &[usize],
    query: &str,
    filter: Filter,
    memory: &LibraryMemory,
    sleep: Option<[usize; 3]>,
) -> Vec<usize> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut shown: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&index| {
            let Some(action) = actions.get(index) else {
                return false;
            };
            filter.accepts(index, action, memory, sleep) && matches_tokens(action, &tokens)
        })
        .collect();
    if filter == Filter::Recent {
        shown.sort_by_key(|&index| {
            actions
                .get(index)
                .and_then(|action| memory.recent_rank(&action.id))
                .unwrap_or(usize::MAX)
        });
    }
    shown
}

fn matches_tokens(action: &Action, tokens: &[&str]) -> bool {
    tokens.iter().all(|token| matches_query(action, token))
}

fn matches_query(action: &Action, token: &str) -> bool {
    contains_ignore_ascii_case(&action.label, token)
        || contains_ignore_ascii_case(&action.id, token)
        || action
            .source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| contains_ignore_ascii_case(stem, token))
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return true;
    }
    let haystack = haystack.as_bytes();
    haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// `"640 × 640"`, or `None` while an imported clip's canvas is still unknown.
pub fn format_size([width, height]: [u32; 2]) -> Option<String> {
    (width > 0 && height > 0).then(|| format!("{width} × {height}"))
}

/// Short and precise: one decimal below ten seconds, `m:ss` afterwards.
pub fn format_duration(duration: Duration) -> String {
    if duration.as_millis() < 10_000 {
        format!("{:.1} 秒", duration.as_secs_f64())
    } else {
        let seconds = duration.as_secs();
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Size and duration shown next to the editor; missing parts are omitted.
pub fn format_clip(canvas: [u32; 2], duration: Option<Duration>) -> String {
    match (format_size(canvas), duration) {
        (Some(size), Some(duration)) => format!("{size} · {}", format_duration(duration)),
        (Some(size), None) => size,
        (None, Some(duration)) => format!("时长 {}", format_duration(duration)),
        (None, None) => "尺寸未知".to_owned(),
    }
}

/// Persisted favourites and recently played action IDs.
///
/// `Settings` should hold one field:
/// `pub action_library: crate::action_library::LibraryMemory`, so the JSON keys
/// are `actionLibrary: { favorites: [...], recent: [...] }`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryMemory {
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
}

impl LibraryMemory {
    pub fn is_empty(&self) -> bool {
        self.favorites.is_empty() && self.recent.is_empty()
    }

    /// Drops duplicates and empty IDs, keeping the newest entries.
    pub fn sanitize(&mut self) {
        self.favorites.retain(|id| !id.is_empty());
        dedupe(&mut self.favorites);
        self.favorites.truncate(FAVORITE_LIMIT);
        self.recent.retain(|id| !id.is_empty());
        dedupe(&mut self.recent);
        self.recent.truncate(RECENT_LIMIT);
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|favorite| favorite == id)
    }

    /// Sets the favourite state to exactly `favorite`; returns whether it
    /// changed. Returns `false` for an empty ID.
    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> bool {
        if id.is_empty() {
            return false;
        }
        let present = self.is_favorite(id);
        if favorite == present {
            return false;
        }
        if favorite {
            self.favorites.insert(0, id.to_owned());
            self.favorites.truncate(FAVORITE_LIMIT);
        } else {
            self.favorites.retain(|kept| kept != id);
        }
        true
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        self.set_favorite(id, !self.is_favorite(id))
    }

    /// Moves `id` to the front of the recent list; returns whether it changed.
    pub fn mark_recent(&mut self, id: &str) -> bool {
        if id.is_empty() || self.recent.first().is_some_and(|head| head == id) {
            return false;
        }
        self.recent.retain(|kept| kept != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(RECENT_LIMIT);
        true
    }

    /// Zero-based recency; lower is more recent.
    pub fn recent_rank(&self, id: &str) -> Option<usize> {
        self.recent.iter().position(|kept| kept == id)
    }

    /// Drops every favourite and recent entry for an action that no longer
    /// exists; returns whether either list changed.
    pub fn forget(&mut self, id: &str) -> bool {
        let favorites = self.favorites.len();
        let recent = self.recent.len();
        self.favorites.retain(|kept| kept != id);
        self.recent.retain(|kept| kept != id);
        favorites != self.favorites.len() || recent != self.recent.len()
    }
}

fn dedupe(ids: &mut Vec<String>) {
    let mut index = 0;
    while index < ids.len() {
        if ids[..index].iter().any(|kept| kept == &ids[index]) {
            ids.remove(index);
        } else {
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::motion::{ActionOptions, Playback, Source};

    fn action(id: &str, label: &str, trigger: Trigger, path: &str) -> Action {
        Action {
            id: id.into(),
            label: label.into(),
            source: Source {
                path: PathBuf::from(path),
                canvas: [640, 640],
                foot: [320, 616],
            },
            playback: Playback::Once,
            options: ActionOptions {
                trigger,
                ..ActionOptions::default()
            },
            imported: false,
            hidden: false,
            removed: false,
        }
    }

    fn catalog() -> Vec<Action> {
        vec![
            action("wave", "挥手", Trigger::Manual, "wave.webm"),
            action("eat_in", "吃饭", Trigger::Manual, "eat_in.webm"),
            action("stretch", "伸展运动", Trigger::Idle, "Stretch-Clip.webm"),
            action("win-wave", "招手回应", Trigger::Click, "win.webm"),
        ]
    }

    #[test]
    fn search_reads_label_id_and_file_name_and_requires_every_word() {
        let actions = catalog();
        let candidates = [0, 1, 2, 3];
        let memory = LibraryMemory::default();
        let search =
            |query: &str| visible(&actions, &candidates, query, Filter::All, &memory, None);
        assert_eq!(search("挥"), vec![0]);
        assert_eq!(search("WAVE"), vec![0, 3]);
        assert_eq!(search("stretch"), vec![2]);
        assert_eq!(search("运动 伸展"), vec![2]);
        assert!(search("运动 吃饭").is_empty());
        assert_eq!(search("   "), candidates.to_vec());
    }

    #[test]
    fn filter_and_query_compose_without_losing_catalog_order() {
        let actions = catalog();
        let candidates = [0, 1, 2, 3];
        let mut memory = LibraryMemory::default();
        memory.set_favorite("win-wave", true);
        memory.set_favorite("wave", true);
        assert_eq!(
            visible(&actions, &candidates, "", Filter::Favorites, &memory, None),
            vec![0, 3]
        );
        assert_eq!(
            visible(
                &actions,
                &candidates,
                "回",
                Filter::Favorites,
                &memory,
                None
            ),
            vec![3]
        );
        assert_eq!(
            visible(
                &actions,
                &candidates,
                "",
                Filter::Trigger(Trigger::Idle),
                &memory,
                None
            ),
            vec![2]
        );
        assert!(visible(
            &actions,
            &candidates,
            "吃饭",
            Filter::Trigger(Trigger::Idle),
            &memory,
            None
        )
        .is_empty());
    }

    #[test]
    fn trigger_filters_include_the_dual_click_idle_class() {
        let actions = vec![
            action("click", "点击动作", Trigger::Click, "click.webm"),
            action("idle", "空闲动作", Trigger::Idle, "idle.webm"),
            action("both", "双类动作", Trigger::ClickIdle, "both.webm"),
            action("manual", "手动动作", Trigger::Manual, "manual.webm"),
            action("sleep", "入睡动作", Trigger::SleepStart, "sleep.webm"),
        ];
        let candidates = [0, 1, 2, 3, 4];
        let memory = LibraryMemory::default();
        let filter = |filter| visible(&actions, &candidates, "", filter, &memory, None);

        assert_eq!(filter(Filter::Trigger(Trigger::Click)), vec![0, 2]);
        assert_eq!(filter(Filter::Trigger(Trigger::Idle)), vec![1, 2]);
        assert_eq!(filter(Filter::Trigger(Trigger::ClickIdle)), vec![2]);
        assert_eq!(filter(Filter::Trigger(Trigger::Manual)), vec![3]);
        assert_eq!(filter(Filter::Trigger(Trigger::SleepStart)), vec![4]);
        assert!(filter(Filter::Trigger(Trigger::SleepLoop)).is_empty());
        assert_eq!(Filter::Trigger(Trigger::ClickIdle).label(), "点击＋空闲");
    }

    #[test]
    fn sleep_filters_use_binding_roles_for_builtin_clips() {
        let actions = vec![
            action("sleep_in", "入睡", Trigger::Manual, "sleep_in.webm"),
            action("sleep_loop", "睡眠循环", Trigger::Manual, "sleep_loop.webm"),
            action("sleep_out", "醒来", Trigger::Manual, "sleep_out.webm"),
            action(
                "custom_sleep",
                "自定义入睡",
                Trigger::SleepStart,
                "custom.webm",
            ),
            action("wave", "挥手", Trigger::Manual, "wave.webm"),
        ];
        let candidates = [0, 1, 2, 3, 4];
        let memory = LibraryMemory::default();
        let filter = |filter| visible(&actions, &candidates, "", filter, &memory, Some([0, 1, 2]));
        assert_eq!(filter(Filter::Trigger(Trigger::SleepStart)), vec![0, 3]);
        assert_eq!(filter(Filter::Trigger(Trigger::SleepLoop)), vec![1]);
        assert_eq!(filter(Filter::Trigger(Trigger::SleepEnd)), vec![2]);
        assert_eq!(filter(Filter::Trigger(Trigger::Manual)), vec![4]);
        assert!(visible(
            &actions,
            &candidates,
            "醒来",
            Filter::Trigger(Trigger::SleepStart),
            &memory,
            Some([0, 1, 2])
        )
        .is_empty());
        assert_eq!(
            visible(
                &actions,
                &[4, 3],
                "",
                Filter::Trigger(Trigger::SleepStart),
                &memory,
                Some([0, 1, 2])
            ),
            vec![3]
        );

        // The roles come from the binding, not from a rewritten player trigger.
        let without = |filter| visible(&actions, &candidates, "", filter, &memory, None);
        assert_eq!(without(Filter::Trigger(Trigger::SleepStart)), vec![3]);
        assert!(without(Filter::Trigger(Trigger::SleepLoop)).is_empty());
    }

    #[test]
    fn recent_filter_orders_newest_first_and_ignores_duplicates() {
        let actions = catalog();
        let candidates = [0, 1, 2, 3];
        let mut memory = LibraryMemory::default();
        assert!(memory.mark_recent("wave"));
        assert!(memory.mark_recent("stretch"));
        assert!(!memory.mark_recent("stretch"));
        assert!(memory.mark_recent("wave"));
        assert_eq!(memory.recent, vec!["wave", "stretch"]);
        assert_eq!(
            visible(&actions, &candidates, "", Filter::Recent, &memory, None),
            vec![0, 2]
        );
        for index in 0..(RECENT_LIMIT + 4) {
            memory.mark_recent(&format!("clip-{index}"));
        }
        assert_eq!(memory.recent.len(), RECENT_LIMIT);
        assert_eq!(memory.recent[0], format!("clip-{}", RECENT_LIMIT + 3));
    }

    #[test]
    fn favourites_toggle_and_sanitize_to_bounded_unique_ids() {
        let mut memory = LibraryMemory::default();
        assert!(memory.set_favorite("wave", true));
        assert!(!memory.set_favorite("wave", true));
        assert!(memory.is_favorite("wave"));
        assert!(memory.set_favorite("wave", false));
        assert!(!memory.is_favorite("wave"));
        assert!(!memory.set_favorite("", true));

        memory.favorites = vec!["b".into(), "a".into(), "b".into(), "".into()];
        memory.recent = vec!["c".into(), "c".into(), "".into()];
        memory.sanitize();
        assert_eq!(memory.favorites, vec!["b", "a"]);
        assert_eq!(memory.recent, vec!["c"]);
    }

    #[test]
    fn forgetting_a_removed_action_drops_its_favourite_and_recent_entries() {
        let mut memory = LibraryMemory::default();
        memory.set_favorite("gone", true);
        memory.set_favorite("kept", true);
        memory.mark_recent("gone");
        memory.mark_recent("mid");
        memory.mark_recent("kept");
        assert!(memory.forget("gone"));
        assert!(!memory.is_favorite("gone"));
        assert_eq!(memory.favorites, vec!["kept"]);
        assert_eq!(memory.recent, vec!["kept", "mid"]);
        assert!(!memory.forget("gone"));
        assert!(!memory.forget("never-seen"));
    }

    #[test]
    fn filter_index_round_trips_for_the_dropdown() {
        for (index, filter) in FILTERS.into_iter().enumerate() {
            assert_eq!(Filter::from_index(index), filter);
            assert!(!filter.label().is_empty());
        }
        assert_eq!(Filter::from_index(usize::MAX), Filter::All);
        assert_eq!(Filter::from_index(FILTERS.len()), Filter::All);
        assert_eq!(
            Filter::from_index(FILTERS.len() - 1),
            FILTERS[FILTERS.len() - 1]
        );
    }

    #[test]
    fn clip_metadata_omits_unknown_parts() {
        assert_eq!(format_size([640, 640]).as_deref(), Some("640 × 640"));
        assert_eq!(format_size([0, 0]), None);
        assert_eq!(format_duration(Duration::from_millis(2400)), "2.4 秒");
        assert_eq!(format_duration(Duration::from_secs(65)), "1:05");
        assert_eq!(
            format_clip([640, 640], Some(Duration::from_millis(2400))),
            "640 × 640 · 2.4 秒"
        );
        assert_eq!(
            format_clip([0, 0], Some(Duration::from_secs(65))),
            "时长 1:05"
        );
        assert_eq!(format_clip([0, 0], None), "尺寸未知");
    }
}
