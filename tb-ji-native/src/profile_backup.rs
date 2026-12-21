//! 全量配置备份：设置、头像、气泡背景、自定义字体、台词、主题、内置动作设置
//! 以及导入动作视频和动作设置。
//!
//! 归档使用自描述的长度前缀二进制格式（无第三方依赖）：
//! `TBJIPROF\x01`、创建时间、设置 JSON、固定三个素材槽、导入动作列表，最后是
//! 之前所有字节的 CRC-32。恢复时先完整校验归档，再复用一致的动作并发布新条目，
//! 最后才原子替换设置文件；任何一步失败都不会改动现有设置。

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    config::{self, AvatarMode, Settings, MAX_ASSET_BYTES},
    font::Font,
    images,
    motion::{clip_options_path, ActionOptions, Catalog},
    video::{probe_action, publish_new},
};

type Outcome<T> = std::result::Result<T, String>;
type Failure = Box<dyn std::error::Error>;
type Internal<T> = std::result::Result<T, Failure>;

const MAGIC: &[u8] = b"TBJIPROF\x01";
const MAX_PROFILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const MAX_ACTIONS: usize = 256;
const MAX_RESTORE_ACTION_NUMBER: u32 = 10_000;
const MAX_NAME_BYTES: usize = 255 * 3;
const MAX_EXT_BYTES: usize = 16;
const MAX_OPTIONS_BYTES: usize = 64 * 1024;
const PREVIEW_CANVAS: u32 = 192;
const JOURNAL_NAME: &str = "restore.journal";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssetKind {
    Avatar,
    Background,
    Font,
}

impl AssetKind {
    const ALL: [Self; 3] = [Self::Avatar, Self::Background, Self::Font];

    fn label(self) -> &'static str {
        match self {
            Self::Avatar => "头像",
            Self::Background => "气泡背景",
            Self::Font => "气泡字体",
        }
    }
}

/// 恢复前给用户看的内容摘要。
#[derive(Clone, Debug)]
pub struct Summary {
    pub created_text: String,
    pub avatar: Option<String>,
    pub background: Option<String>,
    pub font: Option<String>,
    pub custom_lines: usize,
    pub press_lines: usize,
    pub builtin_actions: usize,
    pub imported_actions: Vec<String>,
    pub theme: String,
}

impl Summary {
    pub fn chinese(&self) -> String {
        let asset = |value: &Option<String>| match value {
            Some(name) => format!("已包含 {name}"),
            None => "未使用".into(),
        };
        let mut text = format!("备份时间：{}\n", self.created_text);
        text.push_str(&format!("头像：{}\n", asset(&self.avatar)));
        text.push_str(&format!("气泡背景：{}\n", asset(&self.background)));
        text.push_str(&format!("气泡字体：{}\n", asset(&self.font)));
        text.push_str(&format!(
            "台词：自定义 {} 条，按压 {} 条\n",
            self.custom_lines, self.press_lines
        ));
        text.push_str(&format!("主题：{}\n", self.theme));
        text.push_str(&format!("内置动作设置：{} 项\n", self.builtin_actions));
        if self.imported_actions.is_empty() {
            text.push_str("导入动作：无");
        } else {
            text.push_str(&format!(
                "导入动作（{}）：{}",
                self.imported_actions.len(),
                self.imported_actions.join("、")
            ));
        }
        text
    }
}

/// 已通过完整性检查、等待用户确认的恢复。
pub struct PreparedRestore {
    archive: PathBuf,
    checksum: u32,
    summary: Summary,
}

impl PreparedRestore {
    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// 重新读取并完整校验归档，然后发布所有条目并原子替换设置文件。
    /// 调用方应在成功后退出进程并重启，让角色、气泡和动作目录按新设置重新载入。
    pub fn apply(
        self,
        settings_path: &Path,
        asset_dir: &Path,
        action_dir: &Path,
        manifest: &Path,
    ) -> Outcome<Summary> {
        self.apply_inner(settings_path, asset_dir, action_dir, manifest)
            .map_err(|error| error.to_string())
    }

