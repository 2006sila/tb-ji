use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

use image::RgbaImage;
use windows_sys::Win32::Graphics::Gdi::LOGFONTW;

use crate::{
    config::{self, AvatarMode, Settings, Store},
    font::{Font, DEFAULT_FAMILY, IMPORTED_FAMILY},
    panel,
    scene::Bubble,
    video::{ImageRequest, PreparedAvatar, Request},
    Pet, Result,
};

pub(super) struct AvatarLoad {
    id: u64,
    mode: AvatarMode,
    change_settings: bool,
    pub(super) reload_after_hide: bool,
}

#[derive(Default)]
pub(super) struct Assets {
    pub(super) avatar_load: Option<AvatarLoad>,
    pub(super) avatar_showing: bool,
    pub(super) background: Option<RgbaImage>,
    font: Option<Font>,
    background_load: Option<(u64, bool)>,
    cleanup: bool,
    status: String,
}

impl Assets {
    pub(super) fn import_in_progress(&self) -> bool {
        self.avatar_load
            .as_ref()
            .is_some_and(|load| load.change_settings)
            || self.background_load.is_some_and(|(_, imported)| imported)
    }

    /// Consumes one cleanup request. Only reports true when no import is still
    /// copying a fresh asset into the directory, so a scan cannot delete a file
    /// whose settings reference has not landed yet.
    pub(super) fn take_cleanup_needed(&mut self) -> bool {
        if !self.cleanup || self.import_in_progress() {
            return false;
        }
        self.cleanup = false;
        true
    }

    fn mark_cleanup(&mut self) {
        self.cleanup = true;
    }
}

impl Pet {
    pub(super) fn set_media_status(&mut self, status: String) {
        self.media.status = status;
        self.dirty = true;
        self.refresh_media();
    }

    pub(super) fn refresh_media(&self) {
        if let Some(panel) = &self.panel {
            let changing_avatar = self
                .media
                .avatar_load
                .as_ref()
                .is_some_and(|load| load.change_settings);
            panel.media_status(
                &self.store.settings,
                changing_avatar,
                self.media.background_load.is_some(),
                &self.media.status,
            );
        }
    }

    pub(super) fn load_avatar(
        &mut self,
        path: PathBuf,
        mode: AvatarMode,
        copy: bool,
        change_settings: bool,
    ) -> Result<()> {
        self.generation += 1;
        let id = self.generation;
        self.pending = None;
        self.queued = None;
        self.media.avatar_load = Some(AvatarLoad {
            id,
            mode,
            change_settings,
            reload_after_hide: false,
        });
        let source = ImageRequest {
            path,
            import_dir: copy.then(|| self.store.asset_dir()),
        };
        self.worker
            .requests
            .send(Request::Avatar(id, source, mode, self.size()))?;
        if change_settings {
            self.set_media_status("正在读取头像…".into());
        }
        Ok(())
    }

    pub(super) fn avatar_prepared(
        &mut self,
        id: u64,
        result: Result<PreparedAvatar, String>,
    ) -> Result<()> {
        let Some(load) = self.media.avatar_load.take_if(|load| load.id == id) else {
            return Ok(());
        };
        match result {
            Ok(avatar) => {
                if load.change_settings {
                    self.reset_desktop_effects(Instant::now());
                    let previous = self.store.settings.avatar_path.clone();
                    self.store.settings.avatar_path = Some(avatar.path.clone());
                    self.store.settings.avatar_import_mode = load.mode;
                    if previous != self.store.settings.avatar_path {
                        self.media.mark_cleanup();
                    }
                    self.changed();
                    self.set_media_status("已应用自定义头像".into());
                }
                if self.visible && load.reload_after_hide {
                    return self.load_avatar(avatar.path, load.mode, false, false);
                }
                if self.visible {
                    self.media.avatar_showing = true;
                    self.present_media(id, None, avatar.frame, avatar.animated)?;
                } else {
                    self.worker.requests.send(Request::Clear)?;
                }
            }
            Err(error) => {
                eprintln!("头像：{error}");
                self.set_media_status(format!("头像无法使用：{error}"));
                if self.visible {
                    if self.active.as_ref().is_some_and(|active| !active.ended) {
                        self.request_next(Vec::new())?;
                    } else if !load.change_settings || !self.media.avatar_showing {
                        self.media.avatar_showing = false;
                        self.select(self.catalog.idle)?;
                    }
                }
            }
        }
        if let Some(panel) = &self.panel {
            panel.refresh(&self.store.settings, self.fixed_pixels.is_none());
        }
        self.refresh_media();
        Ok(())
    }

    pub(super) fn load_background(&mut self, path: PathBuf, copy: bool) -> Result<()> {
        self.generation += 1;
        let id = self.generation;
        self.media.background_load = Some((id, copy));
        let source = ImageRequest {
            path,
            import_dir: copy.then(|| self.store.asset_dir()),
        };
        self.worker.requests.send(Request::Background(id, source))?;
        if copy {
            self.set_media_status("正在读取气泡背景…".into());
        }
        Ok(())
    }

