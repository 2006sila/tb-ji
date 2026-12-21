use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

use image::RgbaImage;
use serde_json::Value;
use windows_sys::Win32::Graphics::Gdi::LOGFONTW;

use crate::{
    config::{self, AvatarMode, Settings, Store},
    file_picker::Operation,
    font::{Font, DEFAULT_FAMILY, IMPORTED_FAMILY},
    panel, profile_backup,
    scene::Bubble,
    video::{ClipThumbnail, ImageRequest, PreparedAvatar, Request},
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
    pub(super) action_importing: bool,
    cleanup: bool,
    status: String,
    show_seam_status: bool,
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
    /// True while the settings window must stay open for a picker, media
    /// import, or profile job to finish.
    pub(super) fn close_blocked(&self) -> bool {
        self.file_picker.is_some() || self.profile_job.is_some() || self.media.import_in_progress()
    }

    /// Restores the close hint as soon as the last blocking job finishes.
    pub(super) fn refresh_close_hint(&self) {
        if !self.close_blocked() {
            if let Some(panel) = &self.panel {
                panel.clear_close_blocked();
            }
        }
    }

    pub(super) fn set_media_status(&mut self, status: String) {
        self.media.status = status;
        self.media.show_seam_status = false;
        self.dirty = true;
        self.refresh_media();
    }

    pub(super) fn show_seam_status(&mut self, visible: bool) {
        let was_visible = std::mem::replace(&mut self.media.show_seam_status, visible);
        if visible || was_visible {
            self.refresh_media();
        }
    }

    pub(super) fn refresh_media(&self) {
        if let Some(panel) = &self.panel {
            let changing_avatar = self
                .media
                .avatar_load
                .as_ref()
                .is_some_and(|load| load.change_settings);
            let seam_status = if self.media.show_seam_status && panel.showing_actions() {
                panel.preview.borrow().seam_status()
            } else {
                None
            };
            let status = if self.action_ui.remove_pending.is_some() {
                "移除选中的动作及其视频副本？"
            } else {
                seam_status.as_deref().unwrap_or(&self.media.status)
            };
            panel.media_status(
                &self.store.settings,
                changing_avatar,
                self.media.background_load.is_some(),
                self.media.action_importing || self.action_ui.pack_busy(),
                status,
            );
            panel.action_busy(self.media.action_importing || self.action_ui.pack_busy());
        }
    }

    pub(super) fn load_avatar(
        &mut self,
        path: PathBuf,
        mode: AvatarMode,
        copy: bool,
        change_settings: bool,
    ) -> Result<()> {
        let wandering = self.wander.motion_start().is_some();
        self.cancel_wander();
        self.clear_action_request();
        if self.active_walk_clip()
            || (wandering
                && self
                    .active
                    .as_ref()
                    .and_then(|active| active.clip)
                    .is_some_and(|clip| clip != self.catalog.idle))
        {
            self.active = None;
        }
        self.pending = None;
        self.queued = None;
        self.interrupt_sleep_action();
        self.generation += 1;
        let id = self.generation;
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
        self.cancel_wander();
        self.refresh_close_hint();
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
        self.refresh_close_hint();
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

    pub(super) fn action_imported(&mut self, result: Result<(PathBuf, ClipThumbnail), String>) {
        self.media.action_importing = false;
        let status = match result {
            Ok((path, thumb)) => {
                if let Some(panel) = &self.panel {
                    panel.store_library_thumbnail(&path, Ok(thumb));
                }
                self.catalog.add_imported(path);
                let action = self.catalog.actions.last().unwrap();
                let label = action.label.clone();
                self.refresh_actions(Some(self.catalog.actions.len() - 1));
                format!("已导入「{label}」，可从右键菜单播放。")
            }
            Err(error) => format!("导入动作视频失败：{error}"),
        };
        self.set_media_status(status);
    }

    pub(super) fn asset_picked(&mut self, field: i32, path: PathBuf) -> Result<()> {
        match field {
            panel::ACTION_IMPORT => {
                self.worker.import_action(path, self.store.action_dir())?;
                self.media.action_importing = true;
                self.set_media_status("正在导入动作视频…".into());
            }
            panel::AVATAR_OPEN => {
                self.load_avatar(path, self.store.settings.avatar_import_mode, true, true)?;
            }
            panel::FONT_OPEN => self.import_font(&path)?,
            panel::BACKGROUND_OPEN => self.load_background(path, true)?,
            _ => unreachable!("unexpected asset selection"),
        }
        Ok(())
    }

    pub(super) fn media_field(&mut self, field: i32, value: isize) -> Result<()> {
        if !matches!(field, panel::AVATAR_DIRECT | panel::AVATAR_RESET) {
            self.stop_walk_playback()?;
        }
        match field {
            panel::ACTION_IMPORT if !self.media.action_importing && !self.action_ui.pack_busy() => {
                self.open_file_picker(Operation::Asset(field));
            }
            panel::ACTION_IMPORT => {}
            panel::AVATAR_OPEN | panel::BACKGROUND_OPEN | panel::FONT_OPEN => {
                self.open_file_picker(Operation::Asset(field));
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
                    self.stop_walk_playback()?;
                    self.store.settings.avatar_import_mode = mode;
                    self.changed();
                }
            }
            panel::AVATAR_RESET => {
                let wandering = self.wander.motion_start().is_some();
                self.cancel_wander();
                self.clear_action_request();
                if self.active_walk_clip()
                    || (wandering
                        && self
                            .active
                            .as_ref()
                            .and_then(|active| active.clip)
                            .is_some_and(|clip| clip != self.catalog.idle))
                {
                    self.active = None;
                }
                self.pending = None;
                self.queued = None;
                self.media.avatar_load = None;
                self.refresh_close_hint();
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

/// Removes app-owned imports, including copies published by a profile restore,
/// that neither the persisted settings nor its backup or migration snapshot
/// references. Call only after the settings write
/// succeeded: the backup must keep pointing at the previous import, while
/// anything older is safe to delete. Completed `before-native.<stamp>` archives
/// only contribute the asset references they still record; they are not a
/// restore source.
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
    let mut live = vec![&store.settings];
    if let Some(backup) = &backup {
        live.push(backup);
    }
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
        if live.iter().any(|settings| references(settings, &path)) || snapshots.retains(&path) {
            continue;
        }
        fs::remove_file(&path)
            .map_err(|error| format!("删除过期素材 {} 失败：{error}", path.display()))?;
    }
    Ok(())
}

/// Removes restore staging directories a crash can leave in the configured
/// assets directory. A restore deletes its `.profile-backup-<pid>-<nanos>-<counter>`
/// directory on drop, so only an interrupted process leaves one behind and
/// nothing else removes it. Call at startup only, when no restore can still own
/// its directory; routine saves run while a restore may be staging.
///
/// The staging directory's journal is replayed first: a settings commit marker
/// that names the directory keeps the published files, while an uncommitted
/// directory has only the files its journal recorded as new removed. Files that
/// already existed are preserved. A marker whose staging directory is already
/// gone is dropped after the scan, because no transaction still needs it.
///
/// Only plain real directories with exactly that name shape are removed.
/// Reparse points and other `.profile-backup*` names are left untouched.
pub(super) fn cleanup_profile_staging(store: &mut Store) -> Result<()> {
    let directory = store.asset_dir();
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if plain_directory(&metadata) => {}
        Ok(_) => {
            eprintln!(
                "素材目录 {} 是重解析点或非普通目录，跳过清理",
                directory.display()
            );
            return Ok(());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!("读取素材目录 {} 失败：{error}", directory.display()).into())
        }
    }
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("读取素材目录 {} 失败：{error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("读取素材目录 {} 失败：{error}", directory.display()))?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_profile_staging) {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取恢复暂存目录 {} 失败：{error}", path.display()))?;
        if !plain_directory(&metadata) {
            continue;
        }
        profile_backup::recover_staging(&path, store.path())?;
        fs::remove_dir_all(&path)
            .map_err(|error| format!("删除恢复暂存目录 {} 失败：{error}", path.display()))?;
    }
    // A completed restore may already have removed its staging directory, so a
    // marker left in settings has no remaining transaction to protect.
    if store
        .settings
        .other
        .remove(config::PROFILE_RESTORE_MARKER)
        .is_some()
    {
        store.dirty = true;
    }
    Ok(())
}

