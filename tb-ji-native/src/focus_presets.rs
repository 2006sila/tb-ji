use serde::{Deserialize, Serialize};

/// Most presets the settings combo lists. Saving past this limit rewrites the
/// selected preset so the list cannot grow without bound.
pub const MAX: usize = 8;

/// The same bounds the focus and break sliders expose.
const FOCUS_MINUTES: (u64, u64) = (5, 180);
const BREAK_MINUTES: (u64, u64) = (1, 60);

/// One saved focus/break pair. Selecting a preset only writes the duration
/// settings; the running session keeps its own deadline.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub focus_minutes: u64,
    pub break_minutes: u64,
}

impl Preset {
    /// Clamps to the slider ranges so a hand-edited file or a stale panel value
    /// cannot store a length the settings page refuses to display.
    pub fn new(focus_minutes: u64, break_minutes: u64) -> Self {
        Self {
            focus_minutes: focus_minutes.clamp(FOCUS_MINUTES.0, FOCUS_MINUTES.1),
            break_minutes: break_minutes.clamp(BREAK_MINUTES.0, BREAK_MINUTES.1),
        }
    }

    pub fn label(self) -> String {
        format!("专注 {} · 休息 {}", self.focus_minutes, self.break_minutes)
    }
}

pub fn defaults() -> Vec<Preset> {
    vec![Preset::new(25, 5), Preset::new(45, 10), Preset::new(15, 3)]
}

/// The preset a combo selection refers to.
pub fn get(presets: &[Preset], index: usize) -> Option<Preset> {
    presets.get(index).copied()
}

/// What [`save`] did, so the settings page can report it and select the right
/// row. `index` is always the preset that should now be selected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveOutcome {
    /// The same focus/break pair already exists; it was only selected.
    Selected(usize),
    /// The pair was appended as a new preset.
    Added(usize),
    /// The list is full, so the explicitly selected preset was overwritten.
    Replaced(usize),
}

impl SaveOutcome {
    pub fn index(self) -> usize {
        match self {
            Self::Selected(index) | Self::Added(index) | Self::Replaced(index) => index,
        }
    }

    /// Short status line for the focus page.
    pub fn status(self) -> &'static str {
        match self {
            Self::Selected(_) => "已选中相同的预设",
            Self::Added(_) => "已保存当前时长",
            Self::Replaced(_) => "预设已满，已覆盖当前选中项",
        }
    }
}

/// Caption for the save button: at the limit saving overwrites instead of
/// appending, so the button says so before the user clicks it.
pub fn save_label(presets: &[Preset]) -> &'static str {
    if presets.len() >= MAX {
        "覆盖选中预设"
    } else {
        "保存当前时长"
    }
}

/// Stores the current slider values and reports which preset was selected,
/// added, or overwritten. An equal preset is reused; at [`MAX`] the selected
/// preset is replaced instead of appending.
pub fn save(
    presets: &mut Vec<Preset>,
    active: usize,
    focus_minutes: u64,
    break_minutes: u64,
) -> SaveOutcome {
    let preset = Preset::new(focus_minutes, break_minutes);
    if let Some(index) = presets.iter().position(|saved| *saved == preset) {
        return SaveOutcome::Selected(index);
    }
    if presets.len() < MAX {
        presets.push(preset);
        return SaveOutcome::Added(presets.len() - 1);
    }
    let index = active.min(presets.len() - 1);
    presets[index] = preset;
    SaveOutcome::Replaced(index)
}

/// Repairs a loaded settings file: caps the list, clamps both durations, fills
/// an empty list with the defaults and keeps the selection in range.
pub fn normalize(presets: &mut Vec<Preset>, active: &mut usize) {
    presets.truncate(MAX);
    for preset in presets.iter_mut() {
        *preset = Preset::new(preset.focus_minutes, preset.break_minutes);
    }
    if presets.is_empty() {
        *presets = defaults();
        *active = 0;
    }
    *active = (*active).min(presets.len() - 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_common_rounds() {
        let presets = defaults();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0], Preset::new(25, 5));
        assert_eq!(presets[1], Preset::new(45, 10));
        assert_eq!(presets[2], Preset::new(15, 3));
    }

    #[test]
    fn save_reuses_an_existing_pair() {
        let mut presets = defaults();
        assert_eq!(save(&mut presets, 0, 45, 10), SaveOutcome::Selected(1));
        assert_eq!(presets.len(), 3);
    }

    #[test]
    fn save_clamps_before_storing() {
        let mut presets = defaults();
        assert_eq!(save(&mut presets, 0, 400, 0), SaveOutcome::Added(3));
        assert_eq!(presets[3], Preset::new(180, 1));
        assert_eq!(save_label(&presets), "保存当前时长");
    }

    #[test]
    fn save_at_the_limit_rewrites_the_selected_preset() {
        let mut presets = (0..MAX as u64)
            .map(|offset| Preset::new(10 + offset, 5))
            .collect::<Vec<_>>();
        assert_eq!(save(&mut presets, 2, 60, 15), SaveOutcome::Replaced(2));
        assert_eq!(presets.len(), MAX);
        assert_eq!(presets[2], Preset::new(60, 15));
        assert_eq!(save_label(&presets), "覆盖选中预设");
    }

    #[test]
    fn save_outcomes_carry_the_status_line() {
        let mut presets = defaults();
        assert_eq!(save(&mut presets, 0, 25, 5), SaveOutcome::Selected(0));
        assert_eq!(SaveOutcome::Selected(0).status(), "已选中相同的预设");
        assert_eq!(SaveOutcome::Added(3).index(), 3);
        assert_eq!(SaveOutcome::Added(3).status(), "已保存当前时长");
        assert_eq!(
            SaveOutcome::Replaced(2).status(),
            "预设已满，已覆盖当前选中项"
        );
    }

    #[test]
    fn normalize_repairs_loaded_values() {
        let mut presets = Vec::new();
        let mut active = 7;
        normalize(&mut presets, &mut active);
        assert_eq!(presets, defaults());
        assert_eq!(active, 0);

        let mut presets = vec![Preset::new(5, 1); MAX + 3];
        presets[0] = Preset {
            focus_minutes: 0,
            break_minutes: 0,
        };
        let mut active = 99;
        normalize(&mut presets, &mut active);
        assert_eq!(presets.len(), MAX);
        assert_eq!(active, MAX - 1);
        assert_eq!(presets[0], Preset::new(5, 1));
    }

    #[test]
    fn selection_reads_the_list_by_index() {
        let presets = defaults();
        assert_eq!(get(&presets, 1), Some(Preset::new(45, 10)));
        assert_eq!(get(&presets, presets.len()), None);
    }

    #[test]
    fn labels_show_both_durations() {
        assert_eq!(Preset::new(45, 10).label(), "专注 45 · 休息 10");
    }
}