    fn apply_inner(
        self,
        settings_path: &Path,
        asset_dir: &Path,
        action_dir: &Path,
        manifest: &Path,
    ) -> Internal<Summary> {
        fs::create_dir_all(asset_dir)
            .map_err(|error| format!("{}：{error}", asset_dir.display()))?;
        fs::create_dir_all(action_dir)
            .map_err(|error| format!("{}：{error}", action_dir.display()))?;
        let mut staging = Staging::new(asset_dir)?;
        let archive = read_archive(&self.archive, Some(&staging.directory))?;
        if archive.checksum != self.checksum {
            return Err("备份文件在确认后已发生变化，请重新选择".into());
        }

        let settings_file = staging.directory.join("settings.json");
        let mut settings = Settings::read(&settings_file)
            .map_err(|error| format!("{}：{error}", settings_file.display()))?;

        for asset in &archive.assets {
            let path = asset.staged.as_ref().ok_or("内部错误：素材没有暂存文件")?;
            let result = match asset.kind {
                AssetKind::Avatar => images::Avatar::open(
                    path,
                    settings.avatar_import_mode == AvatarMode::Direct,
                    PREVIEW_CANVAS,
                )
                .map(|_| ())
                .map_err(|error| error.to_string()),
                AssetKind::Background => images::background(path)
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                AssetKind::Font => Font::load(path)
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
            };
            result.map_err(|error| {
                format!("{}「{}」无法使用：{error}", asset.kind.label(), asset.name)
            })?;
        }

        for action in &archive.actions {
            let path = action.staged.as_ref().ok_or("内部错误：动作没有暂存文件")?;
            probe_action(path)
                .map_err(|error| format!("动作「{}」无法使用：{error}", action.name))?;
        }

        let (mut plan, renames) = plan_actions(&archive.actions, action_dir)?;

        if !renames.is_empty() {
            for options in settings.builtin_actions.values_mut() {
                rewrite_next(&mut options.next, &renames);
            }
            rewrite_ids(&mut settings.action_library.favorites, &renames);
            rewrite_ids(&mut settings.action_library.recent, &renames);
            settings.play_history.rewrite_actions(&renames);
            settings.interaction_rules.rewrite_actions(&renames);
            for actions in [
                &mut settings.event_actions,
                &mut settings.ambient_actions,
                &mut settings.click_actions,
            ] {
                for id in actions.values_mut() {
                    rewrite_id(id, &renames);
                }
            }
        }

        let actions_stage = staging.directory.join("actions");
        fs::create_dir(&actions_stage)
            .map_err(|error| format!("{}：{error}", actions_stage.display()))?;
        for item in &mut plan {
            if let Some(staged) = item.staged.take() {
                let target = actions_stage.join(&item.final_name);
                fs::rename(&staged, &target)
                    .map_err(|error| format!("{}：{error}", target.display()))?;
                item.staged = Some(target);
            }
        }
        for item in &plan {
            let Some(staged) = &item.staged else {
                continue;
            };
            let Some(options) = &item.options else {
                continue;
            };
            let sidecar = clip_options_path(staged);
            let bytes = serde_json::to_vec(options)
                .map_err(|error| format!("动作设置无法写入：{error}"))?;
            write_new(&sidecar, &bytes)?;
        }

        let paths = plan
            .iter()
            .map(|item| item.staged.clone().unwrap_or_else(|| item.target.clone()))
            .collect::<Vec<_>>();
        let mut catalog =
            Catalog::load(manifest).map_err(|error| format!("读取内置动作清单失败：{error}"))?;
        catalog
            .load_builtin_options(&settings.builtin_actions)
            .map_err(|error| format!("内置动作设置无效：{error}"))?;
        catalog
            .validate_imports(paths)
            .map_err(|error| format!("导入动作设置无效：{error}"))?;

        let mut asset_paths = Vec::new();
        let result = (|| -> Internal<()> {
            for (slot, asset) in archive.assets.iter().enumerate() {
                let staged = asset.staged.as_ref().ok_or("内部错误：素材没有暂存文件")?;
                let target = asset_target(asset_dir, &asset.ext, slot)?;
                record_publication(&staging.directory, staged, &target)?;
                publish_new(staged, &target)
                    .map_err(|error| format!("{}：{error}", target.display()))?;
                asset_paths.push((asset.kind, target));
            }
            for item in &plan {
                let Some(staged) = &item.staged else {
                    continue;
                };
                let sidecar = clip_options_path(staged);
                let target_sidecar = clip_options_path(&item.target);
                if item.options.is_some() {
                    record_publication(&staging.directory, &sidecar, &target_sidecar)?;
                    publish_new(&sidecar, &target_sidecar)
                        .map_err(|error| format!("{}：{error}", target_sidecar.display()))?;
                }
                record_publication(&staging.directory, staged, &item.target)?;
                publish_new(staged, &item.target)
                    .map_err(|error| format!("{}：{error}", item.target.display()))?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            discard_failed_restore(&mut staging, settings_path);
            return Err(error);
        }

        settings.avatar_path = None;
        settings.speech_background_image = None;
        settings.speech_font_path = None;
        for (kind, path) in asset_paths {
            match kind {
                AssetKind::Avatar => settings.avatar_path = Some(path),
                AssetKind::Background => settings.speech_background_image = Some(path),
                AssetKind::Font => settings.speech_font_path = Some(path),
            }
        }
        // 专注会话是运行时状态，不随备份跨机/跨重启恢复；计时配置本身保留。
        settings.focus_session = crate::focus::Session::default();

        // The staging directory name is the transaction identity. Writing it into
        // the settings makes the commit point observable even when the restored
        // settings are otherwise identical to the previous file.
        settings.other.insert(
            config::PROFILE_RESTORE_MARKER.into(),
            serde_json::Value::String(staging.token()?),
        );
        if let Err(error) = config::replace_settings_file(settings_path, &settings) {
            discard_failed_restore(&mut staging, settings_path);
            return Err(format!("{}：{error}", settings_path.display()).into());
        }
        Ok(self.summary)
    }
}

/// 只读打开备份并生成中文摘要；不会写入任何文件。
pub fn inspect(archive: &Path) -> Outcome<PreparedRestore> {
    inspect_inner(archive).map_err(|error| error.to_string())
}

fn inspect_inner(archive: &Path) -> Internal<PreparedRestore> {
    let data = read_archive(archive, None)?;
    let summary = summarize(data.created, &data.settings, &data.assets, &data.actions);
    Ok(PreparedRestore {
        archive: archive.to_path_buf(),
        checksum: data.checksum,
        summary,
    })
}

/// 导出当前配置。素材或动作设置不可读时直接报错，避免生成缺内容的备份。
pub fn export(
    archive: &Path,
    settings: &Settings,
    asset_dir: &Path,
    action_dir: &Path,
) -> Outcome<Summary> {
    export_inner(archive, settings, asset_dir, action_dir).map_err(|error| error.to_string())
}

fn export_inner(
    archive: &Path,
    settings: &Settings,
    _asset_dir: &Path,
    action_dir: &Path,
) -> Internal<Summary> {
    let created = unix_now()?;
    let settings_bytes = {
        // The commit marker is local transaction state, not part of the profile.
        let mut exported = settings.clone();
        exported.other.remove(config::PROFILE_RESTORE_MARKER);
        serde_json::to_vec_pretty(&exported).map_err(|error| format!("设置无法序列化：{error}"))?
    };
    if settings_bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err("设置数据过大，无法生成备份".into());
    }

    let mut assets = Vec::new();
    for kind in AssetKind::ALL {
        let configured = match kind {
            AssetKind::Avatar => &settings.avatar_path,
            AssetKind::Background => &settings.speech_background_image,
            AssetKind::Font => &settings.speech_font_path,
        };
        if let Some(asset) = export_asset(kind, configured)? {
            assets.push(asset);
        }
    }
    let actions = collect_actions(action_dir)?;

    let summary_assets = assets
        .iter()
        .map(|asset| ArchiveAsset {
            kind: asset.kind,
            name: asset.name.clone(),
            ext: asset.ext.clone(),
            staged: None,
        })
        .collect::<Vec<_>>();
    let summary_actions = actions
        .iter()
        .map(|action| ArchiveAction {
            name: action.name.clone(),
            staged: None,
            options: action.options.clone(),
        })
        .collect::<Vec<_>>();
    let summary = summarize(created, settings, &summary_assets, &summary_actions);

    let temp = temporary_path(archive)?;
    if let Err(error) = write_export(&temp, created, &settings_bytes, &assets, &actions) {
        remove_quietly(&temp);
        return Err(error);
    }
    if let Err(error) = config::replace(archive, &temp, None) {
        remove_quietly(&temp);
        return Err(format!("{}：{error}", archive.display()).into());
    }
    Ok(summary)
}

struct ExportAsset {
    kind: AssetKind,
    name: String,
    ext: String,
    path: PathBuf,
    size: u64,
}

struct ExportAction {
    name: String,
    path: PathBuf,
    size: u64,
    options: Option<ActionOptions>,
    options_bytes: Vec<u8>,
}

fn export_asset(kind: AssetKind, path: &Option<PathBuf>) -> Internal<Option<ExportAsset>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path).map_err(|error| format!("{}：{error}", path.display()))?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_ASSET_BYTES {
        return Err(format!("{}：素材文件不可用", path.display()).into());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("{}：素材文件名无效", path.display()))?;
    check_display_name(&name)?;
    let ext = safe_extension(path.extension().and_then(|value| value.to_str()));
    Ok(Some(ExportAsset {
        kind,
        name,
        ext,
        path: path.clone(),
        size: metadata.len(),
    }))
}

fn collect_actions(directory: &Path) -> Internal<Vec<ExportAction>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}：{error}", directory.display()).into()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}：{error}", directory.display()))?;
        if !entry
            .file_type()
            .map_err(|error| format!("{}：{error}", entry.path().display()))?
            .is_file()
        {
            continue;
        }
        let path = entry.path();
        if path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("webm"))
        {
            paths.push(path);
        }
    }
    paths.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    if paths.len() > MAX_ACTIONS {
        return Err(format!("导入动作超过 {MAX_ACTIONS} 个，无法生成备份").into());
    }

    let mut names = HashSet::new();
    let mut actions = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| format!("{}：动作文件名不是有效 Unicode", path.display()))?
            .to_owned();
        check_action_name(&name, &mut names)?;
        let metadata =
            fs::metadata(&path).map_err(|error| format!("{}：{error}", path.display()))?;
        if metadata.len() == 0 || metadata.len() > MAX_ASSET_BYTES {
            return Err(format!("{}：动作视频不可用", path.display()).into());
        }
        probe_action(&path).map_err(|error| format!("{}：{error}", path.display()))?;
        let options_bytes = read_sidecar(&path)?;
        let options = match &options_bytes {
            Some(bytes) => Some(parse_options(bytes, &name)?),
            None => None,
        };
        actions.push(ExportAction {
            name,
            path,
            size: metadata.len(),
            options,
            options_bytes: options_bytes.unwrap_or_default(),
        });
    }
    Ok(actions)
}

/// Exact byte count of the archive `write_export` produces: magic, header,
/// settings JSON, each asset slot with its metadata, the action count, every
/// action header and payload, and the trailing CRC-32.
fn archive_size(settings_bytes: &[u8], assets: &[ExportAsset], actions: &[ExportAction]) -> u64 {
    let mut size = MAGIC.len() as u64 + 8 + 4 + 4 + 4 + settings_bytes.len() as u64;
    for kind in AssetKind::ALL {
        match assets.iter().find(|asset| asset.kind == kind) {
            None => size += 1,
            Some(asset) => {
                size += 1 + 2 + 1 + 8;
                size += asset.name.len() as u64 + asset.ext.len() as u64 + asset.size;
            }
        }
    }
    for action in actions {
        size += 2 + 8 + 4;
        size += action.name.len() as u64 + action.size + action.options_bytes.len() as u64;
    }
    size
}