/// `.profile-backup-<pid>-<nanos>-<counter>` from `profile_backup::Staging`.
fn is_profile_staging(name: &str) -> bool {
    let Some(tail) = name.strip_prefix(".profile-backup-") else {
        return false;
    };
    let mut parts = tail.split('-');
    let (Some(pid), Some(time), Some(counter), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [pid, time, counter].into_iter().all(numeric)
}

fn is_import(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let Some(tail) = stem.strip_prefix("asset-") else {
        return false;
    };
    if restored_import(tail) {
        // Restore publishes a copy under whatever extension the backup carried,
        // so only the format's extension constraint applies here.
        return backed_up_extension(extension);
    }
    matches!(extension, "img" | "ttf" | "otf" | "woff" | "woff2") && numeric(tail)
}

/// `profile_backup::asset_target` publishes `asset-<nanos>-<counter>-<slot>.<ext>`
/// with the slot below its three asset slots. Such a copy is app-owned even
/// after an interrupted restore leaves it with no settings reference.
fn restored_import(tail: &str) -> bool {
    let mut parts = tail.split('-');
    let (Some(time), Some(counter), Some(slot), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    numeric(time) && numeric(counter) && matches!(slot, "0" | "1" | "2")
}

/// Mirrors `profile_backup`'s extension rule: at most 16 ASCII alphanumerics.
fn backed_up_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.len() <= 16
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

const SNAPSHOT_NESTED: &str = "native-before-rollback";
const MAX_SNAPSHOT_SETTINGS: usize = 32;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn snapshot_settings(backup_path: &Path) -> Result<SnapshotRefs> {
    let Some(parent) = backup_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    else {
        return Ok(SnapshotRefs::default());
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(SnapshotRefs::default()),
        Err(error) => return Err(format!("读取设置目录 {} 失败：{error}", parent.display()).into()),
    };
    let mut found = SnapshotRefs::default();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("读取设置目录 {} 失败：{error}", parent.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("before-native") {
            continue;
        }
        // The bare `before-native` directory is the pending rollback state and
        // must stay readable. Only a completed `before-native.<stamp>` archive
        // is history: the rollback that renamed it already consumed it. Capture
        // staging and unrelated `before-native*` names stay strict.
        let archived = archived_snapshot(&name);
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        if !plain_directory(&metadata) {
            return Err(format!("迁移快照 {} 不是普通目录，跳过清理", path.display()).into());
        }
        collect_snapshot(&path, archived, &mut found)?;
    }
    Ok(found)
}

fn collect_snapshot(directory: &Path, archived: bool, found: &mut SnapshotRefs) -> Result<()> {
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
            collect_snapshot_files(&path, archived, found)?;
        } else if plain_file(&metadata) {
            push_settings(&path, archived, found)?;
        } else {
            return Err(format!("迁移快照包含非普通条目 {}，跳过清理", path.display()).into());
        }
    }
    Ok(())
}

