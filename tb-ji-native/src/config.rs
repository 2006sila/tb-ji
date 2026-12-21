use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

use crate::Result;

pub const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;

/// Internal key written into the settings only at the profile-restore commit
/// point. `Settings::read` keeps it so ordinary saves cannot drop the only
/// evidence a staging transaction committed before startup cleanup ran; profile
/// export strips it. The startup cleanup clears it once that staging directory
/// is gone.
pub(super) const PROFILE_RESTORE_MARKER: &str = "nativeProfileRestore";

/// Highest manually selectable Q-bounce or wobble repeat count. Random counts
/// keep the archived renderer's `Math.floor(Math.random() * 10) + 1` bound.
pub const PRESS_COUNT_MAX: i32 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarMode {
    #[default]
    Transparent,
    Direct,
}

impl<'de> Deserialize<'de> for AvatarMode {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        // The old sanitizer folded every value outside `direct` into the
        // default, so a hand-edited mode must not make the store unreadable.
        Ok(match Value::deserialize(deserializer)?.as_str() {
            Some("direct") => Self::Direct,
            _ => Self::Transparent,
        })
    }
}

/// How a plain click on the pet behaves: play a random click action, keep the
/// legacy squash/wobble press, split evenly between both, stay still, or play
/// the action and the press together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickMode {
    #[default]
    Random,
    Press,
    Mixed,
    Off,
    Together,
}

impl<'de> Deserialize<'de> for ClickMode {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        // Older files stored the random-click toggle as a boolean: `true`
        // enabled random click actions and `false` kept only the press effect.
        // A missing field falls back to the default; any other type is invalid.
        Ok(match Value::deserialize(deserializer)? {
            Value::Bool(true) => Self::Random,
            Value::Bool(false) => Self::Press,
            Value::String(mode) => match mode.as_str() {
                "random" => Self::Random,
                "press" => Self::Press,
                "mixed" => Self::Mixed,
                "off" => Self::Off,
                "together" => Self::Together,
                other => {
                    return Err(<D::Error as serde::de::Error>::custom(format!(
                        "unknown click mode: {other}"
                    )))
                }
            },
            value => {
                return Err(<D::Error as serde::de::Error>::custom(format!(
                    "invalid click mode: {value}"
                )))
            }
        })
    }
}

