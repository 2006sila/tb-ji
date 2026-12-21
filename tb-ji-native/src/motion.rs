use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{RtlNtStatusToDosError, POINT},
    Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
};

use crate::config::{replace, sibling, Store};
use crate::profile_backup::same_regular_file;

/// The group an action belongs to. The order matches the saved
/// `Settings::category_weights` array.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    #[default]
    Daily,
    Play,
    Food,
    Mood,
    Work,
    Season,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Daily,
        Category::Play,
        Category::Food,
        Category::Mood,
        Category::Work,
        Category::Season,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Daily => "日常",
            Category::Play => "玩耍",
            Category::Food => "饮食",
            Category::Mood => "心情",
            Category::Work => "工作",
            Category::Season => "季节",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    #[default]
    Manual,
    Click,
    Idle,
    ClickIdle,
    SleepStart,
    SleepLoop,
    SleepEnd,
}

impl Trigger {
    /// Whether an action bound to `self` belongs to the category `trigger`.
    /// The combined click/idle class belongs to either single category; a
    /// single category does not belong to the combined one.
    pub fn includes(self, trigger: Trigger) -> bool {
        self == trigger
            || (self == Trigger::ClickIdle && matches!(trigger, Trigger::Click | Trigger::Idle))
    }

    pub fn is_sleep(self) -> bool {
        matches!(
            self,
            Trigger::SleepStart | Trigger::SleepLoop | Trigger::SleepEnd
        )
    }

    /// Toggles the click or idle membership of `self`. Only click and idle can
    /// be toggled: the sleep categories keep their current value.
    pub fn toggle(self, trigger: Trigger) -> Trigger {
        if self.is_sleep() {
            return self;
        }
        let (click, idle) = match self {
            Trigger::Click => (true, false),
            Trigger::Idle => (false, true),
            Trigger::ClickIdle => (true, true),
            _ => (false, false),
        };
        let (click, idle) = match trigger {
            Trigger::Click => (!click, idle),
            Trigger::Idle => (click, !idle),
            _ => return self,
        };
        match (click, idle) {
            (true, true) => Trigger::ClickIdle,
            (true, false) => Trigger::Click,
            (false, true) => Trigger::Idle,
            (false, false) => Trigger::Manual,
        }
    }
}

/// The time of day an action may play. The order matches the settings UI.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    #[default]
    Any,
    EarlyMorning,
    Morning,
    Noon,
    Afternoon,
    Evening,
    Night,
}

impl Period {
    pub const ALL: [Period; 7] = [
        Period::Any,
        Period::EarlyMorning,
        Period::Morning,
        Period::Noon,
        Period::Afternoon,
        Period::Evening,
        Period::Night,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Period::Any => "不限",
            Period::EarlyMorning => "清晨 05:00–09:00",
            Period::Morning => "上午 09:00–12:00",
            Period::Noon => "午间 12:00–14:00",
            Period::Afternoon => "下午 14:00–18:00",
            Period::Evening => "晚间 18:00–23:00",
            Period::Night => "深夜 23:00–05:00",
        }
    }

    /// Whether `hour` (0–23) falls inside this period. `Night` wraps midnight.
    pub fn matches(self, hour: u16) -> bool {
        match self {
            Period::Any => true,
            Period::EarlyMorning => (5..9).contains(&hour),
            Period::Morning => (9..12).contains(&hour),
            Period::Noon => (12..14).contains(&hour),
            Period::Afternoon => (14..18).contains(&hour),
            Period::Evening => (18..23).contains(&hour),
            Period::Night => hour >= 23 || hour < 5,
        }
    }
}

/// A single-day festival an action may play. The order matches the settings UI.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Festival {
    #[default]
    Any,
    NewYear,
    Valentines,
    LaborDay,
    ChildrensDay,
    NationalDay,
    Halloween,
    Christmas,
}

impl Festival {
    pub const ALL: [Festival; 8] = [
        Festival::Any,
        Festival::NewYear,
        Festival::Valentines,
        Festival::LaborDay,
        Festival::ChildrensDay,
        Festival::NationalDay,
        Festival::Halloween,
        Festival::Christmas,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Festival::Any => "不限",
            Festival::NewYear => "元旦 01-01",
            Festival::Valentines => "情人节 02-14",
            Festival::LaborDay => "劳动节 05-01",
            Festival::ChildrensDay => "儿童节 06-01",
            Festival::NationalDay => "国庆节 10-01",
            Festival::Halloween => "万圣节 10-31",
            Festival::Christmas => "圣诞节 12-25",
        }
    }

    /// Whether `month`/`day` is this festival's single calendar day.
    pub fn matches(self, month: u16, day: u16) -> bool {
        match self {
            Festival::Any => true,
            Festival::NewYear => month == 1 && day == 1,
            Festival::Valentines => month == 2 && day == 14,
            Festival::LaborDay => month == 5 && day == 1,
            Festival::ChildrensDay => month == 6 && day == 1,
            Festival::NationalDay => month == 10 && day == 1,
            Festival::Halloween => month == 10 && day == 31,
            Festival::Christmas => month == 12 && day == 25,
        }
    }
}

fn default_speed(value: &u16) -> bool {
    *value == 100
}

fn default_scale() -> u16 {
    100
}

fn validate_scale(scale: u16) -> Result<(), String> {
    if !(50..=150).contains(&scale) {
        return Err("动作缩放必须在 50% 到 150% 之间".into());
    }
    Ok(())
}

/// Upper bound of `ActionOptions::cooldown_seconds`.
const COOLDOWN_MAX: u16 = 3600;