fn collect_snapshot_files(
    directory: &Path,
    archived: bool,
    found: &mut SnapshotRefs,
) -> Result<()> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("读取迁移快照 {} 失败：{error}", directory.display()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        if plain_file(&metadata) {
            push_settings(&path, archived, found)?;
        } else {
            return Err(format!("迁移快照包含非普通条目 {}，跳过清理", path.display()).into());
        }
    }
    Ok(())
}

/// Asset references collected from migration snapshots. Active copies must
/// deserialize as settings; archived copies only contribute the asset
/// references they still record, so an invalid one can neither block cleanup
/// nor let its imports be deleted.
#[derive(Default)]
struct SnapshotRefs {
    /// Number of settings copies examined, bounded independently of how many
    /// references each one yields.
    copies: usize,
    settings: Vec<Settings>,
    /// Path strings read independently from an archived copy whose JSON is valid.
    recovered: Vec<PathBuf>,
    /// Raw bytes of archived copies that are not valid JSON; imports named in
    /// them stay protected.
    malformed: Vec<Vec<u8>>,
}

/// The persisted asset keys, independent of the `Settings` schema so a copy
/// saved by another version still yields its references.
const ASSET_KEYS: [&str; 3] = ["avatarPath", "speechBackgroundImage", "speechFontPath"];