fn ensure_archive_fits(size: u64) -> Internal<()> {
    if size > MAX_PROFILE_BYTES {
        return Err(format!("备份文件需要 {size} 字节，超过 {MAX_PROFILE_BYTES} 字节上限").into());
    }
    Ok(())
}

fn write_export(
    target: &Path,
    created: u64,
    settings_bytes: &[u8],
    assets: &[ExportAsset],
    actions: &[ExportAction],
) -> Internal<()> {
    ensure_archive_fits(archive_size(settings_bytes, assets, actions))?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| format!("{}：{error}", target.display()))?;
    let mut output = Checked::new(BufWriter::new(file));
    let write = |output: &mut Checked<BufWriter<File>>| -> Internal<()> {
        output.write_all(MAGIC)?;
        output.write_all(&created.to_le_bytes())?;
        output.write_all(&(settings_bytes.len() as u32).to_le_bytes())?;
        output.write_all(settings_bytes)?;

        for kind in AssetKind::ALL {
            let Some(asset) = assets.iter().find(|asset| asset.kind == kind) else {
                output.write_all(&[0])?;
                continue;
            };
            output.write_all(&[1])?;
            output.write_all(&(asset.name.len() as u16).to_le_bytes())?;
            output.write_all(&(asset.ext.len() as u8).to_le_bytes())?;
            output.write_all(&asset.size.to_le_bytes())?;
            output.write_all(asset.name.as_bytes())?;
            output.write_all(asset.ext.as_bytes())?;
            let mut source = File::open(&asset.path)
                .map_err(|error| format!("{}：{error}", asset.path.display()))?;
            copy_exact(&mut source, &mut *output, asset.size)?;
            if source
                .read(&mut [0])
                .map_err(|error| format!("{}：{error}", asset.path.display()))?
                != 0
            {
                return Err(format!("{}：导出期间文件大小发生变化", asset.path.display()).into());
            }
        }

        output.write_all(&(actions.len() as u32).to_le_bytes())?;
        for action in actions {
            output.write_all(&(action.name.len() as u16).to_le_bytes())?;
            output.write_all(&action.size.to_le_bytes())?;
            output.write_all(&(action.options_bytes.len() as u32).to_le_bytes())?;
            output.write_all(action.name.as_bytes())?;
            let mut source = File::open(&action.path)
                .map_err(|error| format!("{}：{error}", action.path.display()))?;
            copy_exact(&mut source, &mut *output, action.size)?;
            if source
                .read(&mut [0])
                .map_err(|error| format!("{}：{error}", action.path.display()))?
                != 0
            {
                return Err(format!("{}：导出期间文件大小发生变化", action.path.display()).into());
            }
            output.write_all(&action.options_bytes)?;
        }
        Ok(())
    };
    write(&mut output)?;
    let checksum = output.checksum();
    let mut writer = output.inner;
    writer
        .write_all(&checksum.to_le_bytes())
        .map_err(|error| format!("{}：{error}", target.display()))?;
    writer
        .flush()
        .map_err(|error| format!("{}：{error}", target.display()))?;
    writer
        .get_ref()
        .sync_all()
        .map_err(|error| format!("{}：{error}", target.display()))?;
    Ok(())
}

struct Archive {
    created: u64,
    settings: Settings,
    assets: Vec<ArchiveAsset>,
    actions: Vec<ArchiveAction>,
    checksum: u32,
}

struct ArchiveAsset {
    kind: AssetKind,
    name: String,
    ext: String,
    staged: Option<PathBuf>,
}

struct ArchiveAction {
    name: String,
    staged: Option<PathBuf>,
    options: Option<ActionOptions>,
}

fn read_archive(path: &Path, staging: Option<&Path>) -> Internal<Archive> {
    read_archive_at(path, staging)
        .map_err(|error| -> Failure { format!("{}：{error}", path.display()).into() })
}

fn read_archive_at(path: &Path, staging: Option<&Path>) -> Internal<Archive> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_PROFILE_BYTES {
        return Err("备份文件过大或不可用".into());
    }
    let mut input = Checked::new(BufReader::new(file));
    if read_array::<{ MAGIC.len() }>(&mut input)? != MAGIC {
        return Err("备份格式或版本不受支持".into());
    }
    let created = u64::from_le_bytes(read_array(&mut input)?);
    let settings_len = u32::from_le_bytes(read_array(&mut input)?) as u64;
    if !(1..=MAX_SETTINGS_BYTES).contains(&settings_len) {
        return Err("设置数据长度无效".into());
    }
    let mut settings_bytes = vec![0; settings_len as usize];
    input.read_exact(&mut settings_bytes)?;
    let settings: Settings = serde_json::from_slice(&settings_bytes)
        .map_err(|error| format!("设置数据无法解析：{error}"))?;
    if let Some(directory) = staging {
        let settings_file = directory.join("settings.json");
        write_new(&settings_file, &settings_bytes)?;
    }

    let mut assets = Vec::new();
    for (slot, kind) in AssetKind::ALL.into_iter().enumerate() {
        let present = read_array::<1>(&mut input)?;
        match present[0] {
            0 => continue,
            1 => {}
            _ => return Err("素材标记无效".into()),
        }
        let name_len = u16::from_le_bytes(read_array(&mut input)?) as usize;
        let ext_len = u8::from_le_bytes(read_array(&mut input)?) as usize;
        let size = u64::from_le_bytes(read_array(&mut input)?);
        if !(1..=MAX_NAME_BYTES).contains(&name_len)
            || ext_len > MAX_EXT_BYTES
            || !(1..=MAX_ASSET_BYTES).contains(&size)
        {
            return Err("素材数据长度无效".into());
        }
        let mut name_bytes = vec![0; name_len];
        input.read_exact(&mut name_bytes)?;
        let name = String::from_utf8(name_bytes)
            .map_err(|_| format!("{}：文件名不是有效 Unicode", kind.label()))?;
        check_display_name(&name)?;
        let mut ext_bytes = vec![0; ext_len];
        input.read_exact(&mut ext_bytes)?;
        let ext =
            String::from_utf8(ext_bytes).map_err(|_| format!("{}：扩展名无效", kind.label()))?;
        validate_extension(&ext)?;

        let staged = match staging {
            Some(directory) => {
                let target = directory.join(format!("asset-{slot}.bin"));
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                let mut data = input.by_ref().take(size);
                copy_exact(&mut data, &mut output, size)?;
                output.sync_all()?;
                Some(target)
            }
            None => {
                let mut sink = io::sink();
                copy_exact(&mut input.by_ref().take(size), &mut sink, size)?;
                None
            }
        };
        assets.push(ArchiveAsset {
            kind,
            name,
            ext,
            staged,
        });
    }

    let count = u32::from_le_bytes(read_array(&mut input)?) as usize;
    if count > MAX_ACTIONS {
        return Err(format!("导入动作超过 {MAX_ACTIONS} 个").into());
    }
    let mut names = HashSet::new();
    let mut actions = Vec::with_capacity(count);
    for index in 0..count {
        let name_len = u16::from_le_bytes(read_array(&mut input)?) as usize;
        let video_len = u64::from_le_bytes(read_array(&mut input)?);
        let options_len = u32::from_le_bytes(read_array(&mut input)?) as usize;
        if !(1..=MAX_NAME_BYTES).contains(&name_len)
            || !(1..=MAX_ASSET_BYTES).contains(&video_len)
            || options_len > MAX_OPTIONS_BYTES
        {
            return Err("动作条目的数据长度无效".into());
        }
        let mut name_bytes = vec![0; name_len];
        input.read_exact(&mut name_bytes)?;
        let name =
            String::from_utf8(name_bytes).map_err(|_| "动作文件名不是有效 Unicode".to_string())?;
        check_action_name(&name, &mut names)?;

        let staged = match staging {
            Some(directory) => {
                let target = directory.join(format!("clip-{index:03}.webm"));
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                let mut data = input.by_ref().take(video_len);
                copy_exact(&mut data, &mut output, video_len)?;
                output.sync_all()?;
                Some(target)
            }
            None => {
                let mut sink = io::sink();
                copy_exact(&mut input.by_ref().take(video_len), &mut sink, video_len)?;
                None
            }
        };
        let mut options_bytes = vec![0; options_len];
        input.read_exact(&mut options_bytes)?;
        let options = if options_bytes.is_empty() {
            None
        } else {
            Some(parse_options(&options_bytes, &name)?)
        };
        actions.push(ArchiveAction {
            name,
            staged,
            options,
        });
    }

    let checksum = input.checksum();
    if u32::from_le_bytes(read_array(&mut input.inner)?) != checksum {
        return Err("备份校验失败".into());
    }
    if input.inner.read(&mut [0])? != 0 {
        return Err("备份包含多余数据".into());
    }
    Ok(Archive {
        created,
        settings,
        assets,
        actions,
        checksum,
    })
}