#[derive(Clone, Debug)]
pub struct ActionOptions {
    pub label: Option<String>,
    pub foot: Option<[u16; 2]>,
    pub scale: u16,
    pub no_mirror: bool,
    pub trigger: Trigger,
    pub weight: u16,
    pub speed_percent: u16,
    pub next: Option<String>,
    pub disabled: bool,
    pub category: Category,
    /// Written explicitly in every non-legacy value, so an explicit `false`
    /// (the user cancelled autonomy for a manifest action that starts
    /// autonomous) survives a reload instead of being re-inherited.
    pub autonomous: bool,
    pub cooldown_seconds: u16,
    /// The time of day this action may play; `Period::Any` allows every hour.
    pub period: Period,
    /// The single-day festival this action may play; `Festival::Any` allows
    /// every day.
    pub festival: Festival,
    /// Which of the three manifest-backed fields were absent from the
    /// serialized value, in the order `category`, `autonomous`,
    /// `cooldown_seconds`. Older builtin overrides predate them, so
    /// `Catalog::load_builtin_options` inherits the manifest values for exactly
    /// those fields. `Serialize`
    /// omits the marked fields again, so saving an unrelated setting before the
    /// merge cannot freeze today's manifest values into the file (including a
    /// profile restored from an older backup).
    #[doc(hidden)]
    pub(crate) legacy_fields: [bool; 3],
    /// Whether the persisted override omitted `scale`, allowing the manifest default.
    #[doc(hidden)]
    pub(crate) legacy_scale: bool,
}

impl Default for ActionOptions {
    fn default() -> Self {
        Self {
            label: None,
            foot: None,
            scale: default_scale(),
            no_mirror: false,
            trigger: Trigger::Manual,
            weight: 1,
            speed_percent: 100,
            next: None,
            disabled: false,
            category: Category::Daily,
            autonomous: false,
            cooldown_seconds: 0,
            period: Period::Any,
            festival: Festival::Any,
            legacy_fields: [false; 3],
            legacy_scale: false,
        }
    }
}

// An omitted scale can inherit the manifest default, but null is not a scale.
fn deserialize_scale<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u16>, D::Error> {
    u16::deserialize(deserializer).map(Some)
}

// A separate wire shape records which manifest-backed fields were omitted.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ActionOptionsWire {
    label: Option<String>,
    foot: Option<[u16; 2]>,
    #[serde(deserialize_with = "deserialize_scale")]
    scale: Option<u16>,
    no_mirror: bool,
    trigger: Trigger,
    weight: u16,
    speed_percent: u16,
    next: Option<String>,
    disabled: bool,
    category: Option<Category>,
    autonomous: Option<bool>,
    cooldown_seconds: Option<u16>,
    period: Period,
    festival: Festival,
}

impl Default for ActionOptionsWire {
    fn default() -> Self {
        Self {
            label: None,
            foot: None,
            scale: None,
            no_mirror: false,
            trigger: Trigger::Manual,
            weight: 1,
            speed_percent: 100,
            next: None,
            disabled: false,
            category: None,
            autonomous: None,
            cooldown_seconds: None,
            period: Period::Any,
            festival: Festival::Any,
        }
    }
}

impl<'de> Deserialize<'de> for ActionOptions {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = ActionOptionsWire::deserialize(deserializer)?;
        let legacy_fields = [
            wire.category.is_none(),
            wire.autonomous.is_none(),
            wire.cooldown_seconds.is_none(),
        ];
        Ok(Self {
            label: wire.label,
            foot: wire.foot,
            scale: wire.scale.unwrap_or_else(default_scale),
            no_mirror: wire.no_mirror,
            trigger: wire.trigger,
            weight: wire.weight,
            speed_percent: wire.speed_percent,
            next: wire.next,
            disabled: wire.disabled,
            category: wire.category.unwrap_or_default(),
            autonomous: wire.autonomous.unwrap_or(false),
            cooldown_seconds: wire.cooldown_seconds.unwrap_or(0),
            period: wire.period,
            festival: wire.festival,
            legacy_fields,
            legacy_scale: wire.scale.is_none(),
        })
    }
}

// Keep omitted manifest defaults omitted when saving an unmerged override.
#[derive(Serialize)]
struct ActionOptionsOut<'a> {
    label: &'a Option<String>,
    foot: &'a Option<[u16; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale: Option<u16>,
    no_mirror: bool,
    trigger: &'a Trigger,
    weight: u16,
    #[serde(skip_serializing_if = "default_speed")]
    speed_percent: u16,
    next: &'a Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<Category>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autonomous: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cooldown_seconds: Option<u16>,
    period: &'a Period,
    festival: &'a Festival,
}

impl Serialize for ActionOptions {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ActionOptionsOut {
            label: &self.label,
            foot: &self.foot,
            scale: (!self.legacy_scale).then_some(self.scale),
            no_mirror: self.no_mirror,
            trigger: &self.trigger,
            weight: self.weight,
            speed_percent: self.speed_percent,
            next: &self.next,
            disabled: self.disabled,
            category: (!self.legacy_fields[0]).then_some(self.category),
            autonomous: (!self.legacy_fields[1]).then_some(self.autonomous),
            cooldown_seconds: (!self.legacy_fields[2]).then_some(self.cooldown_seconds),
            period: &self.period,
            festival: &self.festival,
        }
        .serialize(serializer)
    }
}

impl PartialEq for ActionOptions {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
            && self.foot == other.foot
            && self.scale == other.scale
            && self.no_mirror == other.no_mirror
            && self.trigger == other.trigger
            && self.weight == other.weight
            && self.speed_percent == other.speed_percent
            && self.next == other.next
            && self.disabled == other.disabled
            && self.category == other.category
            && self.autonomous == other.autonomous
            && self.cooldown_seconds == other.cooldown_seconds
            && self.period == other.period
            && self.festival == other.festival
    }
}

impl Eq for ActionOptions {}