    pub(super) fn background_prepared(
        &mut self,
        id: u64,
        result: Result<(RgbaImage, PathBuf), String>,
    ) -> Result<()> {
        let Some((_, imported)) = self
            .media
            .background_load
            .take_if(|(expected, _)| *expected == id)
        else {
            return Ok(());
        };
        match result {
            Ok((image, path)) => {
                self.media.background = Some(image);
                self.dirty = true;
                if imported {
                    self.store.settings.speech_background_image = Some(path);
                    self.media.mark_cleanup();
                    self.changed();
                    self.set_media_status("已应用气泡背景".into());
                }
                self.refresh_bubble()?;
            }
            Err(error) => {
                eprintln!("气泡背景：{error}");
                self.set_media_status(format!("气泡背景无法使用：{error}"));
            }
        }
        self.refresh_media();
        Ok(())
    }

    pub(super) fn refresh_bubble(&mut self) -> Result<()> {
        if let Some(bubble) = &self.bubble {
            self.bubble = Some(Bubble::new(
                bubble.text.clone(),
                bubble.timer,
                bubble.priority,
                self.dpi,
                &self.store.settings,
                self.media.background.as_ref(),
                self.bubble_font(),
                self.work_area,
            )?);
            self.floating_speech.invalidate();
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) fn bubble_font(&self) -> LOGFONTW {
        if let Some(font) = &self.media.font {
            return font.logfont();
        }
        let family = &self.store.settings.speech_font_family;
        let family = match family.as_str() {
            "" | IMPORTED_FAMILY => DEFAULT_FAMILY,
            "system-ui" => "Segoe UI",
            family => family,
        };
        crate::scene::system_font(family)
    }

    pub(super) fn restore_font(&mut self) {
        if let Some(path) = self.store.settings.speech_font_path.as_deref() {
            match Font::load(path) {
                Ok(font) => self.media.font = Some(font),
                Err(error) => {
                    eprintln!("气泡字体 {}：{error}", path.display());
                    self.set_media_status(format!("气泡字体无法使用：{error}"));
                }
            }
        }
    }

    fn import_font(&mut self, source: &Path) -> Result<()> {
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let Some(extension @ ("ttf" | "otf" | "woff" | "woff2")) = extension.as_deref() else {
            self.set_media_status("请选择 TTF、OTF、WOFF 或 WOFF2 字体".into());
            return Ok(());
        };
        match config::import_asset(source, &self.store.asset_dir(), extension, Font::load) {
            Ok((font, path)) => {
                let name = source.file_name().unwrap().to_string_lossy().into_owned();
                self.media.font = Some(font);
                self.store.settings.speech_font_path = Some(path);
                self.store.settings.speech_font_name = name;
                self.store.settings.speech_font_family = IMPORTED_FAMILY.into();
                self.media.mark_cleanup();
                self.changed();
                self.set_media_status(format!(
                    "已应用字体：{}",
                    self.store.settings.speech_font_name
                ));
                self.preview_font()?;
            }
            Err(error) => {
                eprintln!("气泡字体 {}：{error}", source.display());
                self.set_media_status(format!("气泡字体导入失败：{error}"));
            }
        }
        Ok(())
    }

    fn preview_font(&mut self) -> Result<()> {
        if self.bubble.is_some() {
            self.refresh_bubble()
        } else {
            self.say(
                "气泡字体已更新。",
                Instant::now(),
                crate::speech::Priority::Ambient,
            )
        }
    }

    pub(super) fn media_field(&mut self, field: i32, value: isize) -> Result<()> {
        match field {
            panel::AVATAR_OPEN | panel::BACKGROUND_OPEN | panel::FONT_OPEN => {
                let dialog = self.panel.as_ref().unwrap().pick_asset(field);
                match dialog {
                    Ok(Some(path)) if field == panel::AVATAR_OPEN => {
                        self.load_avatar(path, self.store.settings.avatar_import_mode, true, true)?
                    }
                    Ok(Some(path)) if field == panel::FONT_OPEN => self.import_font(&path)?,
                    Ok(Some(path)) => self.load_background(path, true)?,
                    Ok(None) => {}
                    Err(error) => self.set_media_status(error.to_string()),
                }
            }
            panel::AVATAR_DIRECT => {
                let mode = if value != 0 {
                    AvatarMode::Direct
                } else {
                    AvatarMode::Transparent
                };
                if let Some(path) = self.store.settings.avatar_path.clone() {
                    self.load_avatar(path, mode, false, true)?;
                } else {
                    self.store.settings.avatar_import_mode = mode;
                    self.changed();
                }
            }
            panel::AVATAR_RESET => {
                self.media.avatar_load = None;
                self.media.avatar_showing = false;
                if self.store.settings.avatar_path.is_some() {
                    self.media.mark_cleanup();
                }
                self.store.settings.avatar_path = None;
                self.changed();
                self.set_media_status("已恢复默认角色".into());
                self.select(self.catalog.idle)?;
            }
            panel::BACKGROUND_RESET => {
                self.media.background = None;
                if self.store.settings.speech_background_image.is_some() {
                    self.media.mark_cleanup();
                }
                self.store.settings.speech_background_image = None;
                self.changed();
                self.set_media_status("已清除气泡背景".into());
                self.refresh_bubble()?;
            }
            panel::FONT_RESET => {
                self.media.font = None;
                if self.store.settings.speech_font_path.is_some() {
                    self.media.mark_cleanup();
                }
                self.store.settings.speech_font_path = None;
                self.store.settings.speech_font_name.clear();
                self.store.settings.speech_font_family = DEFAULT_FAMILY.into();
                self.changed();
                self.set_media_status("已恢复默认气泡字体".into());
                self.preview_font()?;
            }
            _ => unreachable!("unexpected asset control"),
        }
        Ok(())
    }
}

/// Removes app-owned imports that neither the persisted settings nor its
/// backup or migration snapshot references. Call only after the settings write
/// succeeded: the backup must keep pointing at the previous import, while
/// anything older is safe to delete.
pub(super) fn cleanup_imports(store: &Store) -> Result<()> {
    let directory = store.asset_dir();
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if plain_directory(&metadata) => {}
        Ok(_) => {
            return Err(format!(
                "素材目录 {} 是重解析点或非普通目录，跳过清理",
                directory.display()
            )
            .into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!("读取素材目录 {} 失败：{error}", directory.display()).into())
        }
    }
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("读取素材目录 {} 失败：{error}", directory.display()))?;
    let backup_path = store.backup_path();
    let backup = match Settings::read(&backup_path) {
        Ok(settings) => Some(settings),
        Err(error) if config::missing(&error) => None,
        Err(error) => {
            return Err(format!("读取设置备份 {} 失败：{error}", backup_path.display()).into())
        }
    };
    let snapshots = snapshot_settings(&backup_path)?;
    let mut keep = vec![&store.settings];
    if let Some(backup) = &backup {
        keep.push(backup);
    }
    keep.extend(snapshots.iter());
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("读取素材目录 {} 失败：{error}", directory.display()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取素材 {} 失败：{error}", path.display()))?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            continue;
        }
        if !is_import(&path) {
            continue;
        }
        if keep.iter().any(|settings| references(settings, &path)) {
            continue;
        }
        fs::remove_file(&path)
            .map_err(|error| format!("删除过期素材 {} 失败：{error}", path.display()))?;
    }
    Ok(())
}