fn press_effect_mode<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<crate::press_motion::Mode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use crate::press_motion::Mode;
    // The old sanitizer folded every unrecognised mode into `squash`; only a
    // missing field may stay empty and fall back to the legacy toggle flags.
    Ok(Some(match Value::deserialize(deserializer)?.as_str() {
        Some("wobble") => Mode::Wobble,
        Some("combo") => Mode::Combo,
        _ => Mode::Squash,
    }))
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub scale: f64,
    pub pet_size_locked: bool,
    pub squash_strength: f64,
    pub press_squash_enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "press_effect_mode"
    )]
    pub press_effect_mode: Option<crate::press_motion::Mode>,
    pub press_squash_hold: bool,
    pub press_squash_count: f64,
    pub press_squash_speed: f64,
    pub press_wobble_enabled: bool,
    pub press_wobble_count: f64,
    pub press_wobble_speed: f64,
    pub press_combo_speed: f64,
    pub press_random_enabled: bool,
    pub press_random_count_enabled: bool,
    pub click_through: bool,
    pub follow_mouse: bool,
    pub hotkeys: [u8; 4],
    pub follow_mouse_interval_ms: f64,
    pub auto_peek_enabled: bool,
    pub peek_visible_pixels: f64,
    pub peek_trigger_distance: f64,
    pub proximity_reaction_enabled: bool,
    pub proximity_reaction_distance: f64,
    pub proximity_reaction_amplitude: f64,
    pub proximity_reaction_mode: crate::proximity::Mode,
    pub mirrored: bool,
    pub mirror_on_move: bool,
    pub avatar_path: Option<PathBuf>,
    pub avatar_import_mode: AvatarMode,
    pub speech_background_image: Option<PathBuf>,
    pub speech_font_path: Option<PathBuf>,
    pub speech_font_name: String,
    pub speech_font_family: String,
    pub speech_enabled: bool,
    pub speech_always_visible: bool,
    pub speech_opacity: f64,
    pub speech_background: String,
    pub speech_text_color: String,
    pub speech_width: f64,
    pub speech_height: f64,
    pub speech_text_x: f64,
    pub speech_text_y: f64,
    pub speech_size_locked: bool,
    pub speech_follow_pet: bool,
    /// Offset in logical device-independent pixels from the pet's foot to the
    /// full bubble's top-left corner while the bubble follows the pet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_follow_offset: Option<[f64; 2]>,
    pub speech_position_locked: bool,
    pub speech_x: i32,
    pub speech_y: i32,
    pub speech_interval_minutes: f64,
    /// Speak the built-in dream lines while asleep. Only active together with
    /// [`Self::speech_enabled`].
    pub dream_talk: bool,
    pub break_nudge: bool,
    pub(super) modes: crate::presets::Modes,
    pub(super) reminders: crate::reminders::Settings,
    pub auto_pairs: bool,
    pub custom_lines: Vec<String>,
    pub press_squash_lines: Vec<String>,
    pub focus_timer_enabled: bool,
    pub focus_duration_minutes: f64,
    pub break_duration_minutes: f64,
    pub focus_notify_windows: bool,
    pub focus_session: crate::focus::Session,
    pub focus_presets: Vec<crate::focus_presets::Preset>,
    pub focus_preset: usize,
    pub focus_ending_reminder_enabled: bool,
    pub focus_ending_reminder_minutes: f64,
    pub recycle_drop_enabled: bool,
    pub recycle_drop_skip_confirmation: bool,
    pub wander_enabled: bool,
    pub autonomy_enabled: bool,
    pub autonomy_interval_seconds: u16,
    pub category_weights: [u16; 6],
    pub video_walk: bool,
    #[serde(alias = "clickActionsEnabled")]
    pub click_mode: ClickMode,
    pub emotion_enabled: bool,
    pub emotion_clicks: bool,
    pub emotion_pet: bool,
    pub emotion_zones: bool,
    pub emotion_drag: bool,
    pub emotion_auto: bool,
    pub emotion_lines: bool,
    /// Action bindings shared by every trigger surface: the key is an event
    /// name or a full custom line and the value is an action ID (`wave` or
    /// `imported:<stem>`). Missing keys mean "no action".
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) event_actions: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) ambient_actions: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) click_actions: BTreeMap<String, String>,
    pub idle_actions_enabled: bool,
    pub idle_state_enabled: bool,
    pub idle_delay_seconds: f64,
    pub idle_interval_seconds: f64,
    pub sleep_delay_seconds: f64,
    pub random_sleep: bool,
    pub idle_snap_enabled: bool,
    pub idle_wake_on_input: bool,
    pub edge_snap_enabled: bool,
    pub edge_snap_distance: f64,
    pub drag_return_to_edge_enabled: bool,
    /// Drag physics: elastic follow while the pet is held, an optional throw on
    /// release, plus that throw's gravity, bounce and impact feedback. The
    /// three throw details keep their own saved value; only the panel gates
    /// them on `drag_throw`.
    pub drag_elastic: bool,
    pub drag_throw: bool,
    pub throw_gravity: bool,
    pub throw_bounce: bool,
    pub impact_feedback: bool,
    pub bottom_pinned: bool,
    /// The work-area edge the pet last landed on. A missing field in an older
    /// file stays empty so the main flow can infer the edge from the flush
    /// position; the placement settings decide whether the edge is relevant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) landed_edge: Option<crate::work_edge::Edge>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub settings_window_x: Option<i32>,
    pub settings_window_y: Option<i32>,
    pub settings_window_width: Option<f64>,
    pub settings_window_height: Option<f64>,
    pub(super) settings_studio: bool,
    pub settings_button_hidden: bool,
    pub launch_at_login: bool,
    pub full_screen_hide: bool,
    pub resume_greeting: bool,
    pub battery_reactions: bool,
    pub nickname: String,
    pub nickname_enabled: bool,
    pub richer_lines: bool,
    pub return_greeting: bool,
    pub holiday_greetings: bool,
    pub birthday_enabled: bool,
    pub anniversary_enabled: bool,
    pub birthday: String,
    pub first_met: u32,
    pub greeted_day: u32,
    pub milestones: u8,
    pub routine_enabled: bool,
    pub stats_enabled: bool,
    pub companion: crate::companion::Stats,
    pub daily_tips: bool,
    pub learned_tips: u32,
    pub last_tip_day: u32,
    pub tutorial_pending: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) builtin_actions: BTreeMap<String, crate::motion::ActionOptions>,
    #[serde(skip_serializing_if = "crate::action_library::LibraryMemory::is_empty")]
    pub action_library: crate::action_library::LibraryMemory,
    #[serde(skip_serializing_if = "crate::play_history::Memory::is_empty")]
    pub(super) play_history: crate::play_history::Memory,
    pub(super) interaction_rules: crate::interaction_events::Rules,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: 0.72,
            pet_size_locked: false,
            squash_strength: 45.,
            press_squash_enabled: true,
            press_effect_mode: None,
            press_squash_hold: false,
            press_squash_count: 1.,
            press_squash_speed: 1.,
            press_wobble_enabled: false,
            press_wobble_count: 1.,
            press_wobble_speed: 1.,
            press_combo_speed: 1.,
            press_random_enabled: false,
            press_random_count_enabled: false,
            click_through: false,
            follow_mouse: false,
            hotkeys: crate::hotkeys::DEFAULT_KEYS,
            follow_mouse_interval_ms: 16.,
            auto_peek_enabled: false,
            peek_visible_pixels: 72.,
            peek_trigger_distance: 48.,
            proximity_reaction_enabled: true,
            proximity_reaction_distance: 180.,
            proximity_reaction_amplitude: 100.,
            proximity_reaction_mode: crate::proximity::Mode::default(),
            mirrored: false,
            mirror_on_move: false,
            avatar_path: None,
            avatar_import_mode: AvatarMode::default(),
            speech_background_image: None,
            speech_font_path: None,
            speech_font_name: String::new(),
            speech_font_family: crate::font::DEFAULT_FAMILY.into(),
            speech_enabled: true,
            speech_always_visible: false,
            speech_opacity: 0.93,
            speech_background: "#2c1f3b".into(),
            speech_text_color: "#ffffff".into(),
            speech_width: 300.,
            speech_height: 150.,
            speech_text_x: 0.,
            speech_text_y: 0.,
            speech_size_locked: false,
            speech_follow_pet: true,
            speech_follow_offset: None,
            speech_position_locked: false,
            speech_x: 8,
            speech_y: 80,
            speech_interval_minutes: 8.,
            dream_talk: false,
            break_nudge: false,
            modes: Default::default(),
            reminders: Default::default(),
            auto_pairs: false,
            custom_lines: Vec::new(),
            press_squash_lines: Vec::new(),
            focus_timer_enabled: true,
            focus_duration_minutes: 25.,
            break_duration_minutes: 5.,
            focus_notify_windows: true,
            focus_session: crate::focus::Session::default(),
            focus_presets: crate::focus_presets::defaults(),
            focus_preset: 0,
            focus_ending_reminder_enabled: true,
            focus_ending_reminder_minutes: 3.,
            recycle_drop_enabled: true,
            recycle_drop_skip_confirmation: false,
            wander_enabled: false,
            autonomy_enabled: false,
            autonomy_interval_seconds: 60,
            category_weights: [40, 20, 10, 20, 5, 5],
            video_walk: false,
            click_mode: ClickMode::default(),
            emotion_enabled: true,
            emotion_clicks: true,
            emotion_pet: true,
            emotion_zones: true,
            emotion_drag: true,
            emotion_auto: true,
            emotion_lines: true,
            event_actions: BTreeMap::new(),
            ambient_actions: BTreeMap::new(),
            click_actions: BTreeMap::new(),
            idle_actions_enabled: true,
            idle_state_enabled: false,
            idle_delay_seconds: 120.,
            idle_interval_seconds: 30.,
            sleep_delay_seconds: 600.,
            random_sleep: false,
            idle_snap_enabled: false,
            idle_wake_on_input: true,
            edge_snap_enabled: false,
            edge_snap_distance: 24.,
            drag_return_to_edge_enabled: false,
            drag_elastic: true,
            drag_throw: false,
            throw_gravity: true,
            throw_bounce: true,
            impact_feedback: true,
            bottom_pinned: true,
            landed_edge: None,
            x: None,
            y: None,
            settings_window_x: None,
            settings_window_y: None,
            settings_window_width: None,
            settings_window_height: None,
            settings_studio: false,
            settings_button_hidden: false,
            launch_at_login: false,
            full_screen_hide: true,
            resume_greeting: true,
            battery_reactions: true,
            nickname: String::new(),
            nickname_enabled: false,
            richer_lines: false,
            return_greeting: false,
            holiday_greetings: false,
            birthday_enabled: false,
            anniversary_enabled: false,
            birthday: String::new(),
            first_met: 0,
            greeted_day: 0,
            milestones: 0,
            routine_enabled: false,
            stats_enabled: false,
            companion: Default::default(),
            daily_tips: true,
            learned_tips: 0,
            last_tip_day: 0,
            tutorial_pending: false,
            builtin_actions: BTreeMap::new(),
            action_library: crate::action_library::LibraryMemory::default(),
            play_history: Default::default(),
            interaction_rules: Default::default(),
            other: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub(super) fn press_mode(&self) -> Option<crate::press_motion::Mode> {
        use crate::press_motion::Mode;
        self.press_effect_mode.or(
            match (self.press_squash_enabled, self.press_wobble_enabled) {
                (true, true) => Some(Mode::Combo),
                (true, false) => Some(Mode::Squash),
                (false, true) => Some(Mode::Wobble),
                (false, false) => None,
            },
        )
    }

    pub(super) fn keeps_landed_edge(&self) -> bool {
        !self.follow_mouse
            && !self.bottom_pinned
            && (self.edge_snap_enabled || self.drag_return_to_edge_enabled)
    }

    pub(super) fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)?;
        let mut settings: Self = serde_json::from_slice(&bytes)?;
        settings.scale = settings.scale.clamp(0.15, 1.4);
        settings.squash_strength = settings.squash_strength.clamp(0., 100.);
        let count_max = f64::from(PRESS_COUNT_MAX);
        settings.press_squash_count = settings.press_squash_count.round().clamp(1., count_max);
        settings.press_wobble_count = settings.press_wobble_count.round().clamp(1., count_max);
        settings.press_squash_speed = settings.press_squash_speed.clamp(0.25, 3.);
        settings.press_wobble_speed = settings.press_wobble_speed.clamp(0.25, 3.);
        settings.press_combo_speed = settings.press_combo_speed.clamp(0.25, 3.);
        settings.speech_opacity = settings.speech_opacity.clamp(0.35, 1.);
        settings.speech_width = settings.speech_width.clamp(40., 414.);
        settings.speech_height = settings.speech_height.clamp(28., 594.);
        settings.speech_text_x = settings.speech_text_x.clamp(-80., 160.);
        settings.speech_text_y = settings.speech_text_y.clamp(-50., 200.);
        // Same bounds the Tauri sanitizer applied to the saved speech window origin.
        settings.speech_x = settings.speech_x.clamp(-100_000, 100_000);
        settings.speech_y = settings.speech_y.clamp(-100_000, 100_000);
        settings.speech_interval_minutes = settings.speech_interval_minutes.clamp(1., 120.);
        for (color, fallback) in [
            (&mut settings.speech_background, "#2c1f3b"),
            (&mut settings.speech_text_color, "#ffffff"),
        ] {
            if crate::speech_lines::rgb(color).is_none() {
                *color = fallback.into();
            }
        }
        if !crate::calendar::valid_birthday(&settings.birthday) {
            return Err("生日请填写有效的 MM-DD 或留空".into());
        }
        if settings.nickname.encode_utf16().count() > 16
            || settings.nickname.chars().any(char::is_control)
        {
            return Err("称呼需为单行，最多 16 个 UTF-16 单元".into());
        }
        crate::speech_lines::clean(&mut settings.custom_lines);
        crate::speech_lines::clean(&mut settings.press_squash_lines);
        settings.focus_duration_minutes = settings.focus_duration_minutes.clamp(5., 180.);
        settings.break_duration_minutes = settings.break_duration_minutes.clamp(1., 60.);
        crate::focus_presets::normalize(&mut settings.focus_presets, &mut settings.focus_preset);
        settings.focus_ending_reminder_minutes = settings
            .focus_ending_reminder_minutes
            .round()
            .clamp(1., 15.);
        if settings.hotkeys.into_iter().any(|key| key > 11) {
            return Err("全局快捷键只支持 F1–F11 或停用".into());
        }
        settings.edge_snap_distance = settings.edge_snap_distance.clamp(0., 160.);
        settings.follow_mouse_interval_ms = settings.follow_mouse_interval_ms.clamp(1., 100.);
        settings.idle_delay_seconds = settings.idle_delay_seconds.clamp(30., 1800.);
        settings.idle_interval_seconds = settings.idle_interval_seconds.clamp(30., 600.);
        settings.sleep_delay_seconds = settings.sleep_delay_seconds.clamp(60., 3600.);
        settings.autonomy_interval_seconds = settings.autonomy_interval_seconds.clamp(15, 600);
        for weight in &mut settings.category_weights {
            *weight = (*weight).min(100);
        }
        settings.peek_visible_pixels = settings.peek_visible_pixels.clamp(24., 180.);
        settings.peek_trigger_distance = settings.peek_trigger_distance.clamp(8., 240.);
        settings.proximity_reaction_distance =
            settings.proximity_reaction_distance.clamp(60., 480.);
        settings.proximity_reaction_amplitude =
            settings.proximity_reaction_amplitude.clamp(0., 500.);
        if settings.follow_mouse {
            settings.click_through = false;
            settings.bottom_pinned = false;
        }
        if !settings.keeps_landed_edge() {
            settings.landed_edge = None;
        }
        for asset in [
            &mut settings.avatar_path,
            &mut settings.speech_background_image,
            &mut settings.speech_font_path,
        ] {
            normalize_asset(asset)?;
        }
        settings.other.retain(|key, _| !key.starts_with("toolkit"));
        settings.other.remove("lowPower");
        settings.action_library.sanitize();
        settings.play_history.sanitize();
        Ok(settings)
    }
}