impl SnapshotRefs {
    fn retains(&self, candidate: &Path) -> bool {
        self.settings
            .iter()
            .any(|settings| references(settings, candidate))
            || self
                .recovered
                .iter()
                .any(|path| recovered_reference(path, candidate))
            || self.malformed.iter().any(|raw| named_in(raw, candidate))
    }

    /// Reads an archived copy once. Valid JSON yields its asset fields without
    /// requiring the current schema; malformed bytes keep every import name
    /// still recognizable in them.
    fn recover(&mut self, path: &Path) -> Result<()> {
        let bytes = fs::read(path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?;
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) => {
                self.recovered.extend(
                    ASSET_KEYS
                        .iter()
                        .filter_map(|&key| value.get(key)?.as_str().map(PathBuf::from)),
                );
            }
            Err(error) => {
                eprintln!(
                    "迁移快照 {} 无法解析，按其中记录的素材引用清理：{error}",
                    path.display()
                );
                self.malformed.push(bytes);
            }
        }
        Ok(())
    }
}

fn push_settings(path: &Path, archived: bool, found: &mut SnapshotRefs) -> Result<()> {
    if !is_settings_copy(path) {
        return Ok(());
    }
    if found.copies >= MAX_SNAPSHOT_SETTINGS {
        return Err(format!("迁移快照设置数量异常：{}", path.display()).into());
    }
    found.copies += 1;
    if archived {
        return found.recover(path);
    }
    found.settings.push(
        Settings::read(path)
            .map_err(|error| format!("读取迁移快照 {} 失败：{error}", path.display()))?,
    );
    Ok(())
}