fn is_import(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let Some(digits) = stem.strip_prefix("asset-") else {
        return false;
    };
    matches!(extension, "img" | "ttf" | "otf" | "woff" | "woff2")
        && !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
}

const SNAPSHOT_NESTED: &str = "native-before-rollback";
const MAX_SNAPSHOT_SETTINGS: usize = 32;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn snapshot_settings(backup_path: &Path) -> Result<Vec<Settings>> {
    let Some(parent) = backup_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    else {
        return Ok(Vec::new());
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取设置目录 {} 失败：{error}", parent.display()).into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("读取设置目录 {} 失败：{error}", parent.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("before-native") {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        if !plain_directory(&metadata) {
            return Err(format!("迁移快照 {} 不是普通目录，跳过清理", path.display()).into());
        }
        collect_snapshot(&path, &mut found)?;
    }
    Ok(found)
}

fn collect_snapshot(directory: &Path, found: &mut Vec<Settings>) -> Result<()> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        if metadata.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !(name.as_ref() == SNAPSHOT_NESTED || name.starts_with("native-rollback-"))
                || !plain_directory(&metadata)
            {
                return Err(format!("迁移快照包含未知目录 {}，跳过清理", path.display()).into());
            }
            collect_snapshot_files(&path, found)?;
        } else if plain_file(&metadata) {
            push_settings(&path, found)?;
        } else {
            return Err(format!("迁移快照包含非普通条目 {}，跳过清理", path.display()).into());
        }
    }
    Ok(())
}

fn collect_snapshot_files(directory: &Path, found: &mut Vec<Settings>) -> Result<()> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        if plain_file(&metadata) {
            push_settings(&path, found)?;
        } else {
            return Err(format!("迁移快照包含非普通条目 {}，跳过清理", path.display()).into());
        }
    }
    Ok(())
}

fn push_settings(path: &Path, found: &mut Vec<Settings>) -> Result<()> {
    if !is_settings_copy(path) {
        return Ok(());
    }
    if found.len() >= MAX_SNAPSHOT_SETTINGS {
        return Err(format!("迁移快照设置数量异常：{}", path.display()).into());
    }
    found.push(
        Settings::read(path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?,
    );
    Ok(())
}

fn plain_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn plain_file(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn is_settings_copy(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".json") || name.ends_with(".json.bak"))
}

fn references(settings: &Settings, candidate: &Path) -> bool {
    [
        &settings.avatar_path,
        &settings.speech_background_image,
        &settings.speech_font_path,
    ]
    .into_iter()
    .flatten()
    .any(|path| {
        path.as_path() == candidate
            || (path.exists() && fs::canonicalize(path).ok() == fs::canonicalize(candidate).ok())
    })
}