/// The old sanitizer treated a blank asset value as "no asset" and decoded
/// `file:///` URLs; a leftover `""` would otherwise read as an import that
/// fails every load.
fn normalize_asset(asset: &mut Option<PathBuf>) -> Result<()> {
    let Some(path) = asset.as_mut() else {
        return Ok(());
    };
    if path.to_string_lossy().trim().is_empty() {
        *asset = None;
        return Ok(());
    }
    if let Some(url) = path
        .to_str()
        .and_then(|value| value.strip_prefix("file:///"))
    {
        let mut remaining = url.as_bytes();
        let mut bytes = Vec::with_capacity(remaining.len());
        while let Some((&first, rest)) = remaining.split_first() {
            let escape = first == b'%' && rest.len() >= 2;
            let decoded = escape
                .then(|| {
                    std::str::from_utf8(&rest[..2])
                        .ok()
                        .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                })
                .flatten();
            if let Some(byte) = decoded {
                bytes.push(byte);
                remaining = &rest[2..];
            } else {
                bytes.push(first);
                remaining = rest;
            }
        }
        *path = PathBuf::from(String::from_utf8(bytes)?);
    }
    Ok(())
}

// Unique copies keep the previous settings backup usable after another import.
pub fn import_asset<T>(
    source: &Path,
    directory: &Path,
    extension: &str,
    load: impl FnOnce(&Path) -> Result<T>,
) -> Result<(T, PathBuf)> {
    let mut input = File::open(source)?;
    let metadata = input.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_ASSET_BYTES {
        return Err("素材文件过大或不可用".into());
    }
    fs::create_dir_all(directory)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = directory.join(format!("asset-{time}.{extension}"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let copied = io::copy(&mut input, &mut file).and_then(|_| file.sync_all());
    drop(file);
    let result = copied.map_err(Into::into).and_then(|_| load(&path));
    if result.is_err() {
        if let Err(error) = fs::remove_file(&path) {
            eprintln!("{}: {error}", path.display());
        }
    }
    result.map(|asset| (asset, path))
}

pub struct Store {
    pub settings: Settings,
    pub dirty: bool,
    pub recovered_from: Option<PathBuf>,
    path: PathBuf,
}

impl Store {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub fn asset_dir(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(".assets");
        PathBuf::from(name)
    }

    pub(super) fn action_dir(&self) -> PathBuf {
        sibling(&self.path, ".actions")
    }

    pub fn backup_path(&self) -> PathBuf {
        sibling(&self.path, ".bak")
    }

    pub(super) fn save_builtin_action(
        &mut self,
        id: &str,
        options: crate::motion::ActionOptions,
    ) -> Result<()> {
        self.commit_builtin_actions(std::iter::once((id.to_owned(), options)))
    }

    /// Applies every builtin override with a single settings write, so a batch
    /// cannot leave the file holding only some of the requested values. A
    /// failed write restores the touched entries and the previous dirty flag.
    pub(super) fn save_builtin_actions(
        &mut self,
        updates: Vec<(String, crate::motion::ActionOptions)>,
    ) -> Result<()> {
        if updates.is_empty() {
            return Ok(());
        }
        self.commit_builtin_actions(updates)
    }

    fn commit_builtin_actions(
        &mut self,
        updates: impl IntoIterator<Item = (String, crate::motion::ActionOptions)>,
    ) -> Result<()> {
        let was_dirty = self.dirty;
        let mut previous = Vec::new();
        for (id, options) in updates {
            let replaced = self.settings.builtin_actions.insert(id.clone(), options);
            previous.push((id, replaced));
        }
        self.dirty = true;
        if let Err(error) = self.save() {
            for (id, replaced) in previous.into_iter().rev() {
                match replaced {
                    Some(options) => {
                        self.settings.builtin_actions.insert(id, options);
                    }
                    None => {
                        self.settings.builtin_actions.remove(&id);
                    }
                }
            }
            self.dirty = was_dirty;
            return Err(error);
        }
        Ok(())
    }

    pub fn open(path: PathBuf, import: Option<PathBuf>) -> Result<Self> {
        if path.file_name().is_none() {
            return Err("settings path must name a file".into());
        }
        let backup = sibling(&path, ".bak");
        let mut dirty = false;
        let mut recovered_from = None;
        let settings = match Settings::read(&path) {
            Ok(settings) if import.is_none() => settings,
            Ok(_) => return Err(import_conflict(&path)),
            Err(error) if missing(&error) || error.is::<serde_json::Error>() => {
                match Settings::read(&backup) {
                    Ok(_) if import.is_some() => return Err(import_conflict(&backup)),
                    Ok(settings) => {
                        write_settings(&path, &settings, false)?;
                        recovered_from = Some(backup);
                        settings
                    }
                    Err(backup_error) if missing(&error) && missing(&backup_error) => {
                        match import {
                            Some(source) => {
                                dirty = true;
                                Settings::read(&source)
                                    .map_err(|error| format!("{}: {error}", source.display()))?
                            }
                            None => Settings {
                                tutorial_pending: true,
                                ..Settings::default()
                            },
                        }
                    }
                    Err(backup_error) => {
                        return Err(format!(
                            "{}: {error}；备份 {}: {backup_error}",
                            path.display(),
                            backup.display()
                        )
                        .into())
                    }
                }
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        };
        let mut store = Self {
            settings,
            dirty,
            recovered_from,
            path,
        };
        store.save()?;
        Ok(store)
    }

    pub fn save(&mut self) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        write_settings(&self.path, &self.settings, true)?;
        self.dirty = false;
        Ok(())
    }
}

pub(super) fn settings_path(requested: Option<PathBuf>, production: bool) -> Result<PathBuf> {
    let roaming = PathBuf::from(env::var_os("APPDATA").ok_or("APPDATA is unavailable")?);
    let legacy = roaming.join("com.tbji.desktop-pet/settings.json");
    if production {
        return Ok(legacy);
    }
    let Some(path) = requested else {
        return Ok(roaming.join("com.tbji.desktop-pet.native/settings.json"));
    };
    let path = std::path::absolute(path)?;
    if path
        .as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&legacy.as_os_str().to_string_lossy())
        || (path.is_file()
            && legacy.is_file()
            && fs::canonicalize(&path)? == fs::canonicalize(&legacy)?)
    {
        return Err("正式配置需要使用 --production 打开".into());
    }
    Ok(path)
}

fn import_conflict(path: &Path) -> Box<dyn std::error::Error> {
    format!("{}: 请为导入指定一个新的原生设置文件", path.display()).into()
}

pub(super) fn missing(error: &Box<dyn std::error::Error>) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Reads the restore commit marker from a persisted settings file. The key is
/// internal transaction state; `Settings::read` keeps it so ordinary saves do
/// not lose it before startup cleanup resolves the staging directory.
pub(super) fn profile_restore_marker(path: &Path) -> Result<Option<String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    Ok(value
        .get(PROFILE_RESTORE_MARKER)
        .and_then(Value::as_str)
        .map(str::to_owned))
}