fn summarize(
    created: u64,
    settings: &Settings,
    assets: &[ArchiveAsset],
    actions: &[ArchiveAction],
) -> Summary {
    let find = |kind: AssetKind| {
        assets
            .iter()
            .find(|asset| asset.kind == kind)
            .map(|asset| asset.name.clone())
    };
    let imported = actions
        .iter()
        .map(|action| {
            action
                .options
                .as_ref()
                .and_then(|options| options.label.as_deref())
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| stem(&action.name).to_owned())
        })
        .collect();
    Summary {
        created_text: timestamp_text(created),
        avatar: find(AssetKind::Avatar),
        background: find(AssetKind::Background),
        font: find(AssetKind::Font),
        custom_lines: settings.custom_lines.len(),
        press_lines: settings.press_squash_lines.len(),
        builtin_actions: settings.builtin_actions.len(),
        imported_actions: imported,
        theme: format!(
            "气泡底色 {}，文字 {}，{}外观",
            settings.speech_background,
            settings.speech_text_color,
            if settings.settings_studio {
                "工作室"
            } else {
                "默认"
            }
        ),
    }
}

struct ActionPlan {
    staged: Option<PathBuf>,
    target: PathBuf,
    options: Option<ActionOptions>,
    final_name: String,
}

fn plan_actions(
    actions: &[ArchiveAction],
    directory: &Path,
) -> Internal<(Vec<ActionPlan>, BTreeMap<String, String>)> {
    let numbered = numbered_action_names(directory)?;
    let mut unresolved: HashSet<_> = actions.iter().map(|action| stem(&action.name)).collect();
    let mut reserved: HashSet<_> = actions
        .iter()
        .map(|action| action.name.to_uppercase())
        .collect();
    let mut plans: Vec<Option<ActionPlan>> = (0..actions.len()).map(|_| None).collect();
    let mut renames = BTreeMap::new();
    while !unresolved.is_empty() {
        let before = unresolved.len();
        for (action, plan) in actions.iter().zip(&mut plans) {
            if plan.is_some() {
                continue;
            }
            let next = action
                .options
                .as_ref()
                .and_then(|options| options.next.as_deref())
                .and_then(|id| id.strip_prefix("imported:"));
            if next.is_some_and(|next| unresolved.contains(next)) {
                continue;
            }

            // Resolve the successor first so the comparison also accounts for its restored ID.
            let mut options = action.options.clone();
            if let Some(options) = &mut options {
                rewrite_next(&mut options.next, &renames);
            }
            let staged = action.staged.as_ref().expect("restore stages every action");
            let (name, target, reuse) = restore_action_name(
                directory,
                &action.name,
                &mut reserved,
                &numbered,
                staged,
                options.as_ref(),
            )?;
            let original = stem(&action.name);
            if original != stem(&name) {
                renames.insert(original.to_owned(), stem(&name).to_owned());
            }
            unresolved.remove(original);
            *plan = Some(ActionPlan {
                staged: (!reuse).then(|| staged.clone()),
                target,
                options,
                final_name: name,
            });
        }
        if unresolved.len() == before {
            return Err("备份动作的后续动作形成循环".into());
        }
    }
    Ok((plans.into_iter().map(Option::unwrap).collect(), renames))
}

fn restore_action_name(
    directory: &Path,
    name: &str,
    reserved: &mut HashSet<String>,
    numbered: &BTreeMap<u32, HashSet<String>>,
    staged: &Path,
    options: Option<&ActionOptions>,
) -> Internal<(String, PathBuf, bool)> {
    let (stem, extension) = name.rsplit_once('.').expect("validated action filename");
    let matches = |target: &Path| {
        action_matches(staged, options, target)
            .map_err(|error| format!("{}：{error}", target.display()))
    };
    let original = directory.join(name);
    if matches(&original)? {
        return Ok((name.to_owned(), original, true));
    }

    // A previous restore may have left a matching numbered copy beyond a gap.
    for (&number, names) in numbered {
        let candidate = formatted_name(stem, number, extension);
        let key = candidate.to_uppercase();
        if names.contains(&key) && !reserved.contains(&key) {
            let target = directory.join(&candidate);
            if matches(&target)? {
                reserved.insert(key);
                return Ok((candidate, target, true));
            }
        }
    }

    for number in 1..=MAX_RESTORE_ACTION_NUMBER {
        let candidate = if number == 1 {
            name.to_owned()
        } else {
            let candidate = formatted_name(stem, number, extension);
            if reserved.contains(&candidate.to_uppercase()) {
                continue;
            }
            check_action_name(&candidate, &mut HashSet::new())?;
            candidate
        };
        let target = directory.join(&candidate);
        if !path_exists(&target) && !path_exists(&clip_options_path(&target)) {
            reserved.insert(candidate.to_uppercase());
            return Ok((candidate, target, false));
        }
    }
    Err(format!("无法为动作「{name}」生成新的文件名").into())
}

fn numbered_action_names(directory: &Path) -> Internal<BTreeMap<u32, HashSet<String>>> {
    let mut numbered = BTreeMap::<u32, HashSet<String>>::new();
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}：{error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}：{error}", directory.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some((stem, extension)) = name.rsplit_once('.') else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("webm") {
            continue;
        }
        if let Some((_, suffix)) = stem.rsplit_once('-') {
            if let Ok(number @ 2..=MAX_RESTORE_ACTION_NUMBER) = suffix.parse::<u32>() {
                numbered
                    .entry(number)
                    .or_default()
                    .insert(name.to_uppercase());
            }
        }
    }
    Ok(numbered)
}

fn formatted_name(stem: &str, attempt: u32, extension: &str) -> String {
    let suffix = format!("-{attempt}");
    let fixed = suffix.encode_utf16().count() + 1 + extension.encode_utf16().count();
    let budget = 255usize.saturating_sub(fixed);
    let mut prefix = String::new();
    let mut used = 0usize;
    for character in stem.chars() {
        let width = character.len_utf16();
        if used + width > budget {
            break;
        }
        prefix.push(character);
        used += width;
    }
    if prefix.trim().is_empty() {
        prefix = "action".into();
    }
    format!("{prefix}{suffix}.{extension}")
}