fn archived_snapshot(name: &str) -> bool {
    name.strip_prefix("before-native.")
        .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Import names carry a unique stamp, and archived legacy copies may store one
/// as a `file:///` URL or under a previous profile root, so the file name is
/// the part that still identifies the import. Keeping one extra file is safe;
/// deleting a live import is not.
fn recovered_reference(reference: &Path, candidate: &Path) -> bool {
    reference == candidate || reference.file_name() == candidate.file_name()
}

fn named_in(raw: &[u8], candidate: &Path) -> bool {
    candidate
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            raw.windows(name.len())
                .any(|window| window == name.as_bytes())
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        env,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir =
                env::temp_dir().join(format!("tb-ji-media-{}-{name}-{stamp}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(temp: &Temp) -> (Store, PathBuf) {
        let store = Store::open(temp.0.join("settings.json"), None).unwrap();
        let directory = store.asset_dir();
        fs::create_dir_all(&directory).unwrap();
        (store, directory)
    }

    fn import(directory: &Path, name: &str) -> PathBuf {
        let path = directory.join(name);
        fs::write(&path, b"media").unwrap();
        path
    }

    fn restore_staging(assets: &Path, stamp: u64) -> PathBuf {
        let path = assets.join(format!(".profile-backup-4242-{stamp}-1"));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn staged_token(directory: &Path) -> String {
        directory.file_name().unwrap().to_str().unwrap().into()
    }

    /// Journals then moves a staged file, exactly like `PreparedRestore::apply`.
    fn journal_publish(staging: &Path, staged: &Path, target: &Path) {
        fs::create_dir_all(staged.parent().unwrap()).unwrap();
        fs::write(staged, b"restored").unwrap();
        profile_backup::record_publication(staging, staged, target).unwrap();
        fs::rename(staged, target).unwrap();
    }

    #[test]
    fn corrupt_archived_snapshots_keep_their_imports_without_blocking_cleanup() {
        let temp = Temp::new("archived");
        let (store, assets) = store(&temp);
        let valid = import(&assets, "asset-11.img");
        let url = import(&assets, "asset-22.img");
        let truncated = import(&assets, "asset-33.img");
        let stale = import(&assets, "asset-44.img");
        let archive = temp.0.join("before-native.1700000000000");
        fs::create_dir(&archive).unwrap();
        let history = archive.join(SNAPSHOT_NESTED);
        fs::create_dir(&history).unwrap();
        fs::write(
            history.join("settings.json"),
            serde_json::to_vec(&json!({ "avatarPath": valid.to_string_lossy() })).unwrap(),
        )
        .unwrap();
        // Valid JSON that the current schema rejects, with a legacy `file:///`
        // asset URL: fields are recovered independently of the schema.
        fs::write(
            archive.join("settings.json"),
            serde_json::to_vec(&json!({
                "scale": "huge",
                "speechBackgroundImage": format!(
                    "file:///{}",
                    url.to_string_lossy().replace('\\', "/")
                ),
            }))
            .unwrap(),
        )
        .unwrap();
        // Not JSON at all, but the truncated tail still names its import.
        fs::write(
            archive.join("settings.json.bak"),
            format!(r#"{{"speechFontPath": "{}"#, truncated.to_string_lossy()),
        )
        .unwrap();

        cleanup_imports(&store).unwrap();

        assert!(valid.exists(), "valid archived reference was deleted");
        assert!(url.exists(), "file URL reference was deleted");
        assert!(truncated.exists(), "malformed reference was deleted");
        assert!(!stale.exists(), "unreferenced import survived");
    }

    #[test]
    fn corrupt_pending_snapshot_still_blocks_cleanup() {
        let temp = Temp::new("pending");
        let (store, assets) = store(&temp);
        let kept = import(&assets, "asset-11.img");
        let snapshot = temp.0.join("before-native");
        fs::create_dir(&snapshot).unwrap();
        fs::write(snapshot.join("settings.json"), b"{\"avatarPath\": ").unwrap();

        let error = cleanup_imports(&store).unwrap_err();
        assert!(error.to_string().contains("读取迁移快照"), "{error}");
        assert!(kept.exists());
    }

    #[test]
    fn corrupt_pending_native_history_still_blocks_cleanup() {
        let temp = Temp::new("history");
        let (store, assets) = store(&temp);
        let kept = import(&assets, "asset-11.img");
        let snapshot = temp.0.join("before-native");
        let history = snapshot.join(SNAPSHOT_NESTED);
        fs::create_dir_all(&history).unwrap();
        fs::write(snapshot.join("settings.json"), b"{}").unwrap();
        fs::write(history.join("settings.json"), b"{\"scale\": ").unwrap();

        let error = cleanup_imports(&store).unwrap_err();
        assert!(error.to_string().contains("读取迁移快照"), "{error}");
        assert!(kept.exists());
    }

    #[test]
    fn non_archive_snapshot_names_still_require_readable_settings() {
        for name in ["before-native.partial", "before-native-notes"] {
            let temp = Temp::new("strict-name");
            let (store, assets) = store(&temp);
            let kept = import(&assets, "asset-11.img");
            let snapshot = temp.0.join(name);
            fs::create_dir(&snapshot).unwrap();
            fs::write(snapshot.join("settings.json"), b"{\"scale\": ").unwrap();

            let error = cleanup_imports(&store).unwrap_err();
            assert!(
                error.to_string().contains("读取迁移快照"),
                "{name}: {error}"
            );
            assert!(kept.exists(), "{name}");
        }
    }

    #[test]
    fn restored_assets_are_cleaned_only_once_unreferenced() {
        let temp = Temp::new("restored");
        let (mut store, assets) = store(&temp);
        let kept = import(&assets, "asset-1700000000000000000-0-0.png");
        store.settings.avatar_path = Some(kept.clone());
        let stale = import(&assets, "asset-1700000000000000001-1-1.img");
        let fallback = import(&assets, "asset-1700000000000000002-2-2.bin");

        cleanup_imports(&store).unwrap();

        assert!(kept.exists(), "referenced restored asset was deleted");
        assert!(!stale.exists(), "unreferenced restored asset survived");
        assert!(
            !fallback.exists(),
            "restored asset with the backup fallback extension survived"
        );
    }

    #[test]
    fn restore_shaped_names_outside_the_published_pattern_survive_cleanup() {
        let temp = Temp::new("restored-shape");
        let (store, assets) = store(&temp);
        let names = [
            // The three asset kinds publish slots 0..=2 only.
            "asset-1700000000000000000-0-3.img",
            // `profile_backup` allows at most 16 extension bytes.
            "asset-1700000000000000000-0-0.0123456789abcdefg",
            "asset-1700000000000000000-x-0.img",
            "asset-1700000000000000000-0.img",
            "asset-nanos-0-0.img",
        ];
        for name in names {
            import(&assets, name);
        }

        cleanup_imports(&store).unwrap();

        for name in names {
            assert!(assets.join(name).exists(), "{name} was deleted");
        }
    }

    #[test]
    fn startup_cleanup_removes_crashed_restore_staging_directories_only() {
        let temp = Temp::new("restore-staging");
        let (mut store, assets) = store(&temp);
        let crashed = assets.join(".profile-backup-4242-1700000000000000000-9");
        fs::create_dir_all(crashed.join("actions")).unwrap();
        fs::write(crashed.join("settings.json"), b"{}").unwrap();
        fs::write(crashed.join("actions").join("clip-000.webm"), b"clip").unwrap();
        let decoy_dirs = [
            ".profile-backup-notes",
            ".profile-backup-1-2",
            ".profile-backup-1-2-3-4",
            ".profile-backup-1-x-3",
            "profile-backup-1-2-3",
        ];
        for name in decoy_dirs {
            fs::create_dir(assets.join(name)).unwrap();
        }
        let decoy_file = assets.join(".profile-backup-9-9-9");
        fs::write(&decoy_file, b"not a staging directory").unwrap();

        cleanup_profile_staging(&mut store).unwrap();

        assert!(
            !crashed.exists(),
            "crashed restore staging directory survived"
        );
        for name in decoy_dirs {
            assert!(assets.join(name).exists(), "{name} was swept");
        }
        assert!(decoy_file.exists(), "staging-shaped file was swept");
    }

    #[test]
    fn startup_cleanup_preserves_a_staging_named_junction() {
        let temp = Temp::new("restore-reparse");
        let (mut store, assets) = store(&temp);
        let target = temp.0.join("real-target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("marker"), b"keep").unwrap();
        let link = assets.join(".profile-backup-7-1700000000000000000-1");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success(), "无法创建目录联接");

        cleanup_profile_staging(&mut store).unwrap();

        assert!(
            fs::symlink_metadata(&link).is_ok(),
            "staging-named junction was swept"
        );
        assert!(target.join("marker").exists(), "junction target was swept");
    }

    #[test]
    fn interrupted_restore_before_the_settings_commit_rolls_back_its_new_files() {
        let temp = Temp::new("restore-before-commit");
        let (mut store, assets) = store(&temp);
        let staging = restore_staging(&assets, 1_700_000_000_000_000_000);
        fs::create_dir_all(store.action_dir()).unwrap();
        let avatar = assets.join("asset-1700000000000000001-0-0.png");
        journal_publish(&staging, &staging.join("asset-0.bin"), &avatar);
        let action = store.action_dir().join("Dance-2.webm");
        journal_publish(
            &staging,
            &staging.join("actions").join("Dance-2.webm"),
            &action,
        );
        let untouched = import(&assets, "asset-11.img");

        cleanup_profile_staging(&mut store).unwrap();

        assert!(!avatar.exists(), "uncommitted restore asset survived");
        assert!(!action.exists(), "uncommitted restore action survived");
        assert!(untouched.exists(), "pre-existing import was rolled back");
        assert!(!staging.exists(), "staging directory survived");
        assert_eq!(config::profile_restore_marker(store.path()).unwrap(), None);
    }

    #[test]
    fn committed_restore_keeps_its_files_and_marker_until_cleanup_completes() {
        let temp = Temp::new("restore-after-commit");
        let (store, assets) = store(&temp);
        let staging = restore_staging(&assets, 1_700_000_000_000_000_001);
        let token = staged_token(&staging);
        fs::create_dir_all(store.action_dir()).unwrap();
        let avatar = assets.join("asset-1700000000000000002-1-0.png");
        journal_publish(&staging, &staging.join("asset-0.bin"), &avatar);
        let action = store.action_dir().join("Rest-2.webm");
        journal_publish(
            &staging,
            &staging.join("actions").join("Rest-2.webm"),
            &action,
        );

        // The settings keep the previous contents; only the commit marker names
        // the staging directory whose publication finished.
        let mut committed = serde_json::to_value(&store.settings).unwrap();
        committed["avatarPath"] = json!(avatar.to_string_lossy().into_owned());
        committed[config::PROFILE_RESTORE_MARKER] = json!(token.clone());
        fs::write(store.path(), serde_json::to_vec(&committed).unwrap()).unwrap();
        drop(store);

        let mut restarted = Store::open(temp.0.join("settings.json"), None).unwrap();
        // While the staging directory still exists a normal save must not drop
        // the only evidence that the restore already committed.
        assert_eq!(
            restarted.settings.other.get(config::PROFILE_RESTORE_MARKER),
            Some(&json!(token.clone()))
        );
        restarted.dirty = true;
        restarted.save().unwrap();
        assert_eq!(
            config::profile_restore_marker(restarted.path()).unwrap(),
            Some(token.clone())
        );

        cleanup_profile_staging(&mut restarted).unwrap();
        cleanup_imports(&restarted).unwrap();
        flush_save(&mut restarted);

        assert!(avatar.exists(), "committed restore asset was rolled back");
        assert!(action.exists(), "committed restore action was rolled back");
        assert!(!staging.exists(), "committed staging directory survived");
        assert_eq!(
            config::profile_restore_marker(restarted.path()).unwrap(),
            None,
            "the marker must be dropped once its staging directory is gone"
        );
    }

    /// `Store::save` is a no-op while clean; the cleanup's marker removal is
    /// flushed through an ordinary save.
    fn flush_save(store: &mut Store) {
        store.dirty = true;
        store.save().unwrap();
    }

    #[test]
    fn restore_rollback_preserves_files_that_existed_before_publication() {
        let temp = Temp::new("restore-preexisting");
        let (mut store, assets) = store(&temp);
        let staging = restore_staging(&assets, 1_700_000_000_000_000_002);
        fs::create_dir_all(store.action_dir()).unwrap();
        let avatar = import(&assets, "asset-1700000000000000003-2-0.png");
        let staged_avatar = staging.join("asset-0.bin");
        fs::write(&staged_avatar, b"staged").unwrap();
        profile_backup::record_publication(&staging, &staged_avatar, &avatar).unwrap();
        let action = store.action_dir().join("Dance.webm");
        fs::write(&action, b"user action").unwrap();
        let staged_action = staging.join("actions").join("Dance.webm");
        fs::create_dir_all(staged_action.parent().unwrap()).unwrap();
        fs::write(&staged_action, b"staged").unwrap();
        profile_backup::record_publication(&staging, &staged_action, &action).unwrap();

        cleanup_profile_staging(&mut store).unwrap();

        assert!(avatar.exists(), "pre-existing asset was rolled back");
        assert!(action.exists(), "pre-existing action was rolled back");
        assert!(!staging.exists(), "staging directory survived");
    }

    #[test]
    fn restore_rollback_rejects_journal_targets_outside_the_profile_directories() {
        let temp = Temp::new("restore-escape");
        let (mut store, assets) = store(&temp);
        let staging = restore_staging(&assets, 1_700_000_000_000_000_003);
        let staged = staging.join("asset-0.bin");
        fs::write(&staged, b"staged").unwrap();
        let victim = temp.0.join("outside.bin");
        fs::write(&victim, b"unrelated").unwrap();
        profile_backup::record_publication(&staging, &staged, &victim).unwrap();

        let error = cleanup_profile_staging(&mut store).unwrap_err().to_string();

        assert!(error.contains("恢复日志"), "{error}");
        assert!(victim.exists(), "journal escaped its profile directories");
        assert!(
            staging.exists(),
            "uncertain transaction must stay for retry"
        );
    }

    #[test]
    fn restore_rollback_refuses_a_reparse_action_directory() {
        let temp = Temp::new("restore-action-reparse");
        let (mut store, assets) = store(&temp);
        let target = temp.0.join("real-actions");
        fs::create_dir(&target).unwrap();
        let action_dir = store.action_dir();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&action_dir)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success(), "无法创建动作目录联接");

        let staging = restore_staging(&assets, 1_700_000_000_000_000_004);
        let avatar = assets.join("asset-1700000000000000005-3-0.png");
        journal_publish(&staging, &staging.join("asset-0.bin"), &avatar);

        let error = cleanup_profile_staging(&mut store).unwrap_err().to_string();

        assert!(error.contains("重解析点"), "{error}");
        assert!(avatar.exists(), "published asset was rolled back");
        assert!(
            staging.exists(),
            "uncertain transaction must stay for retry"
        );
    }
}