pub(super) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

pub(super) fn replace_settings_file(path: &Path, settings: &Settings) -> Result<()> {
    write_settings(path, settings, true)
}

fn write_settings(path: &Path, settings: &Settings, keep_previous: bool) -> Result<()> {
    let write = || {
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = sibling(path, ".tmp");
        let mut file = File::create(&temp)?;
        serde_json::to_writer_pretty(&mut file, settings)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        Settings::read(&temp)?;
        let backup = keep_previous.then(|| sibling(path, ".bak"));
        replace(path, &temp, backup.as_deref())?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    write().map_err(|error| format!("{}: {error}", path.display()).into())
}

pub(super) fn replace(path: &Path, temp: &Path, backup: Option<&Path>) -> io::Result<()> {
    if path.try_exists()? {
        let target = absolute_wide(path);
        let source = absolute_wide(temp);
        let backup = backup.map(absolute_wide);
        if unsafe {
            ReplaceFileW(
                target.as_ptr(),
                source.as_ptr(),
                backup.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
                0,
                ptr::null(),
                ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    } else {
        fs::rename(temp, path)?;
    }
    Ok(())
}

fn absolute_wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = env::temp_dir().join(format!(
                "tb-ji-config-{}-{name}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn settings(&self) -> PathBuf {
            self.0.join("settings.json")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(path: &Path) -> Result<Store> {
        Store::open(path.to_path_buf(), None)
    }

    fn write(path: &Path, value: &Value) {
        fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }

    #[test]
    fn folds_invalid_modes_and_blank_assets_like_the_old_sanitizer() {
        let temp = Temp::new("modes");
        let path = temp.settings();
        write(
            &path,
            &json!({
                "avatarImportMode": "auto",
                "pressEffectMode": "spin",
                "proximityReactionMode": "spin",
                "avatarPath": "   ",
                "speechFontPath": "",
                "speechBackgroundImage": "file:///C:/Users/Test%20User/bg.png",
            }),
        );
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.avatar_import_mode, AvatarMode::Transparent);
        assert_eq!(
            settings.press_effect_mode,
            Some(crate::press_motion::Mode::Squash)
        );
        assert_eq!(
            settings.proximity_reaction_mode,
            crate::proximity::Mode::Look
        );
        assert_eq!(settings.avatar_path, None);
        assert_eq!(settings.speech_font_path, None);
        assert_eq!(
            settings
                .speech_background_image
                .as_deref()
                .and_then(Path::to_str),
            Some("C:/Users/Test User/bg.png")
        );
    }

    #[test]
    fn older_settings_default_system_behavior_options_to_enabled() {
        let temp = Temp::new("older-system-options");
        let path = temp.settings();
        write(&path, &json!({"scale": 0.9}));

        let mut store = store(&path).unwrap();
        assert!(store.settings.full_screen_hide);
        assert!(store.settings.resume_greeting);
        assert!(store.settings.battery_reactions);

        for (hide, greet) in [(false, true), (true, false)] {
            store.settings.full_screen_hide = hide;
            store.settings.resume_greeting = greet;
            store.dirty = true;
            store.save().unwrap();

            let saved = Settings::read(&path).unwrap();
            assert_eq!(saved.full_screen_hide, hide);
            assert_eq!(saved.resume_greeting, greet);
        }
    }

    #[test]
    fn first_open_marks_tutorial_pending_without_saving_until_dirty() {
        let temp = Temp::new("first-open-tutorial");
        let path = temp.settings();
        let mut first = store(&path).unwrap();
        assert!(first.settings.tutorial_pending);
        assert!(first.settings.daily_tips);
        assert_eq!(first.settings.learned_tips, 0);
        assert_eq!(first.settings.last_tip_day, 0);
        assert!(!first.dirty);
        assert!(!path.exists());
        assert!(!first.backup_path().exists());

        first.dirty = true;
        first.save().unwrap();
        drop(first);

        let mut reopened = store(&path).unwrap();
        assert!(reopened.settings.tutorial_pending);
        reopened.settings.tutorial_pending = false;
        reopened.settings.daily_tips = false;
        reopened.settings.learned_tips = 5;
        reopened.settings.last_tip_day = 20_800;
        reopened.dirty = true;
        reopened.save().unwrap();
        drop(reopened);

        let saved = store(&path).unwrap().settings;
        assert!(!saved.tutorial_pending);
        assert!(!saved.daily_tips);
        assert_eq!(saved.learned_tips, 5);
        assert_eq!(saved.last_tip_day, 20_800);
    }

    #[test]
    fn old_primary_without_tutorial_fields_is_not_rewritten() {
        let temp = Temp::new("old-primary-tutorial");
        let path = temp.settings();
        let original = br#"{"scale":0.9}"#;
        fs::write(&path, original).unwrap();

        let old = store(&path).unwrap();
        assert!(!old.settings.tutorial_pending);
        assert!(old.settings.daily_tips);
        assert_eq!(old.settings.learned_tips, 0);
        assert_eq!(old.settings.last_tip_day, 0);
        assert_eq!(fs::read(&path).unwrap().as_slice(), original);
        assert!(!old.backup_path().exists());
    }

    #[test]
    fn old_backup_without_tutorial_fields_does_not_schedule_tutorial() {
        let temp = Temp::new("old-backup-tutorial");
        let path = temp.settings();
        let backup = sibling(&path, ".bak");
        write(&backup, &json!({"scale": 0.9}));

        let recovered = store(&path).unwrap();
        assert_eq!(recovered.recovered_from.as_deref(), Some(backup.as_path()));
        assert!(!recovered.settings.tutorial_pending);
        assert!(!Settings::read(&path).unwrap().tutorial_pending);
    }

    #[test]
    fn import_without_tutorial_fields_does_not_schedule_tutorial() {
        let temp = Temp::new("import-tutorial");
        let path = temp.settings();
        let source = temp.0.join("legacy.json");
        write(&source, &json!({"scale": 0.9}));

        let imported = Store::open(path.clone(), Some(source)).unwrap();
        assert!(!imported.settings.tutorial_pending);
        let saved = Settings::read(&path).unwrap();
        assert!(!saved.tutorial_pending);
        assert_eq!(saved.scale, 0.9);
    }

    #[test]
    fn battery_reactions_round_trip_independently_of_other_system_options() {
        let temp = Temp::new("battery-reactions");
        let path = temp.settings();
        write(
            &path,
            &json!({"fullScreenHide": false, "resumeGreeting": true}),
        );

        let mut store = store(&path).unwrap();
        for enabled in [false, true] {
            store.settings.battery_reactions = enabled;
            store.dirty = true;
            store.save().unwrap();

            let saved = Settings::read(&path).unwrap();
            assert_eq!(saved.battery_reactions, enabled);
            assert!(!saved.full_screen_hide);
            assert!(saved.resume_greeting);
        }
    }

    #[test]
    fn keeps_valid_modes_and_asset_paths() {
        let temp = Temp::new("valid");
        let path = temp.settings();
        write(
            &path,
            &json!({
                "avatarImportMode": "direct",
                "pressEffectMode": "wobble",
                "proximityReactionMode": "move",
                "avatarPath": "C:\\pets\\cat.png",
            }),
        );
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.avatar_import_mode, AvatarMode::Direct);
        assert_eq!(
            settings.press_effect_mode,
            Some(crate::press_motion::Mode::Wobble)
        );
        assert_eq!(
            settings.proximity_reaction_mode,
            crate::proximity::Mode::Move
        );
        assert_eq!(
            settings.avatar_path,
            Some(PathBuf::from("C:\\pets\\cat.png"))
        );
    }

    #[test]
    fn keeps_manual_press_counts_up_to_twenty() {
        let temp = Temp::new("press-counts");
        let path = temp.settings();
        write(
            &path,
            &json!({"pressSquashCount": 15, "pressWobbleCount": 20}),
        );
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.press_squash_count, 15.);
        assert_eq!(settings.press_wobble_count, 20.);

        write(
            &path,
            &json!({"pressSquashCount": 21.4, "pressWobbleCount": 0.4}),
        );
        let clamped = Settings::read(&path).unwrap();
        assert_eq!(clamped.press_squash_count, 20.);
        assert_eq!(clamped.press_wobble_count, 1.);
    }

    #[test]
    fn missing_press_mode_still_follows_the_legacy_toggles() {
        let temp = Temp::new("legacy-toggles");
        let path = temp.settings();
        write(
            &path,
            &json!({"pressSquashEnabled": false, "pressWobbleEnabled": true}),
        );
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.press_effect_mode, None);
        assert_eq!(
            settings.press_mode(),
            Some(crate::press_motion::Mode::Wobble)
        );
    }

    #[test]
    fn reads_an_unrecognised_primary_instead_of_the_backup() {
        let temp = Temp::new("primary");
        let path = temp.settings();
        write(
            &path,
            &json!({
                "avatarImportMode": "hacked",
                "pressEffectMode": "spin",
                "scale": 0.9,
            }),
        );
        write(&sibling(&path, ".bak"), &json!({"scale": 1.3}));
        let store = store(&path).unwrap();
        assert_eq!(store.settings.scale, 0.9);
        assert!(store.recovered_from.is_none());
    }

    #[test]
    fn recovers_from_a_backup_only_when_the_primary_is_unreadable() {
        let temp = Temp::new("recover");
        let path = temp.settings();
        fs::write(&path, b"{").unwrap();
        let backup = sibling(&path, ".bak");
        write(&backup, &json!({"scale": 1.3}));
        let store = store(&path).unwrap();
        assert_eq!(store.settings.scale, 1.3);
        assert_eq!(store.recovered_from.as_deref(), Some(backup.as_path()));
        // The recovery writes the backup's contents back as the primary.
        let restored: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(restored.scale, 1.3);
    }

    #[test]
    fn reports_both_files_when_primary_and_backup_are_corrupt() {
        let temp = Temp::new("corrupt-both");
        let path = temp.settings();
        fs::write(&path, b"{").unwrap();
        let backup = sibling(&path, ".bak");
        fs::write(&backup, b"[").unwrap();
        let message = store(&path).err().unwrap().to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(message.contains(&backup.display().to_string()), "{message}");
    }

    #[test]
    fn reports_a_corrupt_primary_without_a_backup() {
        let temp = Temp::new("corrupt-primary");
        let path = temp.settings();
        fs::write(&path, b"{").unwrap();
        let message = store(&path).err().unwrap().to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(
            message.contains(&sibling(&path, ".bak").display().to_string()),
            "{message}"
        );
    }

    #[test]
    fn keeps_existing_speech_position_settings_and_writes_tauri_keys() {
        let temp = Temp::new("speech-position");
        let path = temp.settings();
        write(
            &path,
            &json!({
                "speechFollowPet": false,
                "speechPositionLocked": true,
                "speechX": 278,
                "speechY": 140,
            }),
        );
        let settings = Settings::read(&path).unwrap();
        assert!(!settings.speech_follow_pet);
        assert_eq!(settings.speech_follow_offset, None);
        assert!(settings.speech_position_locked);
        assert_eq!(settings.speech_x, 278);
        assert_eq!(settings.speech_y, 140);
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["speechFollowPet"], json!(false));
        assert!(saved.get("speechFollowOffset").is_none());
        assert_eq!(saved["speechPositionLocked"], json!(true));
        assert_eq!(saved["speechX"], json!(278));
        assert_eq!(saved["speechY"], json!(140));

        write(
            &path,
            &json!({
                "speechFollowOffset": [-12.5, 3.75],
            }),
        );
        let offset = Settings::read(&path).unwrap();
        assert_eq!(offset.speech_follow_offset, Some([-12.5, 3.75]));
        let saved = serde_json::to_value(&offset).unwrap();
        assert_eq!(saved["speechFollowOffset"], json!([-12.5, 3.75]));

        write(&path, &json!({"speechFollowOffset": [0, 0]}));
        let zero = Settings::read(&path).unwrap();
        assert_eq!(zero.speech_follow_offset, Some([0., 0.]));
        let saved = serde_json::to_value(&zero).unwrap();
        assert_eq!(saved["speechFollowOffset"], json!([0., 0.]));

        write(&path, &json!({}));
        let defaults = Settings::read(&path).unwrap();
        assert!(defaults.speech_follow_pet);
        assert_eq!(defaults.speech_follow_offset, None);
        assert!(!defaults.speech_position_locked);
        assert_eq!(defaults.speech_x, 8);
        assert_eq!(defaults.speech_y, 80);
    }

    #[test]
    fn defaults_and_persists_emotion_switches() {
        type Switch = (&'static str, fn(&mut Settings) -> &mut bool);
        let switches: [Switch; 7] = [
            ("emotionEnabled", |s| &mut s.emotion_enabled),
            ("emotionClicks", |s| &mut s.emotion_clicks),
            ("emotionPet", |s| &mut s.emotion_pet),
            ("emotionZones", |s| &mut s.emotion_zones),
            ("emotionDrag", |s| &mut s.emotion_drag),
            ("emotionAuto", |s| &mut s.emotion_auto),
            ("emotionLines", |s| &mut s.emotion_lines),
        ];
        let temp = Temp::new("emotion");
        let path = temp.settings();
        write(&path, &json!({"speechEnabled": false}));
        let mut first = store(&path).unwrap();
        assert!(!first.settings.speech_enabled);
        for (key, switch) in switches {
            assert!(
                *switch(&mut first.settings),
                "missing {key} must default on"
            );
        }

        for (disabled, switch) in switches {
            *switch(&mut first.settings) = false;
            first.dirty = true;
            first.save().unwrap();

            let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let mut reopened = store(&path).unwrap();
            for (key, read_switch) in switches {
                let enabled = key != disabled;
                assert_eq!(saved[key], json!(enabled), "saved {key}");
                assert_eq!(
                    *read_switch(&mut reopened.settings),
                    enabled,
                    "reopened {key}"
                );
            }
            *switch(&mut first.settings) = true;
        }
    }

    #[test]
    fn keeps_a_selected_bottom_edge_across_a_save_and_reopen() {
        let temp = Temp::new("landed-edge");
        let path = temp.settings();
        let mut first = store(&path).unwrap();
        first.settings.bottom_pinned = false;
        first.settings.edge_snap_enabled = true;
        // The pet sits in the bottom-right corner of the work area, where an
        // edge inferred from the flush position would tie between right and
        // bottom; the explicit selection must survive the store round-trip.
        first.settings.landed_edge = Some(crate::work_edge::Edge::Bottom);
        first.dirty = true;
        first.save().unwrap();
        drop(first);

        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["landedEdge"], json!("bottom"));
        let reopened = store(&path).unwrap();
        assert_eq!(
            reopened.settings.landed_edge,
            Some(crate::work_edge::Edge::Bottom)
        );
    }

    #[test]
    fn drops_a_landing_edge_when_it_no_longer_controls_placement() {
        let temp = Temp::new("stale-landed-edge");
        let path = temp.settings();
        for placement in [
            json!({"bottomPinned": false}),
            json!({"bottomPinned": true, "edgeSnapEnabled": true}),
            json!({"followMouse": true, "dragReturnToEdgeEnabled": true}),
        ] {
            let mut config = placement;
            config["landedEdge"] = json!("left");
            write(&path, &config);
            let settings = Settings::read(&path).unwrap();
            assert_eq!(settings.landed_edge, None, "{config}");
        }
    }

    #[test]
    fn keeps_the_internal_restore_marker_until_startup_cleanup_drops_it() {
        let temp = Temp::new("restore-marker");
        let path = temp.settings();
        let mut written = json!({"scale": 0.9});
        written[PROFILE_RESTORE_MARKER] = json!(".profile-backup-1-2-3");
        write(&path, &written);

        assert_eq!(
            profile_restore_marker(&path).unwrap().as_deref(),
            Some(".profile-backup-1-2-3")
        );
        // Ordinary saves must preserve the marker while a staging directory may
        // still need it to prove the restore committed.
        let settings = Settings::read(&path).unwrap();
        assert_eq!(
            settings.other.get(PROFILE_RESTORE_MARKER),
            Some(&json!(".profile-backup-1-2-3"))
        );
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            saved[PROFILE_RESTORE_MARKER],
            json!(".profile-backup-1-2-3")
        );
    }

    #[test]
    fn migration_snapshot_skips_blank_asset_paths() {
        let temp = Temp::new("capture");
        let path = temp.settings();
        write(
            &path,
            &json!({"avatarPath": "", "speechFontPath": "  ", "scale": 0.8}),
        );
        crate::migration::capture(&path).unwrap();
        let snapshot = temp.0.join("before-native").join("settings.json");
        let saved = Settings::read(&snapshot).unwrap();
        assert_eq!(saved.scale, 0.8);
        assert_eq!(saved.avatar_path, None);
        assert_eq!(saved.speech_font_path, None);
    }

    #[test]
    fn maps_the_legacy_click_toggle_and_defaults_a_missing_mode_to_random() {
        let temp = Temp::new("click-mode");
        let path = temp.settings();
        for (file, expected) in [
            (json!({"clickActionsEnabled": true}), ClickMode::Random),
            (json!({"clickActionsEnabled": false}), ClickMode::Press),
            (json!({}), ClickMode::Random),
            (json!({"clickMode": "random"}), ClickMode::Random),
            (json!({"clickMode": "press"}), ClickMode::Press),
            (json!({"clickMode": "mixed"}), ClickMode::Mixed),
            (json!({"clickMode": "off"}), ClickMode::Off),
            (json!({"clickMode": "together"}), ClickMode::Together),
        ] {
            write(&path, &file);
            assert_eq!(
                Settings::read(&path).unwrap().click_mode,
                expected,
                "{file}"
            );
        }
        write(&path, &json!({"clickMode": "spin"}));
        let error = Settings::read(&path).err().unwrap().to_string();
        assert!(error.contains("unknown click mode"), "{error}");
        write(&path, &json!({"clickMode": 1}));
        assert!(Settings::read(&path).is_err());

        write(&path, &json!({"clickActionsEnabled": false}));
        let saved = serde_json::to_value(Settings::read(&path).unwrap()).unwrap();
        assert_eq!(saved["clickMode"], json!("press"));
        assert!(saved.get("clickActionsEnabled").is_none());

        write(&path, &json!({"clickMode": "together"}));
        let saved = serde_json::to_value(Settings::read(&path).unwrap()).unwrap();
        assert_eq!(saved["clickMode"], json!("together"));
    }

    #[test]
    fn saves_all_builtin_overrides_in_a_single_write() {
        let temp = Temp::new("builtin-batch");
        let path = temp.settings();
        write(
            &path,
            &json!({"builtinActions": {"stretch": {"speed_percent": 150}}}),
        );
        let mut store = store(&path).unwrap();
        let mut slower = crate::motion::ActionOptions::default();
        slower.speed_percent = 50;
        let mut faster = crate::motion::ActionOptions::default();
        faster.speed_percent = 200;
        store
            .save_builtin_actions(vec![
                ("stretch".to_owned(), slower),
                ("wave".to_owned(), faster),
            ])
            .unwrap();
        assert!(!store.dirty);

        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved["builtinActions"]["stretch"]["speed_percent"],
            json!(50)
        );
        assert_eq!(saved["builtinActions"]["wave"]["speed_percent"], json!(200));
        // A single write leaves the pre-update file as the backup; a second
        // write would have moved the intermediate value there instead.
        let backup: Value =
            serde_json::from_slice(&fs::read(sibling(&path, ".bak")).unwrap()).unwrap();
        assert_eq!(
            backup["builtinActions"]["stretch"]["speed_percent"],
            json!(150)
        );
        assert!(backup["builtinActions"].get("wave").is_none(), "{backup}");
    }

    #[test]
    fn an_empty_builtin_batch_leaves_the_settings_untouched() {
        let temp = Temp::new("builtin-batch-empty");
        let path = temp.settings();
        write(
            &path,
            &json!({"builtinActions": {"stretch": {"speed_percent": 150}}}),
        );
        let mut store = store(&path).unwrap();
        store.save_builtin_actions(Vec::new()).unwrap();
        assert!(!store.dirty);
        assert!(!sibling(&path, ".bak").exists());
    }

    #[test]
    fn restores_builtin_overrides_and_dirty_when_a_write_fails() {
        let temp = Temp::new("builtin-batch-rollback");
        let path = temp.settings();
        write(
            &path,
            &json!({"builtinActions": {"stretch": {"speed_percent": 150}}}),
        );
        let mut store = store(&path).unwrap();
        // A directory where the atomic write needs its temporary file makes
        // every save fail before the primary file is touched.
        fs::create_dir(sibling(&path, ".tmp")).unwrap();
        let mut options = crate::motion::ActionOptions::default();
        options.speed_percent = 50;

        assert!(store
            .save_builtin_actions(vec![
                ("stretch".to_owned(), options.clone()),
                ("wave".to_owned(), options.clone()),
            ])
            .is_err());
        assert_eq!(store.settings.builtin_actions.len(), 1);
        assert_eq!(store.settings.builtin_actions["stretch"].speed_percent, 150);
        assert!(!store.dirty);

        // The single-item entry point rolls back through the same helper.
        assert!(store.save_builtin_action("stretch", options).is_err());
        assert_eq!(store.settings.builtin_actions["stretch"].speed_percent, 150);
        assert!(!store.dirty);

        fs::remove_dir(sibling(&path, ".tmp")).unwrap();
        store
            .save_builtin_action("stretch", crate::motion::ActionOptions::default())
            .unwrap();
        assert_eq!(store.settings.builtin_actions["stretch"].speed_percent, 100);
        assert!(!store.dirty);
    }

    #[test]
    fn saving_a_legacy_builtin_override_keeps_its_new_fields_inheritable() {
        let temp = Temp::new("legacy-builtin-options");
        let path = temp.settings();
        fs::write(&path, b"{").unwrap();
        let backup = sibling(&path, ".bak");
        write(
            &backup,
            &json!({
                "builtinActions": {
                    "stretch": {"label": "自定义伸懒腰", "speed_percent": 150}
                }
            }),
        );
        let store = store(&path).unwrap();
        assert_eq!(store.settings.builtin_actions["stretch"].speed_percent, 150);
        // The backup restore and every later save keep the newer fields
        // absent, so the next catalog load still inherits the manifest's
        // category, autonomy flag and cooldown.
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let stretch = &saved["builtinActions"]["stretch"];
        assert!(stretch.get("category").is_none(), "{stretch}");
        assert!(stretch.get("autonomous").is_none(), "{stretch}");
        assert!(stretch.get("cooldown_seconds").is_none(), "{stretch}");

        let mut store = store;
        store.settings.scale = 0.8;
        store.dirty = true;
        store.save().unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let stretch = &saved["builtinActions"]["stretch"];
        assert!(stretch.get("category").is_none(), "{stretch}");
        assert!(stretch.get("autonomous").is_none(), "{stretch}");
        assert!(stretch.get("cooldown_seconds").is_none(), "{stretch}");
        assert_eq!(stretch["speed_percent"], 150);
    }

    #[test]
    fn upgrading_an_active_profile_preserves_autonomy_and_paused_statistics() {
        let temp = Temp::new("companion-upgrade");
        let path = temp.settings();
        write(
            &path,
            &json!({
                "autonomyEnabled": true,
                "autonomyIntervalSeconds": 95,
                "categoryWeights": [0, 3, 5, 0, 99, 1],
                "learnedTips": 63
            }),
        );
        let mut profile = store(&path).unwrap();
        let s = &mut profile.settings;
        assert!(!s.routine_enabled && !s.stats_enabled);
        s.routine_enabled = true;
        s.companion.record(
            crate::companion::Interaction::Pet,
            crate::action_runtime::local_time(),
        );
        profile.dirty = true;
        profile.save().unwrap();
        let saved = store(&path).unwrap().settings;
        assert!(saved.autonomy_enabled && saved.routine_enabled && !saved.stats_enabled);
        assert_eq!(saved.autonomy_interval_seconds, 95);
        assert_eq!(saved.category_weights, [0, 3, 5, 0, 99, 1]);
        assert_eq!(saved.learned_tips, 63);
        assert_eq!(saved.companion, profile.settings.companion);
        assert_ne!(saved.companion, crate::companion::Stats::default());
    }

    #[test]
    fn defaults_and_clamps_the_autonomy_settings() {
        let temp = Temp::new("autonomy");
        let path = temp.settings();
        write(&path, &json!({}));
        let legacy = Settings::read(&path).unwrap();
        assert!(!legacy.autonomy_enabled);
        assert_eq!(legacy.autonomy_interval_seconds, 60);
        assert_eq!(legacy.category_weights, [40, 20, 10, 20, 5, 5]);
        assert!(!legacy.video_walk);

        for (value, expected) in [
            (0_u16, 15_u16),
            (14, 15),
            (15, 15),
            (420, 420),
            (600, 600),
            (601, 600),
            (u16::MAX, 600),
        ] {
            write(
                &path,
                &json!({"autonomyEnabled": true, "autonomyIntervalSeconds": value}),
            );
            let settings = Settings::read(&path).unwrap();
            assert_eq!(settings.autonomy_interval_seconds, expected, "{value}");
            assert!(settings.autonomy_enabled);
        }

        write(
            &path,
            &json!({"categoryWeights": [0, 1, 100, 101, 65535, 50], "videoWalk": true}),
        );
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.category_weights, [0, 1, 100, 100, 100, 50]);
        assert!(settings.video_walk);
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["autonomyIntervalSeconds"], json!(60));
        assert_eq!(saved["categoryWeights"], json!([0, 1, 100, 100, 100, 50]));
    }

    #[test]
    fn defaults_the_dream_talk_and_random_sleep_switches() {
        let temp = Temp::new("dream-switches");
        let path = temp.settings();
        write(&path, &json!({}));
        let defaults = Settings::read(&path).unwrap();
        assert!(!defaults.dream_talk);
        assert!(!defaults.random_sleep);
        let saved = serde_json::to_value(&defaults).unwrap();
        assert_eq!(saved["dreamTalk"], json!(false));
        assert_eq!(saved["randomSleep"], json!(false));

        write(&path, &json!({"dreamTalk": true, "randomSleep": true}));
        let enabled = Settings::read(&path).unwrap();
        assert!(enabled.dream_talk);
        assert!(enabled.random_sleep);
        let saved = serde_json::to_value(&enabled).unwrap();
        assert_eq!(saved["dreamTalk"], json!(true));
        assert_eq!(saved["randomSleep"], json!(true));
    }

    #[test]
    fn defaults_and_clamps_the_idle_action_interval() {
        let temp = Temp::new("idle-interval");
        let path = temp.settings();
        for (file, expected) in [
            (json!({}), 30.),
            (json!({"idleIntervalSeconds": 10}), 30.),
            (json!({"idleIntervalSeconds": 30}), 30.),
            (json!({"idleIntervalSeconds": 45.5}), 45.5),
            (json!({"idleIntervalSeconds": 600}), 600.),
            (json!({"idleIntervalSeconds": 601}), 600.),
        ] {
            write(&path, &file);
            assert_eq!(
                Settings::read(&path).unwrap().idle_interval_seconds,
                expected,
                "{file}"
            );
        }
    }
}