impl ActionOptions {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .label
            .as_ref()
            .is_some_and(|label| label.trim().is_empty() || label.contains('\0'))
        {
            return Err("动作名称不能为空或包含空字符".into());
        }
        if self
            .foot
            .is_some_and(|[x, y]| u32::from(x.max(y)) > IMPORTED_ANCHOR_SPACE)
        {
            return Err("脚点坐标必须在 0 到 1024 之间".into());
        }
        validate_scale(self.scale)?;
        if !(1..=100).contains(&self.weight) {
            return Err("动作权重必须在 1 到 100 之间".into());
        }
        if !(50..=200).contains(&self.speed_percent) {
            return Err("动作倍速必须在 50% 到 200% 之间".into());
        }
        if self.next.as_ref().is_some_and(|id| id.trim().is_empty()) {
            return Err("后续动作 ID 不能为空".into());
        }
        if self.cooldown_seconds > COOLDOWN_MAX {
            return Err(format!("自主冷却必须在 0 到 {COOLDOWN_MAX} 秒之间"));
        }
        Ok(())
    }

    /// Applies the fields a persisted override did not contain from the
    /// manifest action it overrides, then marks the value fully explicit.
    fn inherit_missing(&mut self, defaults: &ActionOptions) {
        if self.legacy_fields[0] {
            self.category = defaults.category;
        }
        if self.legacy_fields[1] {
            self.autonomous = defaults.autonomous;
        }
        if self.legacy_fields[2] {
            self.cooldown_seconds = defaults.cooldown_seconds;
        }
        self.legacy_fields = [false; 3];
        if self.legacy_scale {
            self.scale = defaults.scale;
            self.legacy_scale = false;
        }
    }

    pub fn anchor(&self, source: &Source, size: u32) -> POINT {
        match self.foot {
            Some(foot) => normalized_anchor(foot.map(u32::from), size),
            None => source.anchor(size),
        }
    }
}

/// Scales an authored clip duration by a validated `ActionOptions` speed.
/// A higher percentage plays faster and therefore returns a shorter duration.
pub fn playback_duration(duration: Duration, speed_percent: u16) -> Duration {
    duration * 100 / u32::from(speed_percent)
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    Loop,
    Once,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    idle: String,
    fallback: Source,
    actions: Vec<Entry>,
    bindings: Option<ManifestBindings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestBindings {
    sleep: Option<SleepBinding>,
    wander: Option<String>,
    drag: Option<String>,
    drag_transition: Option<DragTransitionBinding>,
    work_done: Option<String>,
    impact: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SleepBinding {
    start: String,
    r#loop: String,
    end: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DragTransitionBinding {
    start: String,
    end: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    label: String,
    path: PathBuf,
    canvas: [u32; 2],
    foot: [u32; 2],
    playback: Playback,
    next: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    no_mirror: bool,
    #[serde(default)]
    trigger: Trigger,
    #[serde(default)]
    category: Category,
    #[serde(default)]
    autonomous: bool,
    #[serde(default)]
    cooldown_seconds: u16,
    #[serde(default = "default_scale")]
    scale: u16,
    #[serde(default)]
    previous_video: Vec<PreviousVideo>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub canvas: [u32; 2],
    pub foot: [u32; 2],
}

// Imported clips have no manifest canvas: the decoder detects it from the file.
const IMPORTED_CANVAS: [u32; 2] = [0, 0];
const IMPORTED_ANCHOR_SPACE: u32 = 1024;
const IMPORTED_LABEL: &str = "导入动作";

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviousVideo {
    size: u32,
    sha256: String,
}

fn matches_previous_sleep_video(versions: &[PreviousVideo], path: &Path) -> io::Result<bool> {
    if versions.is_empty() {
        return Ok(false);
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let size = metadata.len();
    if !metadata.is_file() || !versions.iter().any(|entry| u64::from(entry.size) == size) {
        return Ok(false);
    }
    let mut bytes = Vec::with_capacity(size as usize + 1);
    fs::File::open(path)?
        .take(size + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Ok(false);
    }
    let mut digest = [0; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    Ok(versions.iter().any(|entry| {
        u64::from(entry.size) == size
            && digest
                .iter()
                .flat_map(|byte| [HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]])
                .eq(entry.sha256.bytes())
    }))
}

pub fn clip_options_path(path: &Path) -> PathBuf {
    sibling(path, ".json")
}

fn imported_label(path: &Path) -> String {
    let label = path.file_stem().unwrap_or_default().to_string_lossy();
    if label.trim().is_empty() {
        IMPORTED_LABEL.into()
    } else {
        label.into_owned()
    }
}

// The action directory holds published clips plus the app's own staging names.
// Recovery runs before any action task starts, so a surviving staging entry
// belongs to an interrupted job; anything unrecognized is left untouched.
const ORPHAN_SETTINGS: &str = ".orphan-action-settings";

// Matches `action_pack::Staging`: `.action-pack-<pid>-<nanos>-<counter>`.
fn action_staging_dir(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(".action-pack-") else {
        return false;
    };
    let parts = rest.split('-').collect::<Vec<_>>();
    parts.len() == 3 && parts.iter().copied().all(decimal)
}

// Matches the temporary file `save_options` writes before its atomic replace.
// A surviving temp never committed, so the sidecar (or its absence) is the
// authoritative state and the draft is discarded during recovery.
fn settings_temp(name: &str) -> bool {
    let Some(rest) = name.strip_suffix(".tmp") else {
        return false;
    };
    let Some((rest, sequence)) = rest.rsplit_once('.') else {
        return false;
    };
    let Some((owner, pid)) = rest.rsplit_once('.') else {
        return false;
    };
    decimal(sequence) && decimal(pid) && owner.to_ascii_lowercase().ends_with(".webm.json")
}

// Matches the staged copy `video::import_action` writes before publishing.
fn asset_staging(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".tmp") else {
        return false;
    };
    stem.strip_prefix("asset-").is_some_and(decimal)
}

fn decimal(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn discard_staging(path: &Path, directory: bool) {
    let removed = if directory {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    if let Err(error) = removed {
        eprintln!("{}: 无法清理暂存文件：{error}", path.display());
    }
}

// Settings with no video are kept, never deleted: an interrupted publication
// can leave the sidecar behind even though its clip never arrived, and the
// user may only have these values. The archive keeps them out of the namespace
// so a later import of the same name starts from defaults instead of silently
// inheriting them, and a companion video is never touched.
fn archive_orphan_settings(sidecar: &Path) -> crate::Result<()> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let directory = sidecar
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let archive = directory.join(ORPHAN_SETTINGS);
    fs::create_dir_all(&archive)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = sidecar.file_name().ok_or("动作设置缺少文件名")?;
    let target = archive.join(format!("{time}-{sequence}-{}", name.to_string_lossy()));
    crate::video::publish_new(sidecar, &target)
        .map_err(|error| format!("{}: {error}", sidecar.display()))?;
    Ok(())
}

fn load_options(path: &Path) -> ActionOptions {
    let path = clip_options_path(path);
    let options = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<ActionOptions>(&bytes)
            .map_err(|error| error.to_string())
            .and_then(|options| {
                options.validate()?;
                Ok(options)
            }),
        Err(error) if error.kind() == ErrorKind::NotFound => return ActionOptions::default(),
        Err(error) => Err(error.to_string()),
    };
    options.unwrap_or_else(|error| {
        eprintln!("{}: 动作设置无效：{error}", path.display());
        ActionOptions::default()
    })
}

fn save_options(path: &Path, options: &ActionOptions) -> crate::Result<()> {
    write_sidecar(path, |file| {
        serde_json::to_writer_pretty(&mut *file, options)?;
        file.write_all(b"\n")?;
        Ok(())
    })
}

fn write_sidecar(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> crate::Result<()>,
) -> crate::Result<()> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = sibling(path, &format!(".{}.{sequence}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> crate::Result<()> {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        replace(path, &temp, None)?;
        Ok(())
    })();
    if result.is_err() {
        if let Err(error) = fs::remove_file(&temp) {
            eprintln!("{}: 清理动作设置临时文件失败：{error}", temp.display());
        }
    }
    result.map_err(|error| format!("{}: {error}", path.display()).into())
}

fn normalized_anchor([x, y]: [u32; 2], size: u32) -> POINT {
    let space = u64::from(IMPORTED_ANCHOR_SPACE);
    let scale = |value| ((u64::from(value) * u64::from(size) + space / 2) / space) as i32;
    POINT {
        x: scale(x),
        y: scale(y),
    }
}

impl Source {
    fn resolve(mut self, directory: &Path, extension: &str) -> Result<Self, String> {
        let [width, height] = self.canvas;
        let [x, y] = self.foot;
        if width == 0 || height == 0 || x > width || y > height || width.max(height) > 8192 {
            return Err(format!(
                "{}: invalid canvas or foot anchor",
                self.path.display()
            ));
        }
        if self.path.extension().and_then(|value| value.to_str()) != Some(extension)
            || self
                .path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(format!(
                "{}: expected a relative .{extension} asset path",
                self.path.display()
            ));
        }
        self.path = directory.join(self.path);
        Ok(self)
    }

    pub fn anchor(&self, size: u32) -> POINT {
        let [width, height] = self.canvas;
        if self.canvas == IMPORTED_CANVAS {
            // Imported foot anchors are authored in a 1024-unit output square and scale to size.
            return normalized_anchor(self.foot, size);
        }
        let longest = width.max(height);
        let scale = |value| (value * size + longest / 2) / longest;
        POINT {
            x: ((size - scale(width).max(1)) / 2 + scale(self.foot[0])) as i32,
            y: (size - scale(height).max(1) + scale(self.foot[1])) as i32,
        }
    }
}

/// Bundled bidirectional walk segments. They are internal playback resources
/// for the video-walk state machine, never user-selectable actions.
pub const BUILTIN_WALK_IDS: [&str; 6] = [
    "walk_right_in",
    "walk_right_loop",
    "walk_right_out",
    "walk_left_in",
    "walk_left_loop",
    "walk_left_out",
];

#[derive(Clone)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub source: Source,
    pub playback: Playback,
    pub options: ActionOptions,
    pub imported: bool,
    pub hidden: bool,
    pub removed: bool,
}