fn action_matches(
    staged_video: &Path,
    options: Option<&ActionOptions>,
    target: &Path,
) -> io::Result<bool> {
    let sidecar = clip_options_path(target);
    let matches = match fs::symlink_metadata(&sidecar) {
        Ok(metadata) => match options {
            Some(expected) if metadata.is_file() && metadata.len() <= MAX_OPTIONS_BYTES as u64 => {
                let mut data = Vec::with_capacity(metadata.len() as usize);
                File::open(sidecar)?
                    .take(MAX_OPTIONS_BYTES as u64 + 1)
                    .read_to_end(&mut data)?;
                data.len() <= MAX_OPTIONS_BYTES
                    && serde_json::from_slice::<ActionOptions>(&data).is_ok_and(|a| &a == expected)
            }
            _ => false,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => options.is_none(),
        Err(error) => return Err(error),
    };
    if matches {
        same_regular_file(staged_video, target)
    } else {
        Ok(false)
    }
}

pub(super) fn same_regular_file(source: &Path, target: &Path) -> io::Result<bool> {
    let target_metadata = match fs::symlink_metadata(target) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let source_metadata = fs::metadata(source)?;
    if !source_metadata.is_file() || source_metadata.len() != target_metadata.len() {
        return Ok(false);
    }
    let mut left = BufReader::new(File::open(source)?);
    let mut right = BufReader::new(File::open(target)?);
    let mut expected = [0u8; 64 * 1024];
    let mut actual = [0u8; 64 * 1024];
    loop {
        let count = left.read(&mut expected)?;
        if count == 0 {
            return Ok(right.read(&mut actual)? == 0);
        }
        match right.read_exact(&mut actual[..count]) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(error),
        }
        if expected[..count] != actual[..count] {
            return Ok(false);
        }
    }
}

fn rewrite_next(next: &mut Option<String>, renames: &BTreeMap<String, String>) {
    let Some(id) = next else {
        return;
    };
    rewrite_id(id, renames);
}

fn rewrite_id(id: &mut String, renames: &BTreeMap<String, String>) {
    let Some(stem) = id.strip_prefix("imported:") else {
        return;
    };
    if let Some(replacement) = renames.get(stem) {
        *id = format!("imported:{replacement}");
    }
}

fn rewrite_ids(ids: &mut Vec<String>, renames: &BTreeMap<String, String>) {
    for id in ids.iter_mut() {
        rewrite_id(id, renames);
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
}

fn read_sidecar(clip: &Path) -> Internal<Option<Vec<u8>>> {
    let path = clip_options_path(clip);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}：{error}", path.display()).into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_OPTIONS_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}：{error}", path.display()))?;
    if bytes.len() > MAX_OPTIONS_BYTES {
        return Err(format!("{}：动作设置文件过大", path.display()).into());
    }
    Ok(Some(bytes))
}

fn parse_options(bytes: &[u8], name: &str) -> Internal<ActionOptions> {
    let options: ActionOptions = serde_json::from_slice(bytes)
        .map_err(|error| format!("动作「{name}」的设置无效：{error}"))?;
    options
        .validate()
        .map_err(|error| format!("动作「{name}」的设置无效：{error}"))?;
    Ok(options)
}

fn check_display_name(name: &str) -> Internal<()> {
    if name
        .chars()
        .any(|character| character < ' ' || character == '\u{7f}')
    {
        return Err(format!("文件名包含不可显示字符：{name:?}").into());
    }
    Ok(())
}

fn validate_extension(ext: &str) -> Internal<()> {
    if ext.len() > MAX_EXT_BYTES || !ext.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(format!("素材扩展名无效：{ext:?}").into());
    }
    Ok(())
}

fn safe_extension(extension: Option<&str>) -> String {
    let Some(extension) = extension else {
        return "bin".into();
    };
    let extension = extension.to_ascii_lowercase();
    if extension.is_empty() || validate_extension(&extension).is_err() {
        "bin".into()
    } else {
        extension
    }
}

fn check_action_name(name: &str, names: &mut HashSet<String>) -> Internal<()> {
    let invalid = || format!("无效的动作文件名：{name:?}");
    let (stem, extension) = name.rsplit_once('.').ok_or_else(invalid)?;
    if stem.trim().is_empty()
        || name.encode_utf16().count() > 255
        || !extension.eq_ignore_ascii_case("webm")
        || name
            .chars()
            .any(|character| character <= '\u{1f}' || "/\\:<>\"|?*".contains(character))
    {
        return Err(invalid().into());
    }
    let device = stem
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(number.as_bytes(), [b'1'..=b'9']) || matches!(number, "¹" | "²" | "³")
        })
    {
        return Err(invalid().into());
    }
    if !names.insert(name.to_uppercase()) {
        return Err(format!("备份包含同名动作：{name}").into());
    }
    Ok(())
}

fn stem(name: &str) -> &str {
    Path::new(name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(name)
}

fn asset_target(directory: &Path, extension: &str, slot: usize) -> Internal<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let extension = safe_extension(Some(extension));
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("系统时间无效：{error}"))?
        .as_nanos();
    for _ in 0..64 {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("asset-{time}-{sequence}-{slot}.{extension}"));
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(format!("{}：{error}", path.display()).into()),
            Ok(_) => continue,
        }
    }
    Err("无法生成新的素材文件名".into())
}

fn temporary_path(target: &Path) -> Internal<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .ok_or_else(|| format!("{}：备份路径需要文件名", target.display()))?;
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("系统时间无效：{error}"))?
        .as_nanos();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut name = name.to_os_string();
    name.push(format!(".{}-{time}-{sequence}.tmp", std::process::id()));
    Ok(parent.join(name))
}

fn write_new(path: &Path, bytes: &[u8]) -> Internal<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}：{error}", path.display()))?;
    file.write_all(bytes)
        .map_err(|error| format!("{}：{error}", path.display()))?;
    file.sync_all()
        .map_err(|error| format!("{}：{error}", path.display()).into())
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn unix_now() -> Internal<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|error| format!("系统时间无效：{error}").into())
}

fn timestamp_text(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let seconds = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        seconds / 3_600,
        (seconds % 3_600) / 60,
        seconds % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = (if days >= 0 { days } else { days - 146_096 }) / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (
        year + if month <= 2 { 1 } else { 0 },
        month as u32,
        day as u32,
    )
}

fn remove_quietly(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        if error.kind() != io::ErrorKind::NotFound {
            eprintln!("{}：回滚失败：{error}", path.display());
        }
    }
}

/// One file an interrupted restore moved into the library. The staged source is
/// written down with the target before the move: while the source still exists
/// the move never happened, so anything already at the target belongs to someone
/// else and is preserved.
#[derive(serde::Serialize, serde::Deserialize)]
struct Publication {
    staged: PathBuf,
    target: PathBuf,
}

fn journal_path(directory: &Path) -> PathBuf {
    directory.join(JOURNAL_NAME)
}

/// Journals a publication before `publish_new` renames the staged file. The
/// record is durable first: the startup rollback removes exactly the targets
/// whose staged source the restore already moved away.
pub(super) fn record_publication(directory: &Path, staged: &Path, target: &Path) -> Internal<()> {
    let entry = Publication {
        staged: staged.to_path_buf(),
        target: target.to_path_buf(),
    };
    let mut line = serde_json::to_vec(&entry)?;
    line.push(b'\n');
    let journal = journal_path(directory);
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .append(true)
        .open(&journal)
        .map_err(|error| format!("{}：{error}", journal.display()))?;
    file.write_all(&line)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}：{error}", journal.display()))?;
    Ok(())
}

/// Rolls back a transaction that failed after publication started, reusing the
/// startup recovery rules. If any published file cannot be removed, the journal
/// and staging directory stay for the next startup to retry.
fn discard_failed_restore(staging: &mut Staging, settings_path: &Path) {
    if let Err(error) = recover_staging(&staging.directory, settings_path) {
        eprintln!(
            "{}：无法回滚已发布文件：{error}",
            staging.directory.display()
        );
        staging.keep();
    }
}