impl Action {
    /// Bundled walk clips remain reachable through `Catalog::index_by_id` for
    /// playback, but stay out of every list, editor, successor picker and
    /// automatic selection pool.
    pub fn internal(&self) -> bool {
        BUILTIN_WALK_IDS.contains(&self.id.as_str())
    }

    pub(super) fn editable(&self) -> bool {
        !self.hidden && !self.removed && self.playback == Playback::Once
    }

    pub(super) fn enabled(&self) -> bool {
        !self.removed && !self.options.disabled
    }

    pub(super) fn listed(&self) -> bool {
        !self.hidden && self.enabled()
    }

    pub fn anchor(&self, size: u32) -> POINT {
        self.options.anchor(&self.source, size)
    }
}

#[derive(Clone)]
pub struct Catalog {
    pub actions: Vec<Action>,
    pub idle: usize,
    pub fallback: Source,
    pub(super) bindings: Bindings,
    sleep_aliases: HashMap<usize, usize>,
    previous_sleep_videos: HashMap<usize, Vec<PreviousVideo>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Bindings {
    pub(super) sleep: Option<[usize; 3]>,
    pub(super) wander: Option<usize>,
    pub(super) drag: Option<usize>,
    pub(super) drag_transition: Option<[usize; 2]>,
    pub(super) work_done: Option<usize>,
    pub(super) impact: Option<usize>,
}

impl Bindings {
    fn is_drag_clip(&self, index: usize) -> bool {
        self.drag == Some(index)
            || self
                .drag_transition
                .is_some_and(|transition| transition.contains(&index))
    }
}

impl ManifestBindings {
    fn resolve(
        &self,
        entries: &[Entry],
        indexes: &HashMap<&str, usize>,
        idle: usize,
    ) -> Result<Bindings, String> {
        let mut assigned = [(idle, ""); 9];
        let mut assigned_count = 0;
        let mut resolve = |role: &'static str, id: &str, playback, require_hidden| {
            let &index = indexes
                .get(id)
                .ok_or_else(|| format!("bindings.{role}: unknown action ID {id}"))?;
            if index == idle {
                return Err(format!("bindings.{role}: {id} is the idle action"));
            }
            let entry = &entries[index];
            if entry.playback != playback {
                let expected = match playback {
                    Playback::Loop => "loop",
                    Playback::Once => "once",
                };
                return Err(format!(
                    "bindings.{role}: {id} must use playback {expected}"
                ));
            }
            if require_hidden && !entry.hidden {
                return Err(format!("bindings.{role}: {id} requires hidden: true"));
            }
            if let Some((_, previous)) = assigned[..assigned_count]
                .iter()
                .find(|(assigned_index, _)| *assigned_index == index)
            {
                return Err(format!(
                    "bindings.{role}: {id} is already bound to {previous}"
                ));
            }
            assigned[assigned_count] = (index, role);
            assigned_count += 1;
            Ok(index)
        };