/// Resolves one crashed restore staging directory. A settings commit marker
/// naming this directory proves the publish loop finished, so its files stay.
/// Otherwise the journaled publications are removed; files that already existed,
/// files whose staged source is still present, and everything outside the
/// journal are untouched. The journal is deleted only after that decision
/// succeeds, so a later partial directory cleanup cannot be mistaken for a
/// publication.
pub(super) fn recover_staging(directory: &Path, settings_path: &Path) -> Outcome<bool> {
    recover_staging_inner(directory, settings_path).map_err(|error| error.to_string())
}

fn recover_staging_inner(directory: &Path, settings_path: &Path) -> Internal<bool> {
    let journal = journal_path(directory);
    let bytes = match fs::read(&journal) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}：{error}", journal.display()).into()),
    };
    let Some(token) = directory.file_name().and_then(|name| name.to_str()) else {
        return Err(format!("{}：恢复暂存目录名无效", directory.display()).into());
    };
    if config::profile_restore_marker(settings_path)?.as_deref() == Some(token) {
        discard_journal(&journal)?;
        return Ok(true);
    }

    let staging = fs::symlink_metadata(directory)
        .map_err(|error| format!("{}：{error}", directory.display()))?;
    if !plain_directory(&staging) {
        return Err(format!("{}：恢复暂存目录不是普通目录", directory.display()).into());
    }
    let asset_dir = directory
        .parent()
        .ok_or_else(|| format!("{}：恢复暂存目录缺少素材目录", directory.display()))?;
    let action_dir = config::sibling(settings_path, ".actions");
    let mut roots = Vec::new();
    for (root, assets) in [(asset_dir, true), (action_dir.as_path(), false)] {
        match fs::symlink_metadata(root) {
            Ok(metadata) if plain_directory(&metadata) => roots.push((root, assets)),
            Ok(_) => {
                return Err(format!(
                    "{}：素材目录或动作目录是重解析点或非普通目录，跳过回滚",
                    root.display()
                )
                .into())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}：{error}", root.display()).into()),
        }
    }

    let actions_stage = directory.join("actions");
    let entries = read_publications(&journal, &bytes)?;
    let mut owned = Vec::new();
    for entry in entries {
        let staged_parent = entry.staged.parent();
        if staged_parent != Some(directory) && staged_parent != Some(actions_stage.as_path()) {
            return Err(format!(
                "恢复日志 {} 指向暂存目录外的源：{}",
                journal.display(),
                entry.staged.display()
            )
            .into());
        }
        let belongs = roots.iter().any(|(root, assets)| {
            entry.target.parent() == Some(*root)
                && if *assets {
                    restored_asset_name(&entry.target)
                } else {
                    imported_action_name(&entry.target)
                }
        });
        if !belongs {
            return Err(format!(
                "恢复日志 {} 指向素材目录或动作目录之外的普通文件：{}",
                journal.display(),
                entry.target.display()
            )
            .into());
        }
        match fs::symlink_metadata(&entry.staged) {
            // The staged file is still there, so the move never happened and
            // anything already at the target was created by someone else.
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}：{error}", entry.staged.display()).into()),
        }
        owned.push(entry.target);
    }
    for target in owned {
        remove_publication(&target)?;
    }
    discard_journal(&journal)?;
    Ok(false)
}

/// Drops the journal before the staging directory is removed. If this fails the
/// caller keeps the whole directory, so no staged source can disappear while the
/// journal still claims it may have been published.
fn discard_journal(journal: &Path) -> Internal<()> {
    match fs::remove_file(journal) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{}：{error}", journal.display()).into()),
    }
}

fn read_publications(journal: &Path, bytes: &[u8]) -> Internal<Vec<Publication>> {
    let lines = bytes.split(|&byte| byte == b'\n').collect::<Vec<&[u8]>>();
    let mut entries = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(entry) => entries.push(entry),
            Err(error) if lines[index + 1..].iter().all(|line| line.is_empty()) => {
                // A torn final write never reached `publish_new`.
                eprintln!("恢复日志 {} 末尾记录不完整：{error}", journal.display());
                break;
            }
            Err(error) => {
                return Err(format!("恢复日志 {} 无法解析：{error}", journal.display()).into())
            }
        }
    }
    Ok(entries)
}

/// Mirrors `asset_target`: `asset-<nanos>-<counter>-<slot>.<ext>` with the slot
/// below the three asset slots and the archive extension rule.
fn restored_asset_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let Some(tail) = stem.strip_prefix("asset-") else {
        return false;
    };
    let mut parts = tail.split('-');
    let (Some(time), Some(counter), Some(slot), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    numeric(time)
        && numeric(counter)
        && matches!(slot, "0" | "1" | "2")
        && !extension.is_empty()
        && extension.len() <= MAX_EXT_BYTES
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The action library publishes `<name>.webm` clips and `<name>.webm.json`
/// sidecars only, so the rollback never addresses other directory entries.
fn imported_action_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let video = name.strip_suffix(".json").unwrap_or(name);
    video.len() > ".webm".len() && video.to_ascii_lowercase().ends_with(".webm")
}

fn numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn plain_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn remove_publication(path: &Path) -> Internal<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.is_file()
                && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 =>
        {
            fs::remove_file(path).map_err(|error| format!("{}：{error}", path.display()))?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}：{error}", path.display()).into()),
    }
    Ok(())
}

struct Staging {
    directory: PathBuf,
    /// Set when an ordinary failure could not remove every published file. The
    /// journal then stays in place for the next startup to finish the rollback.
    retain: bool,
}

impl Staging {
    fn new(parent: &Path) -> Internal<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("系统时间无效：{error}"))?
            .as_nanos();
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let directory = parent.join(format!(
            ".profile-backup-{}-{time}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&directory).map_err(|error| format!("{}：{error}", directory.display()))?;
        Ok(Self {
            directory,
            retain: false,
        })
    }

    /// The staging directory name doubles as the transaction id that a
    /// committed settings file records.
    fn token(&self) -> Internal<String> {
        self.directory
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("{}：恢复暂存目录名无效", self.directory.display()).into())
    }

    /// Keeps the staging directory and its journal after a failed rollback, so
    /// the next startup can retry instead of leaking published files.
    fn keep(&mut self) {
        self.retain = true;
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.retain {
            return;
        }
        if let Err(error) = fs::remove_dir_all(&self.directory) {
            eprintln!("{}：无法清理临时目录：{error}", self.directory.display());
        }
    }
}

fn read_array<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn copy_exact(input: &mut impl Read, output: &mut impl Write, size: u64) -> io::Result<()> {
    if io::copy(&mut input.take(size), output)? != size {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "备份数据不完整",
        ));
    }
    Ok(())
}

struct Checked<T> {
    inner: T,
    crc: u32,
}

impl<T> Checked<T> {
    fn new(inner: T) -> Self {
        Self { inner, crc: !0 }
    }

    fn checksum(&self) -> u32 {
        !self.crc
    }

    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.crc = (self.crc >> 8) ^ CRC_TABLE[((self.crc as u8) ^ byte) as usize];
        }
    }
}

impl<T: Read> Read for Checked<T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(bytes)?;
        self.update(&bytes[..count]);
        Ok(count)
    }
}

impl<T: Write> Write for Checked<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(bytes)?;
        self.update(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 * (crc & 1));
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

#[cfg(test)]
mod tests {
    use std::{env, time::SystemTime, time::UNIX_EPOCH};

    use image::{Rgba, RgbaImage};

    use super::*;
    use crate::config::Store;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = env::temp_dir().join(format!(
                "tb-ji-profile-{}-{name}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn manifest() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json")
    }

    fn idle() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/idle.webm")
    }

    fn write_png(path: &Path) {
        let mut image = RgbaImage::new(64, 64);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = if (16..48).contains(&x) && (16..48).contains(&y) {
                Rgba([200, 50, 60, 255])
            } else {
                Rgba([0, 0, 0, 0])
            };
        }
        image.save(path).unwrap();
    }

    /// 一个包含两个导入动作、两种素材和一项内置动作覆盖的配置。
    fn profile(temp: &Temp, root: &str) -> (Store, PathBuf) {
        let settings_path = temp.0.join(root).join("settings.json");
        let mut store = Store::open(settings_path.clone(), None).unwrap();
        let source = temp.0.join(root).join("source");
        fs::create_dir_all(&source).unwrap();
        write_png(&source.join("头像.png"));
        write_png(&source.join("背景.png"));

        let action_dir = store.action_dir();
        fs::create_dir_all(&action_dir).unwrap();
        for name in ["Dance.webm", "Rest.webm"] {
            fs::copy(idle(), action_dir.join(name)).unwrap();
        }
        fs::write(
            clip_options_path(&action_dir.join("Dance.webm")),
            r#"{"label":"跳舞","next":"imported:Rest"}"#.as_bytes(),
        )
        .unwrap();
        fs::write(
            clip_options_path(&action_dir.join("Rest.webm")),
            r#"{"label":"休息"}"#.as_bytes(),
        )
        .unwrap();

        store.settings.avatar_import_mode = AvatarMode::Direct;
        store.settings.avatar_path = Some(source.join("头像.png"));
        store.settings.speech_background_image = Some(source.join("背景.png"));
        store.settings.custom_lines = vec!["你好".into(), "在吗".into()];
        store.settings.press_squash_lines = vec!["别戳".into()];
        store.settings.speech_background = "#123456".into();
        store.settings.speech_text_color = "#abcdef".into();
        store.settings.settings_studio = true;
        store.settings.action_library.favorites = vec!["wave".into(), "imported:Dance".into()];
        store.settings.action_library.recent =
            vec!["imported:Rest".into(), "imported:Dance".into()];
        store.settings.event_actions = BTreeMap::from([
            ("greet".into(), "imported:Dance".into()),
            ("wave".into(), "wave".into()),
        ]);
        store.settings.ambient_actions = BTreeMap::from([("idle".into(), "imported:Rest".into())]);
        store.settings.click_actions = BTreeMap::from([("你好".into(), "imported:Dance".into())]);
        store.settings.builtin_actions.insert(
            "wave".into(),
            ActionOptions {
                label: Some("自定义挥手".into()),
                next: Some("imported:Dance".into()),
                ..ActionOptions::default()
            },
        );
        store.dirty = true;
        store.save().unwrap();
        (store, settings_path)
    }

    #[test]
    fn profile_round_trip_restores_settings_assets_and_actions() {
        let temp = Temp::new("round-trip");
        let (mut store, _) = profile(&temp, "source");
        store.settings.reminders.custom_enabled = true;
        store.settings.reminders.custom_text = "带伞".into();
        store.settings.reminders.custom_time = "17:35".into();
        store.settings.reminders.paused = true;
        store.settings.play_history.record(
            "imported:Dance",
            crate::play_history::Reason::Click,
            100,
        );
        let backup = temp.0.join("backup.tbjprofile");
        let exported = export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();
        assert_eq!(exported.avatar.as_deref(), Some("头像.png"));
        assert_eq!(exported.background.as_deref(), Some("背景.png"));
        assert_eq!(exported.custom_lines, 2);
        assert_eq!(exported.press_lines, 1);
        assert_eq!(exported.builtin_actions, 1);
        assert_eq!(
            exported.imported_actions,
            ["跳舞".to_string(), "休息".to_string()]
        );
        assert!(exported.chinese().contains("台词：自定义 2 条，按压 1 条"));

        let inspected = inspect(&backup).unwrap();
        assert_eq!(inspected.summary().imported_actions.len(), 2);

        let target_path = temp.0.join("target").join("settings.json");
        let target = Store::open(target_path.clone(), None).unwrap();
        let applied = inspect(&backup)
            .unwrap()
            .apply(
                &target_path,
                &target.asset_dir(),
                &target.action_dir(),
                &manifest(),
            )
            .unwrap();
        assert_eq!(applied.custom_lines, 2);

        let restored = Settings::read(&target_path).unwrap();
        assert_eq!(
            restored.custom_lines,
            ["你好".to_string(), "在吗".to_string()]
        );
        assert_eq!(restored.press_squash_lines, ["别戳".to_string()]);
        assert!(restored.reminders.custom_enabled && restored.reminders.paused);
        assert_eq!(restored.reminders.custom_text, "带伞");
        assert_eq!(restored.reminders.custom_time, "17:35");
        assert_eq!(
            serde_json::to_value(&restored.play_history).unwrap(),
            serde_json::to_value(&store.settings.play_history).unwrap()
        );
        assert_eq!(restored.speech_background, "#123456");
        assert_eq!(restored.speech_text_color, "#abcdef");
        assert!(restored.settings_studio);
        assert_eq!(restored.avatar_import_mode, AvatarMode::Direct);
        assert_eq!(restored.focus_session, crate::focus::Session::default());
        let avatar = restored.avatar_path.unwrap();
        let background = restored.speech_background_image.unwrap();
        assert!(avatar.is_file());
        assert!(background.is_file());
        assert!(avatar.starts_with(target.asset_dir()));
        assert!(background.starts_with(target.asset_dir()));
        assert_eq!(
            restored.builtin_actions["wave"].label.as_deref(),
            Some("自定义挥手")
        );
        assert_eq!(
            restored.builtin_actions["wave"].next.as_deref(),
            Some("imported:Dance")
        );
        assert_eq!(
            restored.action_library.favorites,
            ["wave".to_string(), "imported:Dance".to_string()]
        );
        assert_eq!(
            restored.action_library.recent,
            ["imported:Rest".to_string(), "imported:Dance".to_string()]
        );

        let action_dir = target.action_dir();
        for name in ["Dance.webm", "Rest.webm"] {
            assert!(action_dir.join(name).is_file());
        }
        let options: ActionOptions = serde_json::from_slice(
            &fs::read(clip_options_path(&action_dir.join("Dance.webm"))).unwrap(),
        )
        .unwrap();
        assert_eq!(options.label.as_deref(), Some("跳舞"));
        assert_eq!(options.next.as_deref(), Some("imported:Rest"));
        let mut catalog = Catalog::load(&manifest()).unwrap();
        catalog.load_imported(&action_dir).unwrap();
        assert!(catalog
            .actions
            .iter()
            .any(|action| action.id == "imported:Dance"));
        assert!(catalog
            .actions
            .iter()
            .any(|action| action.id == "imported:Rest"));
    }

    #[test]
    fn conflicting_action_names_are_renamed_and_references_follow() {
        let temp = Temp::new("rename");
        let (store, _) = profile(&temp, "source");
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();

        let target_path = temp.0.join("target").join("settings.json");
        let target = Store::open(target_path.clone(), None).unwrap();
        fs::create_dir_all(target.action_dir()).unwrap();
        let existing = target.action_dir().join("Dance.webm");
        fs::copy(idle(), &existing).unwrap();
        let existing_options = clip_options_path(&existing);
        let original_options =
            fs::read(clip_options_path(&store.action_dir().join("Dance.webm"))).unwrap();
        fs::write(&existing_options, &original_options).unwrap();
        let existing_tail = target.action_dir().join("Rest.webm");
        let other_video = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/wave.webm");
        fs::copy(&other_video, &existing_tail).unwrap();
        let occupied_number = target.action_dir().join("Rest-2.webm");
        fs::copy(&other_video, &occupied_number).unwrap();

        let restore = || {
            inspect(&backup)
                .unwrap()
                .apply(
                    &target_path,
                    &target.asset_dir(),
                    &target.action_dir(),
                    &manifest(),
                )
                .unwrap();
        };
        restore();
        restore();

        assert_eq!(fs::read(&existing_options).unwrap(), original_options);
        assert_eq!(
            fs::read(&existing_tail).unwrap(),
            fs::read(other_video).unwrap()
        );
        for (kept, duplicate) in [
            ("Dance-2.webm", "Dance-3.webm"),
            ("Rest-3.webm", "Rest-4.webm"),
        ] {
            assert!(target.action_dir().join(kept).is_file());
            assert!(!target.action_dir().join(duplicate).exists());
        }

        fs::remove_file(&occupied_number).unwrap();
        restore();
        assert!(!occupied_number.exists());

        for removed in [&existing, &existing_options, &existing_tail] {
            fs::remove_file(removed).unwrap();
        }
        let before = fs::read_dir(target.action_dir()).unwrap().count();
        restore();
        assert_eq!(fs::read_dir(target.action_dir()).unwrap().count(), before);
        for removed in [&existing, &existing_tail, &occupied_number] {
            assert!(!removed.exists());
        }
        let restored = Settings::read(&target_path).unwrap();
        assert_eq!(
            restored.action_library.favorites,
            ["wave".to_string(), "imported:Dance-2".to_string()]
        );
        assert_eq!(
            restored.action_library.recent,
            [
                "imported:Rest-3".to_string(),
                "imported:Dance-2".to_string()
            ]
        );
        assert_eq!(
            restored.builtin_actions["wave"].next.as_deref(),
            Some("imported:Dance-2")
        );
        assert_eq!(
            restored.event_actions,
            BTreeMap::from([
                ("greet".into(), "imported:Dance-2".into()),
                ("wave".into(), "wave".into()),
            ])
        );
        assert_eq!(
            restored.ambient_actions,
            BTreeMap::from([("idle".into(), "imported:Rest-3".into())])
        );
        assert_eq!(
            restored.click_actions,
            BTreeMap::from([("你好".into(), "imported:Dance-2".into())])
        );
        let options: ActionOptions = serde_json::from_slice(
            &fs::read(clip_options_path(&target.action_dir().join("Dance-2.webm"))).unwrap(),
        )
        .unwrap();
        assert_eq!(options.next.as_deref(), Some("imported:Rest-3"));
    }

    #[test]
    fn restoring_the_same_profile_reuses_identical_actions() {
        let temp = Temp::new("reuse");
        let (store, settings_path) = profile(&temp, "source");
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();
        let before = fs::read_dir(store.action_dir()).unwrap().count();

        for _ in 0..2 {
            inspect(&backup)
                .unwrap()
                .apply(
                    &settings_path,
                    &store.asset_dir(),
                    &store.action_dir(),
                    &manifest(),
                )
                .unwrap();
        }
        assert_eq!(fs::read_dir(store.action_dir()).unwrap().count(), before);
        assert!(!store.action_dir().join("Dance-2.webm").exists());
        assert!(!store.action_dir().join("Rest-2.webm").exists());
    }

    #[test]
    fn a_finished_restore_records_its_staging_token_and_leaves_no_staging() {
        let temp = Temp::new("commit-marker");
        let (store, settings_path) = profile(&temp, "source");
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();

        inspect(&backup)
            .unwrap()
            .apply(
                &settings_path,
                &store.asset_dir(),
                &store.action_dir(),
                &manifest(),
            )
            .unwrap();

        let token = config::profile_restore_marker(&settings_path)
            .unwrap()
            .expect("settings must record the committed staging directory");
        assert!(token.starts_with(".profile-backup-"), "{token}");
        assert!(
            !store.asset_dir().join(&token).exists(),
            "staging directory survived a completed restore"
        );
        // The marker survives Settings::read, so an ordinary save cannot drop
        // the only evidence the restore committed.
        assert_eq!(
            Settings::read(&settings_path)
                .unwrap()
                .other
                .get(config::PROFILE_RESTORE_MARKER),
            Some(&serde_json::Value::String(token))
        );
    }

    /// Rebuilds the parts `export_inner` feeds to `write_export`, without the
    /// local restore marker.
    fn export_parts(store: &Store) -> (Vec<u8>, Vec<ExportAsset>, Vec<ExportAction>) {
        let mut settings = store.settings.clone();
        settings.other.remove(config::PROFILE_RESTORE_MARKER);
        let settings_bytes = serde_json::to_vec_pretty(&settings).unwrap();
        let assets = AssetKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let configured = match kind {
                    AssetKind::Avatar => &store.settings.avatar_path,
                    AssetKind::Background => &store.settings.speech_background_image,
                    AssetKind::Font => &store.settings.speech_font_path,
                };
                export_asset(kind, configured).unwrap()
            })
            .collect();
        let actions = collect_actions(&store.action_dir()).unwrap();
        (settings_bytes, assets, actions)
    }

    fn synthetic_action(name: &str, size: u64, options_len: usize) -> ExportAction {
        ExportAction {
            name: name.into(),
            path: PathBuf::new(),
            size,
            options: None,
            options_bytes: vec![0; options_len],
        }
    }

    #[test]
    fn exported_archive_length_matches_its_header_arithmetic() {
        let temp = Temp::new("archive-size");
        let (store, _) = profile(&temp, "source");
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();

        let (settings_bytes, assets, actions) = export_parts(&store);
        let expected = archive_size(&settings_bytes, &assets, &actions);
        assert!(expected < MAX_PROFILE_BYTES);
        assert_eq!(fs::metadata(&backup).unwrap().len(), expected);
    }

    #[test]
    fn archive_size_limit_is_inclusive_and_oversized_exports_write_nothing() {
        let base = archive_size(b"{}", &[], &[]);
        let name = "A.webm";
        let overhead = 2 + 8 + 4 + name.len() as u64;
        let exact = synthetic_action(name, MAX_PROFILE_BYTES - base - overhead, 0);
        assert_eq!(
            archive_size(b"{}", &[], std::slice::from_ref(&exact)),
            MAX_PROFILE_BYTES
        );
        assert!(ensure_archive_fits(MAX_PROFILE_BYTES).is_ok());
        assert!(ensure_archive_fits(MAX_PROFILE_BYTES + 1).is_err());

        let temp = Temp::new("archive-limit");
        let target = temp.0.join("backup.tbjprofile");
        let actions: Vec<_> = (0..MAX_ACTIONS)
            .map(|index| synthetic_action(&format!("Action{index}.webm"), MAX_ASSET_BYTES, 0))
            .collect();
        assert!(archive_size(b"{}", &[], &actions) > MAX_PROFILE_BYTES);
        let error = write_export(&target, 0, b"{}", &[], &actions).unwrap_err();
        assert!(error.to_string().contains("上限"), "{error}");
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    }

    #[test]
    fn export_omits_the_internal_restore_marker() {
        let temp = Temp::new("export-marker");
        let (mut store, _) = profile(&temp, "source");
        store.settings.other.insert(
            config::PROFILE_RESTORE_MARKER.into(),
            serde_json::Value::String(".profile-backup-1-2-3".into()),
        );
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();

        let archive = read_archive(&backup, None).unwrap();
        assert!(!archive
            .settings
            .other
            .contains_key(config::PROFILE_RESTORE_MARKER));
    }

    #[test]
    fn damaged_archive_is_refused_without_touching_settings() {
        let temp = Temp::new("damaged");
        let (store, settings_path) = profile(&temp, "source");
        let backup = temp.0.join("backup.tbjprofile");
        export(
            &backup,
            &store.settings,
            &store.asset_dir(),
            &store.action_dir(),
        )
        .unwrap();
        let before = fs::read(&settings_path).unwrap();
        let prepared = inspect(&backup).unwrap();

        let mut bytes = fs::read(&backup).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&backup, &bytes).unwrap();

        let error = prepared
            .apply(
                &settings_path,
                &store.asset_dir(),
                &store.action_dir(),
                &manifest(),
            )
            .unwrap_err();
        assert!(
            error.contains("校验失败") || error.contains("已发生变化"),
            "{error}"
        );
        assert_eq!(fs::read(&settings_path).unwrap(), before);
    }
}