        let sleep = match &self.sleep {
            Some(sleep) => Some([
                resolve("sleep.start", &sleep.start, Playback::Once, true)?,
                resolve("sleep.loop", &sleep.r#loop, Playback::Loop, true)?,
                resolve("sleep.end", &sleep.end, Playback::Once, true)?,
            ]),
            None => None,
        };
        let wander = self
            .wander
            .as_deref()
            .map(|id| resolve("wander", id, Playback::Loop, true))
            .transpose()?;
        let drag = self
            .drag
            .as_deref()
            .map(|id| resolve("drag", id, Playback::Loop, true))
            .transpose()?;
        let drag_transition = match &self.drag_transition {
            Some(transition) => {
                if drag.is_none() {
                    return Err("bindings.drag_transition requires bindings.drag".into());
                }
                Some([
                    resolve(
                        "drag_transition.start",
                        &transition.start,
                        Playback::Once,
                        true,
                    )?,
                    resolve("drag_transition.end", &transition.end, Playback::Once, true)?,
                ])
            }
            None => None,
        };
        let work_done = self
            .work_done
            .as_deref()
            .map(|id| resolve("work_done", id, Playback::Once, false))
            .transpose()?;
        let impact = self
            .impact
            .as_deref()
            .map(|id| resolve("impact", id, Playback::Once, false))
            .transpose()?;
        Ok(Bindings {
            sleep,
            wander,
            drag,
            drag_transition,
            work_done,
            impact,
        })
    }
}

impl Catalog {
    pub fn load(path: &Path) -> Result<Self, String> {
        let result = (|| {
            let bytes = fs::read(path).map_err(|error| error.to_string())?;
            let manifest: Manifest =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            Self::resolve(manifest, path.parent().expect("manifest file has a parent"))
        })();
        result.map_err(|error| format!("{}: {error}", path.display()))
    }

    fn resolve(mut manifest: Manifest, directory: &Path) -> Result<Self, String> {
        let mut indexes = HashMap::with_capacity(manifest.actions.len());
        for (index, entry) in manifest.actions.iter().enumerate() {
            if entry.id.is_empty()
                || entry.label.trim().is_empty()
                || indexes.insert(entry.id.as_str(), index).is_some()
            {
                return Err(format!(
                    "empty label or empty/duplicate action ID: {}",
                    entry.id
                ));
            }
            if entry.cooldown_seconds > COOLDOWN_MAX {
                return Err(format!(
                    "{}: 自主冷却必须在 0 到 {COOLDOWN_MAX} 秒之间",
                    entry.id
                ));
            }
            validate_scale(entry.scale).map_err(|error| format!("{}: {error}", entry.id))?;
        }
        let idle = *indexes
            .get(manifest.idle.as_str())
            .ok_or("idle action is missing")?;
        if manifest.actions[idle].playback != Playback::Loop {
            return Err("idle action must loop".into());
        }
        let bindings = manifest
            .bindings
            .as_ref()
            .map(|bindings| bindings.resolve(&manifest.actions, &indexes, idle))
            .transpose()?
            .unwrap_or_default();
        let previous_sleep_videos = bindings
            .sleep
            .into_iter()
            .flatten()
            .filter_map(|index| {
                let versions = std::mem::take(&mut manifest.actions[index].previous_video);
                (!versions.is_empty()).then_some((index, versions))
            })
            .collect();
        let mut actions = Vec::with_capacity(manifest.actions.len());
        for entry in &manifest.actions {
            if entry.next.is_some() && entry.playback != Playback::Once {
                return Err(format!("{}: only a one-shot action takes next", entry.id));
            }
            let trigger = match entry.trigger {
                Trigger::Manual => Trigger::Manual,
                trigger @ (Trigger::Click | Trigger::Idle | Trigger::ClickIdle) => {
                    let role = match trigger {
                        Trigger::Click => "click",
                        Trigger::Idle => "idle",
                        _ => "click/idle",
                    };
                    if entry.playback != Playback::Once {
                        return Err(format!(
                            "{}: a looping clip cannot use the {role} trigger",
                            entry.id
                        ));
                    }
                    if entry.hidden {
                        return Err(format!(
                            "{}: a hidden clip cannot use the {role} trigger",
                            entry.id
                        ));
                    }
                    trigger
                }
                _ => {
                    return Err(format!(
                        "{}: the manifest can only default manual, click, idle or click_idle",
                        entry.id
                    ))
                }
            };
            let source = Source {
                path: entry.path.clone(),
                canvas: entry.canvas,
                foot: entry.foot,
            }
            .resolve(directory, "webm")?;
            actions.push(Action {
                id: entry.id.clone(),
                label: entry.label.clone(),
                source,
                playback: entry.playback,
                options: ActionOptions {
                    next: entry.next.clone(),
                    no_mirror: entry.no_mirror,
                    trigger,
                    category: entry.category,
                    autonomous: entry.autonomous,
                    cooldown_seconds: entry.cooldown_seconds,
                    scale: entry.scale,
                    ..ActionOptions::default()
                },
                imported: false,
                hidden: entry.hidden,
                removed: false,
            });
        }
        let catalog = Self {
            actions,
            idle,
            fallback: manifest.fallback.resolve(directory, "png")?,
            bindings,
            sleep_aliases: HashMap::new(),
            previous_sleep_videos,
        };
        for (index, action) in catalog.actions.iter().enumerate() {
            catalog.validate_chain(index, action.options.next.as_deref(), false)?;
        }
        Ok(catalog)
    }

    pub fn load_imported(&mut self, directory: &Path) -> crate::Result<()> {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let mut paths = Vec::new();
        // Loading runs once at startup, before any action task starts, so every
        // recognized staging name below belongs to an interrupted job.
        for entry in entries.into_iter().flatten() {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if file_type.is_dir() {
                if !file_type.is_symlink() && action_staging_dir(&name) {
                    discard_staging(&path, true);
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("webm"))
            {
                paths.push(path);
            } else if name.to_ascii_lowercase().ends_with(".webm.json") {
                // `file_stem` drops the `.json` extension and keeps the Unicode
                // file name intact, so the companion lookup never rewrites it.
                let Some(stem) = path.file_stem() else {
                    continue;
                };
                let video = path.with_file_name(stem);
                match fs::symlink_metadata(&video) {
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        if let Err(error) = archive_orphan_settings(&path) {
                            eprintln!("{}: 无法归档孤立动作设置：{error}", path.display());
                        }
                    }
                    Err(error) => eprintln!(
                        "{}: 无法确认配套视频：{error}，保留动作设置",
                        video.display()
                    ),
                }
            } else if settings_temp(&name) || asset_staging(&name) {
                discard_staging(&path, false);
            }
        }
        paths.sort();
        for path in paths {
            self.add_imported(path);
        }
        for action in self.actions.iter().filter(|action| !action.removed) {
            if let Some(id) = &action.options.next {
                if self.index_by_id(id).is_none() {
                    eprintln!("{}: 找不到后续动作 {id}", action.id);
                }
            }
        }
        Ok(())
    }

    /// Collapse original copies and earlier color grades of the bundled sleep pack.
    /// Keep the imported files and IDs so backups and existing links still resolve.
    pub(super) fn reconcile_bundled_sleep(
        &mut self,
        overrides: &BTreeMap<String, ActionOptions>,
    ) -> std::io::Result<()> {
        let Some(builtin) = self.bindings.sleep else {
            return Ok(());
        };
        let [start, looping, end] = builtin;
        let mut preferred: Option<[usize; 3]> = None;
        for (copy, action) in self.actions.iter().enumerate() {
            if !Self::legacy_sleep_name(action, &self.actions[start].id) {
                continue;
            }
            let linked =
                |index: usize| self.index_by_id(self.actions[index].options.next.as_deref()?);
            let Some(middle) = linked(copy) else {
                continue;
            };
            let Some(last) = linked(middle) else {
                continue;
            };
            let copies = [copy, middle, last];
            if self.actions[last].options.next.is_some()
                || !self.matches_bundled_sleep(start, copy, Trigger::SleepStart)?
                || !self.matches_bundled_sleep(looping, middle, Trigger::SleepLoop)?
                || !self.matches_bundled_sleep(end, last, Trigger::SleepEnd)?
            {
                continue;
            }
            self.sleep_aliases.extend(copies.into_iter().zip(builtin));
            let rank = |index: usize| {
                let id = &self.actions[index].id;
                (id.len(), id)
            };
            if preferred.is_none_or(|[earlier, _, _]| rank(copy) < rank(earlier)) {
                preferred = Some(copies);
            }
        }
        if let Some(copies) = preferred {
            for (index, copy) in builtin.into_iter().zip(copies) {
                if !overrides.contains_key(&self.actions[index].id) {
                    self.actions[index].options.disabled = self.actions[copy].options.disabled;
                }
            }
        }
        for (&copy, &index) in &self.sleep_aliases {
            self.actions[copy].hidden = true;
            self.actions[copy].options.disabled = self.actions[index].options.disabled;
        }
        Ok(())
    }

    fn legacy_sleep_name(action: &Action, builtin_id: &str) -> bool {
        if !action.imported || action.removed {
            return false;
        }
        let Some(suffix) = action
            .id
            .strip_prefix("imported:")
            .and_then(|id| id.strip_prefix(builtin_id))
        else {
            return false;
        };
        suffix.is_empty()
            || suffix.strip_prefix('-').is_some_and(|numbers| {
                numbers.split('-').all(|number| {
                    !number.starts_with('0') && number.parse::<u32>().is_ok_and(|n| n >= 2)
                })
            })
    }

    fn matches_bundled_sleep(
        &self,
        index: usize,
        copy: usize,
        trigger: Trigger,
    ) -> std::io::Result<bool> {
        let action = &self.actions[index];
        let imported = &self.actions[copy];
        let opts = &imported.options;
        let foot = action.anchor(IMPORTED_ANCHOR_SPACE);
        let imported_foot = imported.anchor(IMPORTED_ANCHOR_SPACE);
        if !Self::legacy_sleep_name(imported, &action.id)
            || imported.label != action.label
            || opts.trigger != trigger
            || opts.scale != action.options.scale
            || opts.weight != action.options.weight
            || (imported_foot.x, imported_foot.y) != (foot.x, foot.y)
        {
            return Ok(false);
        }
        if opts.no_mirror != action.options.no_mirror && !opts.no_mirror {
            return Ok(false);
        }
        if same_regular_file(&action.source.path, &imported.source.path)? {
            return Ok(true);
        }
        // Previous bundles opted out of mirroring. Accept that saved option
        // only for known media, so a custom clip can keep its own orientation.
        matches_previous_sleep_video(
            self.previous_sleep_videos
                .get(&index)
                .map_or(&[], Vec::as_slice),
            &imported.source.path,
        )
    }

    pub(super) fn action_switch_index(&self, index: usize) -> usize {
        self.sleep_aliases.get(&index).copied().unwrap_or(index)
    }

    fn append_imported(&mut self, path: PathBuf) -> usize {
        let anchor = self.actions[self.idle].anchor(IMPORTED_ANCHOR_SPACE);
        let stem = imported_label(&path);
        let options = load_options(&path);
        let index = self.actions.len();
        self.actions.push(Action {
            id: format!("imported:{stem}"),
            label: options.label.clone().unwrap_or(stem),
            source: Source {
                path,
                canvas: IMPORTED_CANVAS,
                foot: [anchor.x as u32, anchor.y as u32],
            },
            playback: Playback::Once,
            options,
            imported: true,
            hidden: false,
            removed: false,
        });
        index
    }

    pub(super) fn validate_imports(
        mut self,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(), String> {
        let start = self.actions.len();
        for path in paths {
            let id = format!("imported:{}", imported_label(&path));
            if self.index_by_id(&id).is_some() {
                return Err(format!("动作 ID 已存在：{id}"));
            }
            self.append_imported(path);
        }
        for index in start..self.actions.len() {
            self.validate_chain(index, self.actions[index].options.next.as_deref(), true)?;
        }
        Ok(())
    }

    pub(super) fn add_imported(&mut self, path: PathBuf) {
        let index = self.append_imported(path);
        let action = &self.actions[index];
        if let Err(error) = self.validate_chain(index, action.options.next.as_deref(), true) {
            eprintln!(
                "{}: {error}",
                clip_options_path(&action.source.path).display()
            );
            self.actions[index].options.next = None;
        }
    }

    pub(super) fn load_builtin_options(
        &mut self,
        settings: &BTreeMap<String, ActionOptions>,
    ) -> Result<(), String> {
        let overrides = self
            .actions
            .iter()
            .enumerate()
            .filter(|(_, action)| !action.imported && action.editable())
            .filter_map(|(index, action)| settings.get(&action.id).map(|options| (index, options)))
            .collect::<Vec<_>>();
        for &(index, options) in &overrides {
            options
                .validate()
                .map_err(|error| format!("{}：{error}", self.actions[index].id))?;
        }
        let defaults: Vec<_> = overrides
            .iter()
            .map(|&(index, options)| {
                let mut merged = options.clone();
                merged.inherit_missing(&self.actions[index].options);
                // A previously unresolved ID can now belong to the drag sequence.
                // Keep the rest of the saved override, as with imported sidecars.
                if let Some(target) = merged.next.as_deref().and_then(|id| self.index_by_id(id)) {
                    if let Err(error) = self.validate_successor_target(target) {
                        eprintln!("{}: {error}", self.actions[index].id);
                        merged.next = None;
                    }
                }
                std::mem::replace(&mut self.actions[index].options, merged)
            })
            .collect();
        for &(index, _) in &overrides {
            if let Err(error) =
                self.validate_chain(index, self.actions[index].options.next.as_deref(), true)
            {
                for ((index, _), options) in overrides.into_iter().zip(defaults) {
                    self.actions[index].options = options;
                }
                return Err(error);
            }
        }
        for (index, options) in overrides {
            if let Some(label) = &options.label {
                self.actions[index].label.clone_from(label);
            }
        }
        for action in &self.actions {
            if !action.imported && !action.editable() {
                if let Some(options) = settings.get(&action.id) {
                    options
                        .validate()
                        .map_err(|error| format!("{}：{error}", action.id))?;
                }
            }
        }
        for (index, action) in self.actions.iter_mut().enumerate() {
            if !action.imported && !action.editable() {
                if let Some(options) = settings.get(&action.id) {
                    // Special builtin clips keep their manifest label, timing
                    // and bindings; only `set_speed` and the enable switch are
                    // user settings. The idle clip has no switch.
                    action.options.speed_percent = options.speed_percent;
                    if index != self.idle {
                        action.options.disabled = options.disabled;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn set_enabled(
        &mut self,
        index: usize,
        enabled: bool,
        store: &mut Store,
    ) -> crate::Result<()> {
        let index = self.action_switch_index(index);
        let action = &mut self.actions[index];
        let mut options = action.options.clone();
        options.disabled = !enabled;
        if action.imported {
            save_options(&clip_options_path(&action.source.path), &options)?;
        } else {
            store.save_builtin_action(&action.id, options.clone())?;
        }
        action.options = options;
        for (&copy, &target) in &self.sleep_aliases {
            if index == target {
                self.actions[copy].options.disabled = !enabled;
            }
        }
        Ok(())
    }

    /// Persists the speed of a non-editable builtin clip, such as a hidden
    /// sleep clip or a looping clip. Their manifest options stay fixed, so only
    /// the speed joins the builtin action settings.
    pub(super) fn set_speed(
        &mut self,
        index: usize,
        speed_percent: u16,
        store: &mut Store,
    ) -> crate::Result<()> {
        let index = self.action_switch_index(index);
        let action = &mut self.actions[index];
        let mut options = action.options.clone();
        options.speed_percent = speed_percent;
        options.validate()?;
        if action.imported {
            save_options(&clip_options_path(&action.source.path), &options)?;
        } else {
            store.save_builtin_action(&action.id, options.clone())?;
        }
        action.options = options;
        Ok(())
    }

    /// Validate all successor edges against the final graph, independent of edit order.
    pub(super) fn save_drafts(
        &mut self,
        mut edits: Vec<(usize, ActionOptions)>,
        store: &mut Store,
    ) -> crate::Result<()> {
        for (index, options) in &mut edits {
            if !self.actions[*index].editable() {
                *index = self.action_switch_index(*index);
                let speed = options.speed_percent;
                options.clone_from(&self.actions[*index].options);
                options.speed_percent = speed;
            }
            let action = &self.actions[*index];
            options
                .validate()
                .map_err(|e| format!("“{}”：{e}", action.label))?;
            if action.editable() && !action.imported && options.label.is_none() {
                return Err(format!("“{}”：请填写动作名称。", action.label).into());
            }
        }
        for (index, options) in &mut edits {
            std::mem::swap(&mut self.actions[*index].options, options);
        }
        if let Err(error) = self.persist_drafts(&edits, store) {
            for (index, options) in edits.into_iter().rev() {
                self.actions[index].options = options;
            }
            return Err(error);
        }
        for (index, _) in edits {
            let action = &mut self.actions[index];
            if action.editable() {
                if let Some(label) = &action.options.label {
                    action.label.clone_from(label);
                } else if action.imported {
                    action.label = imported_label(&action.source.path);
                }
            }
        }
        Ok(())
    }

    fn persist_drafts(
        &self,
        edits: &[(usize, ActionOptions)],
        store: &mut Store,
    ) -> crate::Result<()> {
        let mut builtin = Vec::new();
        for &(index, _) in edits {
            let action = &self.actions[index];
            if action.editable() {
                self.validate_chain(index, action.options.next.as_deref(), false)
                    .map_err(|e| format!("“{}”：{e}", action.label))?;
            }
            if !action.imported {
                builtin.push((action.id.clone(), action.options.clone()));
            }
        }
        // Imported actions have independent JSON files. Restore their exact bytes
        // if a subsequent file or the final settings replacement fails.
        let mut written = Vec::new();
        let commit = (|| -> crate::Result<()> {
            for &(index, _) in edits {
                let action = &self.actions[index];
                if !action.imported {
                    continue;
                }
                let path = clip_options_path(&action.source.path);
                let before = match fs::read(&path) {
                    Ok(data) => Some(data),
                    Err(e) if e.kind() == ErrorKind::NotFound => None,
                    Err(e) => return Err(format!("{}：{e}", path.display()).into()),
                };
                save_options(&path, &action.options)?;
                written.push((path, before));
            }
            if !builtin.is_empty() {
                store.save_builtin_actions(builtin)?;
            }
            Ok(())
        })();
        if let Err(error) = commit {
            let mut message = error.to_string();
            for (path, before) in written.into_iter().rev() {
                let result = match before {
                    Some(data) => write_sidecar(&path, |file| Ok(file.write_all(&data)?)),
                    None => fs::remove_file(&path).map_err(Into::into),
                };
                if let Err(e) = result {
                    message.push_str(&format!("\n无法还原 {}：{e}", path.display()));
                }
            }
            return Err(message.into());
        }
        Ok(())
    }

    pub(super) fn update_builtin(
        &mut self,
        index: usize,
        options: ActionOptions,
        store: &mut Store,
    ) -> crate::Result<()> {
        let action = &self.actions[index];
        debug_assert!(!action.imported && action.editable());
        options.validate()?;
        let label = options.label.as_ref().ok_or("请填写动作名称。")?;
        self.validate_chain(index, options.next.as_deref(), false)?;
        store.save_builtin_action(&action.id, options.clone())?;
        let action = &mut self.actions[index];
        action.label.clone_from(label);
        action.options = options;
        Ok(())
    }

    pub fn update_imported(&mut self, index: usize, options: ActionOptions) -> crate::Result<()> {
        options.validate()?;
        let path = &self.imported_action(index)?.source.path;
        self.validate_chain(index, options.next.as_deref(), false)?;
        save_options(&clip_options_path(path), &options)?;

        let action = &mut self.actions[index];
        action.label = options
            .label
            .clone()
            .unwrap_or_else(|| imported_label(&action.source.path));
        action.options = options;
        Ok(())
    }

    pub fn remove_imported(&mut self, index: usize) -> crate::Result<()> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = &self.imported_action(index)?.source.path;
        let sidecar = clip_options_path(path);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let staged = path.with_file_name(format!(".removed-{}-{sequence}.tmp", std::process::id()));
        let has_sidecar = match crate::video::publish_new(&sidecar, &staged) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => return Err(format!("{}: {error}", sidecar.display()).into()),
        };
        match fs::remove_file(path) {
            Ok(()) => {}
            // The clip vanished while the library still listed it: nothing is
            // left to play, so the action still leaves the library.
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                if has_sidecar {
                    if let Err(rollback) = crate::video::publish_new(&staged, &sidecar) {
                        return Err(format!(
                            "{}: {error}；无法恢复动作设置：{rollback}，副本保存在 {}",
                            path.display(),
                            staged.display()
                        )
                        .into());
                    }
                }
                return Err(format!("{}: {error}", path.display()).into());
            }
        }
        self.actions[index].removed = true;
        if has_sidecar {
            if let Err(error) = fs::remove_file(&staged) {
                eprintln!(
                    "{}: 无法清理已移除动作的临时设置：{error}",
                    staged.display()
                );
            }
        }
        Ok(())
    }

    fn imported_action(&self, index: usize) -> Result<&Action, String> {
        self.actions
            .get(index)
            .filter(|action| action.imported && !action.removed)
            .ok_or_else(|| "只能修改现有的导入动作".into())
    }

    pub(super) fn index_by_id(&self, id: &str) -> Option<usize> {
        self.actions
            .iter()
            .position(|action| !action.removed && action.id == id)
    }

    fn validate_successor_target(&self, target: usize) -> Result<(), String> {
        if self.actions[target].internal() {
            return Err(format!(
                "内部行走片段不能作为后续动作：{}",
                self.actions[target].id
            ));
        }
        if self.bindings.is_drag_clip(target) {
            return Err(format!(
                "拖拽动作不能作为后续动作：{}",
                self.actions[target].id
            ));
        }
        Ok(())
    }

    fn validate_chain<'a>(
        &'a self,
        index: usize,
        mut next: Option<&'a str>,
        allow_missing: bool,
    ) -> Result<(), String> {
        if next.is_some()
            && (self
                .bindings
                .sleep
                .is_some_and(|sleep| sleep.contains(&index))
                || self.bindings.wander == Some(index)
                || self.bindings.is_drag_clip(index)
                || self.bindings.work_done == Some(index)
                || self.bindings.impact == Some(index))
        {
            return Err(format!(
                "{}: a bound action cannot define next",
                self.actions[index].id
            ));
        }
        // Only the edge this edit proposes must resolve. Edges deeper in the
        // chain already live in the catalog: their clip may have been removed
        // since, and playback falls back to idle, so they must not block an
        // unrelated edit (or a later reimport of the missing clip).
        let mut proposed = true;
        for _ in 0..self.actions.len() {
            let Some(id) = next else {
                return Ok(());
            };
            let Some(target) = self.index_by_id(id) else {
                return if allow_missing || !proposed {
                    Ok(())
                } else {
                    Err(format!("找不到后续动作 {id}"))
                };
            };
            self.validate_successor_target(target)?;
            proposed = false;
            if target == index {
                return Err(format!("后续动作形成循环：{id}"));
            }
            next = self.actions[target].options.next.as_deref();
        }
        Err("后续动作形成循环".into())
    }

    pub fn after(&self, index: usize) -> usize {
        let action = &self.actions[index];
        if action.removed {
            return self.idle;
        }
        match action.playback {
            Playback::Loop => index,
            Playback::Once => action
                .options
                .next
                .as_deref()
                .and_then(|id| self.index_by_id(id))
                .unwrap_or(self.idle),
        }
    }
}

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;
