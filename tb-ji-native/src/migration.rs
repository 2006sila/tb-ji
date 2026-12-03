use std::{
    fs,
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use crate::{
    config::{self, Settings},
    Result,
};

const SNAPSHOT: &str = "before-native";
const NATIVE: &str = "native-before-rollback";
const NATIVE_STAGE: &str = "native-rollback-native.partial";
/// Published atomically after both live settings files are copied, so its
/// presence alone proves completeness.
const ATTEMPT: &str = "native-rollback-attempt";
/// Older builds wrote straight into this directory and could leave it partial.
const LEGACY_ATTEMPT: &str = "native-attempt.partial";
/// Staging name recognized by the startup snapshot scanner.
const ATTEMPT_STAGE: &str = "native-rollback-attempt.partial";
const DISCARDED_ATTEMPT: &str = "native-rollback-discarded";
/// Written into the snapshot once the live config and login slot are the legacy
/// version. Its presence makes a retry skip both and only finish cleanup.
const RESTORED: &str = "native-rollback-restored";
/// Profile-owned home for copies recovered from a snapshot. It lives next to
/// `settings.json` and outside `before-native`, so the restored legacy config
/// keeps working after the snapshot is renamed into the archive.
const RECOVERED: &str = "rollback-assets";
const RECOVERY_ID: &str = "rollback-recovery-id";

fn snapshot(path: &Path) -> PathBuf {
    path.with_file_name(SNAPSHOT)
}

struct Asset<'a> {
    key: &'static str,
    name: &'static str,
    source: &'a Path,
}

impl<'a> Asset<'a> {
    fn target(&self, directory: &Path) -> PathBuf {
        let mut target = directory.join(self.name);
        if let Some(extension) = self.source.extension() {
            target.set_extension(extension);
        }
        target
    }
}

fn assets<'a>(settings: &'a Settings) -> impl Iterator<Item = Asset<'a>> + 'a {
    [
        ("avatarPath", "avatar", settings.avatar_path.as_deref()),
        (
            "speechBackgroundImage",
            "speech-background",
            settings.speech_background_image.as_deref(),
        ),
        (
            "speechFontPath",
            "speech-font",
            settings.speech_font_path.as_deref(),
        ),
    ]
    .into_iter()
    .filter_map(|(key, name, source)| {
        Some(Asset {
            key,
            name,
            source: source?,
        })
    })
}

pub(super) fn capture(path: &Path) -> Result<()> {
    let destination = snapshot(path);
    // A completed restore can leave its marker in staging if publication failed.
    if destination.join(RESTORED).try_exists()? || staged_restore_complete(&destination) {
        return Err(
            "上一次回退尚未完成。请先重新运行原来的 --rollback 命令完成回退，再启动原生正式版。"
                .into(),
        );
    }
    if destination.is_dir() {
        return Ok(());
    }
    let backup = config::sibling(path, ".bak");
    let legacy = read_legacy(path, &backup)?;
    let main_exists = path.try_exists()?;
    let backup_exists = backup.try_exists()?;
    // The file the old version will actually load owns the unsuffixed copies;
    // a distinct reference in the other file gets a path-derived suffix.
    let effective_is_backup = Settings::read(path).is_err();
    let stage = destination.with_extension("partial");
    if stage.try_exists()? {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::create_dir(&stage)?;
    let copy = || {
        if main_exists {
            copy_settings_file(path, &stage, &legacy, !effective_is_backup)?;
        }
        if backup_exists {
            copy_settings_file(&backup, &stage, &legacy, effective_is_backup)?;
        }
        fs::rename(&stage, &destination)?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    if let Err(error) = copy() {
        if let Err(cleanup) = fs::remove_dir_all(&stage) {
            eprintln!("清理 {} 失败：{cleanup}", stage.display());
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn rollback(
    path: &Path,
    apply_login: impl FnOnce(bool) -> std::io::Result<()>,
    cleanup_shortcuts: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    let original = snapshot(path);
    if !original.is_dir() {
        return Err(format!("找不到切换前备份 {}", original.display()).into());
    }
    let attempt = original.join(ATTEMPT);
    let legacy_attempt = original.join(LEGACY_ATTEMPT);
    // The marker proves the live config and login slot are already the legacy
    // version, so a retry must leave both alone (they may have changed again
    // since) and only finish the cleanup and archive this attempt still owes.
    let marker_missing = !original.join(RESTORED).try_exists()?;
    if marker_missing && staged_restore_complete(&original) {
        // A previous attempt completed the live restore and the login slot but
        // could not publish its marker. Publish it now and leave the live files
        // alone, even though they may have changed since.
        publish_restored(&original).map_err(|error| {
            format!(
                "回退前配置和登录启动项此前已恢复，但记录回退阶段仍失败：{error}；当前设置和登录启动项均保持不变，修复原因后重试 --rollback 只会完成清理和归档"
            )
        })?;
    } else if marker_missing {
        let saved = original.join(path.file_name().unwrap());
        let backup = config::sibling(path, ".bak");
        let saved_backup = config::sibling(&saved, ".bak");
        // A fresh-profile takeover snapshotted an empty directory. Rolling that back
        // would archive the native config and delete the live files for no reason.
        if !saved.try_exists()? && !saved_backup.try_exists()? {
            return Err(format!(
                "切换前快照 {} 中没有旧版设置或备份，无法回退：首次接管时旧版没有可恢复的配置；当前文件和登录启动项均未改动",
                original.display()
            )
            .into());
        }
        let legacy = read_legacy(&saved, &saved_backup)?;
        let launch_at_login = legacy.launch_at_login;
        // Record the phase before touching the live config, the login slot, or
        // any recovered import: a marker I/O failure (for example an obstructed
        // staging path) must not follow a completed restore, because the retry
        // would otherwise treat the already restored files as native ones. The
        // handle stays open so completion is written to the same file.
        let staged = match stage_restored(&original) {
            Ok(file) => file,
            Err(error) => {
                return Err(format!(
                    "无法记录回退阶段（{}）：{error}；当前设置和登录启动项均未改动，修复原因后重试 --rollback",
                    staged_marker(&original).display()
                )
                .into())
            }
        };
        let native = original.join(NATIVE);
        let attempt_stage = original.join(ATTEMPT_STAGE);
        // A copy that died before its rename is not a published attempt; drop it so
        // the fresh copy below starts from an empty stage.
        if attempt_stage.try_exists()? {
            fs::remove_dir_all(&attempt_stage)?;
        }
        // Recover referenced imports before replacing either live configuration.
        // A retry only reuses the previous archive when both live files still
        // match the restored legacy files.
        let rewrites = prepare_assets(path, &original, &saved, &saved_backup, &legacy)?;
        let committed = native.is_dir()
            && live_matches(path, &saved, rewrites.main.as_deref())?
            && live_matches(&backup, &saved_backup, rewrites.backup.as_deref())?;
        if !committed {
            if attempt.is_dir() {
                // A published attempt is complete by construction.
                refresh_native(&original, &native, &attempt)?;
            } else if legacy_attempt.is_dir()
                && native.is_dir()
                && (restored_since(path, &saved, rewrites.main.as_deref(), &native)?
                    || restored_since(&backup, &saved_backup, rewrites.backup.as_deref(), &native)?)
            {
                // An older build started restoring live files after publishing
                // the complete native archive. Adopt that archive for undo.
                adopt_native(&original, &native, &attempt)?;
            } else {
                copy_attempt(path, &attempt, &attempt_stage)?;
                refresh_native(&original, &native, &attempt)?;
            }
            discard_legacy_attempt(&legacy_attempt)?;
            let restored =
                restore_settings(path, &saved, rewrites.main.as_deref()).and_then(|()| {
                    restore_settings(&backup, &saved_backup, rewrites.backup.as_deref())
                });
            if let Err(error) = restored {
                return Err(undo(
                    path,
                    &backup,
                    &attempt,
                    format!("恢复切换前配置失败：{error}"),
                ));
            }
        }
        if let Err(error) = apply_login(launch_at_login) {
            if committed {
                // The config is already the legacy version from the previous
                // attempt; keep it so a later retry does not archive native files
                // that no longer represent the live state.
                return Err(format!(
                    "回退前配置此前已恢复，但更新登录启动项仍失败：{error}；当前配置和快照均保持不变，可修复原因后重试 --rollback"
                )
                .into());
            }
            // Config is already the old version while the login slot still starts
            // the native build. Put the pre-attempt config back so both stay on the
            // version they had before this attempt, then allow a clean retry.
            return Err(undo(
                path,
                &backup,
                &attempt,
                format!("更新登录启动项失败：{error}"),
            ));
        }
        // Record the completed restore before the callback: a cleanup failure
        // keeps the snapshot, and the retry must not repeat the login write.
        if let Err(error) = mark_restored(staged, &original) {
            let consequence = if staged_restore_complete(&original) {
                "回退阶段已记录，重试 --rollback 只会完成清理和归档，不会改动当前设置或登录启动项"
            } else {
                "未能记录回退阶段，可修复原因后重试 --rollback"
            };
            return Err(format!(
                "回退前配置和登录启动项已恢复，但记录回退阶段失败：{error}；{consequence}；切换前快照仍在 {}",
                original.display()
            )
            .into());
        }
    }
    if let Err(error) = cleanup_shortcuts() {
        return Err(format!(
            "回退前配置和登录启动项已恢复，但清理原生版快捷方式失败：{error}；切换前快照仍在 {}，可修复原因后重试 --rollback",
            original.display()
        )
        .into());
    }
    discard_attempt(&attempt)?;
    discard_legacy_attempt(&legacy_attempt)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let archive = original.with_extension(format!("{stamp}"));
    fs::rename(&original, &archive).map_err(|error| {
        format!(
            "回退前配置和登录启动项已恢复，但保存回退记录失败：{error}；切换前快照仍在 {}，可修复原因后重试 --rollback",
            original.display()
        )
    })?;
    Ok(archive)
}

/// The staged phase marker. It is created and synced before any live file or
/// login change, so an unwritable staging path fails while nothing moved.
fn staged_marker(original: &Path) -> PathBuf {
    config::sibling(&original.join(RESTORED), ".tmp")
}

/// Whether an earlier attempt recorded that the live config and login slot are
/// already the legacy version but could not publish its marker.
fn staged_restore_complete(original: &Path) -> bool {
    fs::read(staged_marker(original)).is_ok_and(|bytes| bytes == b"restored")
}

fn stage_restored(original: &Path) -> io::Result<fs::File> {
    let mut file = fs::File::create(staged_marker(original))?;
    file.write_all(b"prepared")?;
    file.sync_all()?;
    Ok(file)
}

fn publish_restored(original: &Path) -> io::Result<()> {
    let marker = original.join(RESTORED);
    config::replace(&marker, &staged_marker(original), None)
}

/// Overwrites the staged note through the handle opened before the restore and
/// only then publishes the marker. A failed completion write or sync is
/// reported instead of publishing a note that still says `prepared`.
fn mark_restored(mut staged: fs::File, original: &Path) -> io::Result<()> {
    staged.seek(SeekFrom::Start(0))?;
    staged.write_all(b"restored")?;
    staged.sync_all()?;
    drop(staged);
    publish_restored(original)
}

struct Rewrites {
    main: Option<Vec<u8>>,
    backup: Option<Vec<u8>>,
}

/// Builds rewritten settings bytes only for files whose references had to move.
fn prepare_assets(
    path: &Path,
    original: &Path,
    saved: &Path,
    saved_backup: &Path,
    legacy: &Settings,
) -> Result<Rewrites> {
    let profile = path.parent().unwrap();
    let effective_is_backup = Settings::read(saved).is_err();
    Ok(Rewrites {
        main: prepare_file(original, profile, legacy, saved, !effective_is_backup)?,
        backup: prepare_file(original, profile, legacy, saved_backup, effective_is_backup)?,
    })
}

fn prepare_file(
    original: &Path,
    profile: &Path,
    legacy: &Settings,
    file: &Path,
    is_effective: bool,
) -> Result<Option<Vec<u8>>> {
    if !file.try_exists()? {
        return Ok(None);
    }
    let Ok(mut value) = serde_json::from_slice::<Value>(&fs::read(file)?) else {
        // An unreadable settings copy is restored byte-for-byte, as before.
        return Ok(None);
    };
    let Ok(settings) = Settings::read(file) else {
        return Ok(None);
    };
    let changed = {
        let Some(object) = value.as_object_mut() else {
            return Ok(None);
        };
        let mut changed = false;
        for asset in assets(&settings) {
            if asset.source.try_exists()? {
                continue;
            }
            let Some(copy) = recovery_copy(original, legacy, is_effective, &asset)? else {
                if is_effective {
                    return Err(format!(
                        "找不到旧版素材 {}；切换前快照 {} 中没有可用的副本，无法恢复回退前的设置。当前设置和登录启动项均未改动",
                        asset.source.display(),
                        original.display()
                    )
                    .into());
                }
                // A historical snapshot cannot prove that its single copy came
                // from this different backup reference, so keep the backup
                // usable by dropping the dangling optional field.
                object.remove(asset.key);
                eprintln!(
                    "回退备份中的旧版素材 {} 已缺失且没有副本，已从 {} 中移除：{}",
                    asset.key,
                    file.display(),
                    asset.source.display()
                );
                changed = true;
                continue;
            };
            if asset.source.parent() == Some(profile) {
                // Recreate missing app-owned imports without writing over
                // external user files.
                restore(&asset.source, &copy)?;
                continue;
            }
            let recovered_dir = recovery_directory(profile, original)?;
            fs::create_dir_all(&recovered_dir)?;
            let recovered = recovered_dir.join(copy.file_name().unwrap());
            restore(&recovered, &copy)?;
            object.insert(
                asset.key.to_string(),
                Value::String(recovered.to_string_lossy().into_owned()),
            );
            changed = true;
        }
        changed
    };
    if !changed {
        return Ok(None);
    }
    let mut writer = Vec::new();
    serde_json::to_writer_pretty(&mut writer, &value).map_err(io::Error::other)?;
    writer.push(b'\n');
    Ok(Some(writer))
}

fn recovery_directory(profile: &Path, snapshot: &Path) -> Result<PathBuf> {
    let marker = snapshot.join(RECOVERY_ID);
    let id = match fs::read_to_string(&marker) {
        Ok(id) => id.parse::<u128>()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let temp = config::sibling(&marker, ".tmp");
            fs::write(&temp, id.to_string())?;
            config::replace(&marker, &temp, None)?;
            id
        }
        Err(error) => return Err(error.into()),
    };
    Ok(profile.join(RECOVERED).join(id.to_string()))
}

fn recovery_copy(
    original: &Path,
    legacy: &Settings,
    is_effective: bool,
    asset: &Asset,
) -> io::Result<Option<PathBuf>> {
    let primary = asset.target(original);
    if is_effective || same_asset(legacy, asset.key, asset.source) {
        // The unsuffixed copy belongs to the effective file, or to a backup
        // entry that referenced the exact same source.
        if primary.try_exists()? {
            return Ok(Some(primary));
        }
    }
    let evidence = evidence_target(original, asset.name, asset.source);
    Ok(evidence.try_exists()?.then_some(evidence))
}

fn same_asset(settings: &Settings, key: &str, source: &Path) -> bool {
    assets(settings).any(|asset| asset.key == key && asset.source == source)
}

/// A path-derived suffix keeps a backup-only copy distinct from the effective
/// copy without storing another index file in the snapshot.
fn evidence_target(directory: &Path, name: &str, source: &Path) -> PathBuf {
    let mut file = format!("{name}-{:016x}", path_hash(source));
    if let Some(extension) = source.extension() {
        file.push('.');
        file.push_str(&extension.to_string_lossy());
    }
    directory.join(file)
}

fn path_hash(source: &Path) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in source.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The old build published the native archive before restoring any live file.
/// Use it on a retry only when a live file shows evidence of that restoration.
fn restored_since(
    live: &Path,
    saved: &Path,
    rewritten: Option<&[u8]>,
    native: &Path,
) -> io::Result<bool> {
    Ok(live_matches(live, saved, rewritten)?
        && !live_matches(live, &native.join(live.file_name().unwrap()), None)?)
}

fn refresh_native(original: &Path, native: &Path, attempt: &Path) -> io::Result<()> {
    publish(attempt, native, &original.join(NATIVE_STAGE))
}

/// Replaces a legacy partial attempt with the complete archive published before
/// the live config changed, so `undo` keeps the same evidence as a fresh attempt.
fn adopt_native(original: &Path, native: &Path, attempt: &Path) -> io::Result<()> {
    publish(native, attempt, &original.join(ATTEMPT_STAGE))
}

/// Copies the live settings files into a stage and only then publishes the
/// directory as `attempt` in one rename. A partial copy never becomes a valid
/// attempt, so a retry cannot mistake it for complete evidence.
fn copy_attempt(path: &Path, attempt: &Path, stage: &Path) -> io::Result<()> {
    fs::create_dir(stage)?;
    if let Err(error) = copy_settings_raw(path, stage) {
        cleanup_dir(stage);
        return Err(error);
    }
    fs::rename(stage, attempt)
}

fn publish(source: &Path, target: &Path, stage: &Path) -> io::Result<()> {
    if stage.try_exists()? {
        fs::remove_dir_all(stage)?;
    }
    fs::create_dir(stage)?;
    if let Err(error) = copy_settings_dir(source, stage) {
        cleanup_dir(stage);
        return Err(error);
    }
    if target.try_exists()? {
        fs::remove_dir_all(target)?;
    }
    fs::rename(stage, target)
}

fn copy_settings_dir(source: &Path, destination: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            fs::copy(entry.path(), destination.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn cleanup_dir(path: &Path) {
    if let Err(error) = fs::remove_dir_all(path) {
        eprintln!("清理 {} 失败：{error}", path.display());
    }
}

fn discard_attempt(path: &Path) -> io::Result<()> {
    if path.try_exists()? {
        // Stop treating it as complete before deleting any of its contents.
        let retired = path.with_file_name(DISCARDED_ATTEMPT);
        if retired.try_exists()? {
            fs::remove_dir_all(&retired)?;
        }
        fs::rename(path, &retired)?;
        cleanup_dir(&retired);
    }
    Ok(())
}

fn discard_legacy_attempt(path: &Path) -> io::Result<()> {
    if path.try_exists()? {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

fn live_matches(live: &Path, saved: &Path, rewritten: Option<&[u8]>) -> io::Result<bool> {
    let live = match fs::read(live) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if let Some(bytes) = rewritten {
        return Ok(live.as_deref() == Some(bytes));
    }
    let expected = match fs::read(saved) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(live == expected)
}

fn restore_settings(path: &Path, saved: &Path, rewritten: Option<&[u8]>) -> io::Result<()> {
    let Some(bytes) = rewritten else {
        return restore(path, saved);
    };
    let temp = config::sibling(path, ".tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    config::replace(path, &temp, None)
}

/// Restores the config and `.bak` exactly as they were before this attempt.
fn undo(path: &Path, backup: &Path, attempt: &Path, message: String) -> Box<dyn std::error::Error> {
    let settings = attempt.join(path.file_name().unwrap());
    let saved_backup = attempt.join(backup.file_name().unwrap());
    let restored = restore(path, &settings).and_then(|()| restore(backup, &saved_backup));
    match restored {
        Ok(()) => match discard_attempt(attempt) {
            Ok(()) => format!("{message}；已恢复回退前配置，可修复原因后重试 --rollback").into(),
            Err(error) => format!(
                "{message}；已恢复回退前配置，但清理临时备份失败：{error}；临时备份仍在 {}",
                attempt.display()
            )
            .into(),
        },
        Err(error) => format!(
            "{message}；恢复回退前配置也失败：{error}；完整备份仍在 {}，可重试 --rollback",
            attempt.display()
        )
        .into(),
    }
}

fn read_legacy(path: &Path, backup: &Path) -> Result<Settings> {
    match Settings::read(path) {
        Ok(settings) => Ok(settings),
        Err(error) if config::missing(&error) || error.is::<serde_json::Error>() => {
            match Settings::read(backup) {
                Ok(settings) => Ok(settings),
                Err(backup_error) if config::missing(&error) && config::missing(&backup_error) => {
                    Ok(Settings::default())
                }
                Err(backup_error) => Err(format!(
                    "{}: {error}；备份 {}: {backup_error}",
                    path.display(),
                    backup.display()
                )
                .into()),
            }
        }
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

fn copy_settings_raw(path: &Path, destination: &Path) -> std::io::Result<()> {
    for candidate in [path.to_path_buf(), config::sibling(path, ".bak")] {
        if candidate.try_exists()? {
            fs::copy(&candidate, destination.join(candidate.file_name().unwrap()))?;
        }
    }
    Ok(())
}

/// Missing optional assets stay out of the snapshot so a later rollback never
/// restores a settings file that points at a file the backup does not contain.
/// Copies for the effective file keep their original names; a distinct backup
/// reference gets a path-derived suffix so rollback never mixes the two.
fn copy_settings_file(
    source: &Path,
    directory: &Path,
    primary: &Settings,
    is_primary: bool,
) -> std::io::Result<()> {
    let destination = directory.join(source.file_name().unwrap());
    let Ok(settings) = Settings::read(source) else {
        return fs::copy(source, &destination).map(|_| ());
    };
    let mut missing = Vec::new();
    let mut present = Vec::new();
    for asset in assets(&settings) {
        match asset.source.try_exists() {
            Ok(true) => present.push(asset),
            Ok(false) => {
                missing.push(asset.key);
                eprintln!(
                    "跳过缺失的旧版素材 {}：{}",
                    asset.key,
                    asset.source.display()
                );
            }
            Err(error) => return Err(error),
        }
    }
    for asset in present {
        let target = if is_primary {
            asset.target(directory)
        } else if same_asset(primary, asset.key, asset.source) {
            continue;
        } else {
            evidence_target(directory, asset.name, asset.source)
        };
        fs::copy(asset.source, &target).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("备份 {} 失败：{error}", asset.source.display()),
            )
        })?;
    }
    if missing.is_empty() {
        // Byte-for-byte restoration matters when nothing has to be repaired.
        return fs::copy(source, &destination).map(|_| ());
    }
    let mut value: Value =
        serde_json::from_slice(&fs::read(source)?).map_err(std::io::Error::other)?;
    let object = value.as_object_mut().expect("settings are a JSON object");
    for key in missing {
        object.remove(key);
    }
    let mut file = fs::File::create(&destination)?;
    serde_json::to_writer_pretty(&mut file, &value).map_err(std::io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// Clears optional asset references whose files no longer exist.
///
/// The caller persists the changed store and shows the returned labels so the
/// user knows an old import was dropped instead of silently failing later.
pub(super) fn clear_missing_assets(
    settings: &mut Settings,
) -> Result<Vec<(&'static str, PathBuf)>> {
    let mut removed = Vec::new();
    for (label, asset) in [
        ("头像", &mut settings.avatar_path),
        ("气泡背景", &mut settings.speech_background_image),
        ("气泡字体", &mut settings.speech_font_path),
    ] {
        let Some(source) = asset.clone() else {
            continue;
        };
        if !source.try_exists()? {
            removed.push((label, source));
            *asset = None;
        }
    }
    Ok(removed)
}

fn restore(path: &Path, saved: &Path) -> std::io::Result<()> {
    if saved.try_exists()? {
        let temp = config::sibling(path, ".tmp");
        fs::copy(saved, &temp)?;
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        config::replace(path, &temp, None)?;
    } else if path.try_exists()? {
        // The current version was already archived. A fresh profile originally has no file.
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use serde_json::json;

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "tb-ji-migration-{}-{label}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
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

    fn write(path: &Path, value: &Value) {
        fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }

    #[test]
    fn capture_keeps_missing_optional_assets_out_of_the_snapshot() {
        let temp = Temp::new("missing-assets");
        let path = temp.settings();
        let background = temp.0.join("background.png");
        fs::write(&background, b"PNG").unwrap();
        write(
            &path,
            &json!({
                "scale": 0.9,
                "avatarPath": temp.0.join("deleted-avatar.png"),
                "speechBackgroundImage": background,
                "speechFontPath": temp.0.join("deleted-font.ttf"),
            }),
        );

        // A missing optional import degrades capture instead of aborting takeover.
        capture(&path).unwrap();

        let snapshot = temp.0.join(SNAPSHOT);
        let raw: Value =
            serde_json::from_slice(&fs::read(snapshot.join("settings.json")).unwrap()).unwrap();
        assert!(raw.get("avatarPath").is_none());
        assert!(raw.get("speechFontPath").is_none());
        assert_eq!(raw["scale"], json!(0.9));
        let saved = Settings::read(&snapshot.join("settings.json")).unwrap();
        assert_eq!(saved.avatar_path, None);
        assert_eq!(saved.speech_font_path, None);
        assert_eq!(
            saved.speech_background_image.as_deref(),
            Some(background.as_path())
        );
        assert!(!snapshot.join("avatar.png").exists());
        assert!(!snapshot.join("speech-font.ttf").exists());
        assert_eq!(
            fs::read(snapshot.join("speech-background.png")).unwrap(),
            b"PNG"
        );

        // Repeating capture after a successful one is a no-op.
        capture(&path).unwrap();
    }

    #[test]
    fn capture_refuses_a_snapshot_whose_restore_was_recorded() {
        let temp = Temp::new("capture-guard");
        let path = temp.settings();
        write(&path, &json!({"scale": 0.9}));
        let snapshot = temp.0.join(SNAPSHOT);
        fs::create_dir(&snapshot).unwrap();
        // A completed restore whose marker could not be published still blocks
        // a fresh takeover.
        fs::write(snapshot.join("native-rollback-restored.tmp"), b"restored").unwrap();
        let error = capture(&path).unwrap_err();
        assert!(error.to_string().contains("尚未完成"), "{error}");

        // A note that only records the preparation is not a completed restore.
        fs::write(snapshot.join("native-rollback-restored.tmp"), b"prepared").unwrap();
        capture(&path).unwrap();

        // The published marker blocks as before.
        fs::remove_file(snapshot.join("native-rollback-restored.tmp")).unwrap();
        fs::write(snapshot.join(RESTORED), b"prepared").unwrap();
        let error = capture(&path).unwrap_err();
        assert!(error.to_string().contains("尚未完成"), "{error}");
    }

    #[test]
    fn capture_sanitizes_the_backup_copy_too() {
        let temp = Temp::new("missing-in-backup");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        write(&path, &json!({"scale": 0.8}));
        write(
            &backup,
            &json!({
                "scale": 0.7,
                "avatarPath": temp.0.join("deleted-avatar.png"),
            }),
        );

        capture(&path).unwrap();

        let snapshot = temp.0.join(SNAPSHOT);
        let raw: Value =
            serde_json::from_slice(&fs::read(snapshot.join("settings.json.bak")).unwrap()).unwrap();
        assert!(raw.get("avatarPath").is_none());
        assert_eq!(raw["scale"], json!(0.7));
    }

    #[test]
    fn capture_preserves_the_legacy_bytes_when_nothing_is_missing() {
        let temp = Temp::new("byte-exact");
        let path = temp.settings();
        let avatar = temp.0.join("avatar.png");
        fs::write(&avatar, b"IMG").unwrap();
        let settings = json!({
            "scale": 0.8,
            "avatarPath": avatar,
            "legacyMarker": "unchanged",
        });
        let bytes = serde_json::to_vec(&settings).unwrap();
        fs::write(&path, &bytes).unwrap();

        capture(&path).unwrap();

        let snapshot = temp.0.join(SNAPSHOT);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(snapshot.join("settings.json")).unwrap(), bytes);
        assert_eq!(fs::read(snapshot.join("avatar.png")).unwrap(), b"IMG");
    }

    #[test]
    fn rollback_after_degraded_capture_restores_no_dangling_reference() {
        let temp = Temp::new("degraded-rollback");
        let path = temp.settings();
        let background = temp.0.join("background.png");
        fs::write(&background, b"BG").unwrap();
        write(
            &path,
            &json!({
                "scale": 0.6,
                "avatarPath": temp.0.join("deleted-avatar.png"),
                "speechBackgroundImage": background,
                "launchAtLogin": true,
            }),
        );
        capture(&path).unwrap();

        // Native use changes the live file after takeover.
        write(&path, &json!({"scale": 1.1}));

        let mut logins = Vec::new();
        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(logins, [true]);
        let restored = Settings::read(&path).unwrap();
        assert_eq!(restored.scale, 0.6);
        assert_eq!(restored.avatar_path, None);
        assert_eq!(
            restored.speech_background_image.as_deref(),
            Some(background.as_path())
        );
        assert!(archive.join(NATIVE).join("settings.json").is_file());
    }

    #[test]
    fn login_failure_keeps_native_config_and_a_retry_completes() {
        let temp = Temp::new("rollback-retry");
        let path = temp.settings();
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": true, "legacyMarker": "old"}),
        );
        let backup = config::sibling(&path, ".bak");
        let native = serde_json::to_vec(&json!({
            "scale": 1.4,
            "launchAtLogin": false,
            "nativeMarker": "current",
            "avatarPath": temp.0.join("native-gone.png"),
        }))
        .unwrap();
        let native_backup = serde_json::to_vec(&json!({
            "scale": 1.3,
            "speechBackgroundImage": temp.0.join("backup-gone.png"),
        }))
        .unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(&backup, &native_backup).unwrap();

        let mut logins = Vec::new();
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Err(std::io::Error::other("registry denied"))
            },
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("登录启动项"), "{error}");
        assert!(error.to_string().contains("重试"), "{error}");
        assert_eq!(logins, [true]);
        // Partial failure leaves the native config and the snapshot in place,
        // and the unresolved references come back byte-for-byte.
        let live = Settings::read(&path).unwrap();
        assert_eq!(live.scale, 1.4);
        assert_eq!(
            live.other.get("nativeMarker"),
            Some(&Value::String("current".into()))
        );
        assert_eq!(fs::read(&path).unwrap(), native);
        assert_eq!(fs::read(&backup).unwrap(), native_backup);
        assert_eq!(
            fs::read(original.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert_eq!(
            fs::read(original.join(NATIVE).join("settings.json.bak")).unwrap(),
            native_backup
        );
        assert!(original.is_dir());
        assert!(!original.join(ATTEMPT).exists());
        // The login write failed before the phase marker, so the retry repeats
        // the restore and login instead of skipping them.
        assert!(!original.join(RESTORED).exists());

        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(logins, [true, true]);
        let restored = Settings::read(&path).unwrap();
        assert_eq!(restored.scale, 0.5);
        assert_eq!(
            restored.other.get("legacyMarker"),
            Some(&Value::String("old".into()))
        );
        assert!(!original.exists());
        assert!(archive.is_dir());
        assert!(archive.join(NATIVE).join("settings.json").is_file());
    }

    #[test]
    fn cleanup_failure_retry_preserves_changed_live_settings_and_archive() {
        let temp = Temp::new("cleanup-retry");
        let path = temp.settings();
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": true, "legacyMarker": "old"}),
        );
        let native = serde_json::to_vec(&json!({
            "scale": 1.4,
            "nativeMarker": "current",
        }))
        .unwrap();
        fs::write(&path, &native).unwrap();

        let mut logins = Vec::new();
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Err("开始菜单快捷方式被占用".into()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("快捷方式"), "{error}");
        assert!(error.to_string().contains("重试"), "{error}");
        assert_eq!(logins, [true]);
        // The phase marker exists before the callback, so the failed cleanup
        // leaves a retry that does not touch settings or login again.
        assert!(original.join(RESTORED).is_file());
        assert_eq!(Settings::read(&path).unwrap().scale, 0.5);

        // The user changes the restored legacy config after the failed cleanup.
        let changed = serde_json::to_vec(&json!({
            "scale": 0.7,
            "launchAtLogin": false,
            "legacyMarker": "changed-after-failure",
        }))
        .unwrap();
        fs::write(&path, &changed).unwrap();

        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();

        // Only cleanup and archiving ran: no second login write and the live
        // config keeps the change made after the failure.
        assert_eq!(logins, [true]);
        assert_eq!(fs::read(&path).unwrap(), changed);
        // The archive is still the native capture from the first attempt.
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert!(archive.join(RESTORED).is_file());
        assert!(!archive.join(ATTEMPT).exists());
        assert!(!original.exists());
    }

    #[test]
    fn retry_after_a_committed_restore_does_not_bring_native_settings_back() {
        let temp = Temp::new("committed-retry");
        let path = temp.settings();
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        let legacy = serde_json::to_vec(&json!({"scale": 0.5, "launchAtLogin": true})).unwrap();
        fs::write(original.join("settings.json"), &legacy).unwrap();
        fs::create_dir(original.join(NATIVE)).unwrap();
        let native = serde_json::to_vec(&json!({"scale": 1.4, "launchAtLogin": false})).unwrap();
        fs::write(original.join(NATIVE).join("settings.json"), &native).unwrap();
        // A previous attempt restored the legacy config but could not archive it.
        fs::write(&path, &legacy).unwrap();

        let error = rollback(
            &path,
            |_| Err(std::io::Error::other("registry denied")),
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("回退前配置"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert!(original.is_dir());
        assert!(!original.join(ATTEMPT).exists());

        // The retry keeps the already committed legacy config and archives the
        // native files captured before the first attempt instead of the live
        // legacy bytes.
        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert!(!original.exists());
    }

    #[test]
    fn rollback_recovers_a_deleted_external_asset_from_the_snapshot() {
        let temp = Temp::new("deleted-external");
        let path = temp.settings();
        let outside = temp.0.join("elsewhere");
        fs::create_dir(&outside).unwrap();
        let avatar = outside.join("avatar.png");
        fs::write(&avatar, b"EXTERNAL").unwrap();
        write(
            &path,
            &json!({"avatarPath": avatar, "scale": 0.7, "legacyMarker": "kept"}),
        );
        capture(&path).unwrap();
        let snapshot = temp.0.join(SNAPSHOT);
        assert_eq!(fs::read(snapshot.join("avatar.png")).unwrap(), b"EXTERNAL");

        // The user deletes the external file after takeover.
        fs::remove_file(&avatar).unwrap();
        write(&path, &json!({"scale": 1.2}));

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        let recovered = recovery_directory(&temp.0, &archive)
            .unwrap()
            .join("avatar.png");
        assert!(!avatar.exists());
        assert_eq!(fs::read(&recovered).unwrap(), b"EXTERNAL");
        let restored = Settings::read(&path).unwrap();
        assert_eq!(restored.scale, 0.7);
        assert_eq!(
            restored.other.get("legacyMarker"),
            Some(&Value::String("kept".into()))
        );
        assert_eq!(restored.avatar_path.as_deref(), Some(recovered.as_path()));
        assert!(!snapshot.exists());
        assert!(archive.join(NATIVE).join("settings.json").is_file());

        fs::write(&avatar, b"REPLACEMENT").unwrap();
        write(&path, &json!({"avatarPath": avatar, "scale": 0.8}));
        capture(&path).unwrap();
        fs::remove_file(&avatar).unwrap();
        write(&path, &json!({"scale": 1.3}));

        let second_archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        let second = recovery_directory(&temp.0, &second_archive)
            .unwrap()
            .join("avatar.png");
        assert_ne!(recovered, second);
        assert_eq!(fs::read(&recovered).unwrap(), b"EXTERNAL");
        assert_eq!(fs::read(&second).unwrap(), b"REPLACEMENT");
    }

    #[test]
    fn clearing_missing_assets_leaves_present_references_alone() {
        let temp = Temp::new("clear-missing");
        let present = temp.0.join("background.png");
        fs::write(&present, b"BG").unwrap();
        let missing = temp.0.join("gone.png");
        let mut settings = Settings::default();
        settings.avatar_path = Some(missing.clone());
        settings.speech_background_image = Some(present.clone());

        let removed = clear_missing_assets(&mut settings).unwrap();

        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].0, "头像");
        assert_eq!(removed[0].1, missing);
        assert_eq!(settings.avatar_path, None);
        assert_eq!(
            settings.speech_background_image.as_deref(),
            Some(present.as_path())
        );
        assert_eq!(settings.speech_font_path, None);
    }

    #[test]
    fn rollback_restores_missing_app_owned_imports() {
        let temp = Temp::new("rollback-import");
        let path = temp.settings();
        let avatar = temp.0.join("avatar.png");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"avatarPath": avatar, "launchAtLogin": false}),
        );
        fs::write(original.join("avatar.png"), b"OLD-IMAGE").unwrap();
        write(&path, &json!({"scale": 1.2}));

        rollback(
            &path,
            |enabled| {
                assert!(!enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();

        assert_eq!(fs::read(&avatar).unwrap(), b"OLD-IMAGE");
        assert_eq!(
            Settings::read(&path).unwrap().avatar_path.as_deref(),
            Some(avatar.as_path())
        );
    }

    #[test]
    fn rollback_recovers_a_historical_external_asset_from_the_snapshot() {
        let temp = Temp::new("rollback-external");
        let path = temp.settings();
        let external = temp.0.join("elsewhere").join("avatar.png");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"avatarPath": external, "scale": 0.5, "legacyMarker": "old"}),
        );
        fs::write(original.join("avatar.png"), b"OLD").unwrap();
        write(&path, &json!({"scale": 1.3}));

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        let recovered = recovery_directory(&temp.0, &archive)
            .unwrap()
            .join("avatar.png");
        assert!(!external.exists());
        assert_eq!(fs::read(&recovered).unwrap(), b"OLD");
        let restored = Settings::read(&path).unwrap();
        assert_eq!(restored.scale, 0.5);
        assert_eq!(
            restored.other.get("legacyMarker"),
            Some(&Value::String("old".into()))
        );
        assert_eq!(restored.avatar_path.as_deref(), Some(recovered.as_path()));
        assert!(!original.exists());
        assert!(archive.join(NATIVE).join("settings.json").is_file());
    }

    #[test]
    fn rollback_recovers_distinct_main_and_backup_assets_without_mixing() {
        let temp = Temp::new("distinct-backup");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let outside = temp.0.join("elsewhere");
        fs::create_dir(&outside).unwrap();
        let first = outside.join("first.png");
        let second = outside.join("second.png");
        fs::write(&first, b"FIRST").unwrap();
        fs::write(&second, b"SECOND").unwrap();
        write(
            &path,
            &json!({"avatarPath": first, "scale": 0.6, "mainMarker": "m"}),
        );
        write(
            &backup,
            &json!({"avatarPath": second, "scale": 0.4, "backupMarker": "b"}),
        );
        capture(&path).unwrap();

        let snapshot = temp.0.join(SNAPSHOT);
        assert_eq!(fs::read(snapshot.join("avatar.png")).unwrap(), b"FIRST");
        let second_copy = evidence_target(&snapshot, "avatar", &second);
        assert_eq!(fs::read(&second_copy).unwrap(), b"SECOND");

        // Both external imports disappear after takeover.
        fs::remove_file(&first).unwrap();
        fs::remove_file(&second).unwrap();
        write(&path, &json!({"scale": 1.4}));
        write(&backup, &json!({"scale": 1.2}));

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        let recovered_dir = recovery_directory(&temp.0, &archive).unwrap();
        let recovered_main = recovered_dir.join("avatar.png");
        let recovered_backup = recovered_dir.join(second_copy.file_name().unwrap());
        assert_eq!(fs::read(&recovered_main).unwrap(), b"FIRST");
        assert_eq!(fs::read(&recovered_backup).unwrap(), b"SECOND");
        let main = Settings::read(&path).unwrap();
        assert_eq!(main.avatar_path.as_deref(), Some(recovered_main.as_path()));
        assert_eq!(
            main.other.get("mainMarker"),
            Some(&Value::String("m".into()))
        );
        let old = Settings::read(&backup).unwrap();
        assert_eq!(old.avatar_path.as_deref(), Some(recovered_backup.as_path()));
        assert_eq!(old.scale, 0.4);
        assert_eq!(
            old.other.get("backupMarker"),
            Some(&Value::String("b".into()))
        );
        assert!(!first.exists());
        assert!(!second.exists());
        assert!(archive.join(NATIVE).join("settings.json").is_file());
    }

    #[test]
    fn rollback_refuses_a_missing_required_copy_without_touching_current_settings() {
        let temp = Temp::new("missing-required");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let external = temp.0.join("elsewhere").join("avatar.png");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"avatarPath": external, "scale": 0.5, "launchAtLogin": true}),
        );
        let native = serde_json::to_vec(&json!({"scale": 1.3})).unwrap();
        let native_backup = serde_json::to_vec(&json!({"scale": 1.2})).unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(&backup, &native_backup).unwrap();

        let mut logins = Vec::new();
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains(&external.display().to_string()),
            "{error}"
        );
        assert!(error.to_string().contains("副本"), "{error}");
        // Failure happens before the login slot or live settings change.
        assert!(logins.is_empty());
        assert_eq!(fs::read(&path).unwrap(), native);
        assert_eq!(fs::read(&backup).unwrap(), native_backup);
        assert!(original.is_dir());
        assert!(!original.join(NATIVE).exists());
        assert!(!original.join(ATTEMPT).exists());
        assert!(!external.exists());
    }

    #[test]
    fn rollback_keeps_a_historical_backup_usable_without_borrowing_other_bytes() {
        let temp = Temp::new("historical-backup");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        let missing = temp.0.join("elsewhere").join("different.png");
        write(
            &original.join("settings.json"),
            &json!({"avatarPath": temp.0.join("elsewhere").join("primary.png"), "scale": 0.5}),
        );
        write(
            &original.join("settings.json.bak"),
            &json!({"avatarPath": missing, "scale": 0.4, "backupMarker": "keep"}),
        );
        fs::write(original.join("avatar.png"), b"PRIMARY").unwrap();
        write(&path, &json!({"scale": 1.3}));
        write(&backup, &json!({"scale": 1.2}));

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        let recovered_dir = recovery_directory(&temp.0, &archive).unwrap();
        let recovered = recovered_dir.join("avatar.png");
        assert_eq!(fs::read(&recovered).unwrap(), b"PRIMARY");
        assert_eq!(
            Settings::read(&path).unwrap().avatar_path.as_deref(),
            Some(recovered.as_path())
        );
        let old = Settings::read(&backup).unwrap();
        // A 0.5 snapshot only holds the effective copy, so the different
        // backup reference is dropped instead of pointing at the wrong bytes.
        assert_eq!(old.avatar_path, None);
        assert_eq!(old.scale, 0.4);
        assert_eq!(
            old.other.get("backupMarker"),
            Some(&Value::String("keep".into()))
        );
        assert!(!missing.exists());
        assert!(!recovered_dir.join("different.png").exists());
    }

    #[test]
    fn retry_archives_native_settings_changed_after_a_failed_attempt() {
        let temp = Temp::new("retry-changes");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": true}),
        );
        write(&path, &json!({"scale": 1.4, "nativeMarker": "before"}));
        write(&backup, &json!({"scale": 1.3}));

        let error = rollback(
            &path,
            |_| Err(std::io::Error::other("registry denied")),
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("重试"), "{error}");
        assert_eq!(Settings::read(&path).unwrap().scale, 1.4);

        // The user keeps using the native build between attempts.
        let changed = serde_json::to_vec(&json!({
            "scale": 1.6,
            "nativeMarker": "after-failure",
            "speechFontName": "changed",
        }))
        .unwrap();
        let changed_backup =
            serde_json::to_vec(&json!({"scale": 1.5, "backupMarker": "new"})).unwrap();
        fs::write(&path, &changed).unwrap();
        fs::write(&backup, &changed_backup).unwrap();

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            changed
        );
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json.bak")).unwrap(),
            changed_backup
        );
        assert_eq!(Settings::read(&path).unwrap().scale, 0.5);
        assert!(!original.exists());
    }

    #[test]
    fn obstructed_phase_marker_stops_before_any_live_change() {
        let temp = Temp::new("obstructed-marker");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": true, "legacyMarker": "old"}),
        );
        let native = serde_json::to_vec(&json!({"scale": 1.4, "nativeMarker": "before"})).unwrap();
        let native_backup = serde_json::to_vec(&json!({"scale": 1.3})).unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(&backup, &native_backup).unwrap();
        // A directory on the staging path makes the phase marker unwritable.
        let obstruction = original.join("native-rollback-restored.tmp");
        fs::create_dir(&obstruction).unwrap();

        let mut logins = Vec::new();
        let mut cleanups = 0;
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || {
                cleanups += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("记录回退阶段"), "{error}");
        assert!(error.to_string().contains("未改动"), "{error}");
        // The marker is prepared before the config, the login slot, the native
        // archive, and the shortcut cleanup are touched.
        assert!(logins.is_empty());
        assert_eq!(cleanups, 0);
        assert_eq!(fs::read(&path).unwrap(), native);
        assert_eq!(fs::read(&backup).unwrap(), native_backup);
        assert!(original.is_dir());
        assert!(!original.join(NATIVE).exists());
        assert!(!original.join(ATTEMPT).exists());
        assert!(!original.join(RESTORED).exists());

        // The user keeps using the native build and changes its settings.
        let changed = serde_json::to_vec(&json!({
            "scale": 1.6,
            "nativeMarker": "after-failure",
        }))
        .unwrap();
        fs::write(&path, &changed).unwrap();
        fs::remove_dir(&obstruction).unwrap();

        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || {
                cleanups += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(logins, [true]);
        assert_eq!(cleanups, 1);
        // The retry archives the native settings the live profile had when it
        // finally ran and restores the snapshot instead of overwriting them.
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            changed
        );
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json.bak")).unwrap(),
            native_backup
        );
        assert!(archive.join(RESTORED).is_file());
        let restored = Settings::read(&path).unwrap();
        assert_eq!(restored.scale, 0.5);
        assert_eq!(
            restored.other.get("legacyMarker"),
            Some(&Value::String("old".into()))
        );
        assert!(!original.exists());
    }

    #[test]
    fn failed_marker_publish_keeps_a_retry_from_repeating_the_restore() {
        let temp = Temp::new("staged-restore");
        let path = temp.settings();
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        let legacy = serde_json::to_vec(&json!({
            "scale": 0.5,
            "launchAtLogin": true,
            "legacyMarker": "old",
        }))
        .unwrap();
        fs::write(original.join("settings.json"), &legacy).unwrap();
        let native = serde_json::to_vec(&json!({"scale": 1.4, "nativeMarker": "current"})).unwrap();
        fs::write(&path, &native).unwrap();

        let mut logins = Vec::new();
        // The login slot is the last live write before the marker is published,
        // so occupying the marker path here forces exactly that failure.
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                fs::create_dir(original.join(RESTORED)).unwrap();
                Ok(())
            },
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("记录回退阶段"), "{error}");
        assert!(error.to_string().contains("只会完成清理和归档"), "{error}");
        assert_eq!(logins, [true]);
        assert_eq!(fs::read(&path).unwrap(), legacy);
        // The staged note records the completed restore even though publishing
        // the marker itself failed.
        assert_eq!(
            fs::read(original.join("native-rollback-restored.tmp")).unwrap(),
            b"restored"
        );

        // The user edits the restored legacy config instead of retrying at once.
        let edited = serde_json::to_vec(&json!({
            "scale": 0.7,
            "legacyMarker": "edited-after-failure",
        }))
        .unwrap();
        fs::write(&path, &edited).unwrap();
        fs::remove_dir(original.join(RESTORED)).unwrap();

        let mut cleanups = 0;
        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || {
                cleanups += 1;
                Ok(())
            },
        )
        .unwrap();
        // Neither settings nor login are touched again; the archive still holds
        // the native capture from before the first attempt.
        assert_eq!(logins, [true]);
        assert_eq!(cleanups, 1);
        assert_eq!(fs::read(&path).unwrap(), edited);
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert!(archive.join(RESTORED).is_file());
        assert!(!original.exists());
    }

    #[test]
    fn retry_replaces_a_legacy_partial_attempt_with_a_complete_copy() {
        let temp = Temp::new("legacy-partial-attempt");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": true}),
        );
        write(&original.join("settings.json.bak"), &json!({"scale": 0.4}));
        let native = serde_json::to_vec(&json!({"scale": 1.4, "nativeMarker": "live"})).unwrap();
        let native_backup = serde_json::to_vec(&json!({"scale": 1.3})).unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(&backup, &native_backup).unwrap();
        // A failed older rollback may have left an archive that predates
        // both current native files.
        let stale = original.join(NATIVE);
        fs::create_dir(&stale).unwrap();
        write(&stale.join("settings.json"), &json!({"scale": 1.1}));
        write(&stale.join("settings.json.bak"), &json!({"scale": 1.0}));
        // An older build wrote in place and stopped after the first of the two
        // settings files, so the attempt lacks the live backup.
        fs::create_dir(original.join(LEGACY_ATTEMPT)).unwrap();
        fs::write(original.join(LEGACY_ATTEMPT).join("settings.json"), &native).unwrap();
        // An interrupted copy from the new build also leaves only a stage.
        let stage = original.join(ATTEMPT_STAGE);
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("settings.json"), b"incomplete write").unwrap();

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json.bak")).unwrap(),
            native_backup
        );
        assert_eq!(Settings::read(&path).unwrap().scale, 0.5);
        assert_eq!(
            fs::read(&backup).unwrap(),
            serde_json::to_vec(&json!({"scale": 0.4})).unwrap()
        );
        assert!(!archive.join(ATTEMPT_STAGE).exists());
        assert!(!archive.join(ATTEMPT).exists());
        assert!(!archive.join(DISCARDED_ATTEMPT).exists());
        assert!(!original.exists());
    }

    #[test]
    fn retry_reuses_a_published_attempt_with_only_the_main_file() {
        let temp = Temp::new("published-no-backup");
        let path = temp.settings();
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": false}),
        );
        let native = serde_json::to_vec(&json!({"scale": 1.4})).unwrap();
        fs::write(&path, &native).unwrap();
        // The live profile legitimately had no backup, so the published one-file
        // attempt is complete evidence and must not be recopied or rejected.
        fs::create_dir(original.join(ATTEMPT)).unwrap();
        fs::write(original.join(ATTEMPT).join("settings.json"), &native).unwrap();

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert!(!archive.join(NATIVE).join("settings.json.bak").exists());
        assert_eq!(Settings::read(&path).unwrap().scale, 0.5);
        assert!(!config::sibling(&path, ".bak").exists());
        assert!(!original.exists());
    }

    #[test]
    fn retry_reuses_a_published_attempt_even_after_live_gained_a_backup() {
        let temp = Temp::new("published-attempt-complete");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"scale": 0.5, "launchAtLogin": false}),
        );
        let native = serde_json::to_vec(&json!({"scale": 1.4})).unwrap();
        fs::write(&path, &native).unwrap();
        // The atomic attempt was published when only settings.json existed, so
        // its single file is complete evidence regardless of the backup that
        // appeared live afterwards.
        fs::create_dir(original.join(ATTEMPT)).unwrap();
        fs::write(original.join(ATTEMPT).join("settings.json"), &native).unwrap();
        fs::write(
            &backup,
            &serde_json::to_vec(&json!({"scale": 1.3})).unwrap(),
        )
        .unwrap();

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert!(!archive.join(NATIVE).join("settings.json.bak").exists());
        assert_eq!(Settings::read(&path).unwrap().scale, 0.5);
        assert!(!backup.exists());
        assert!(!original.exists());
    }

    #[test]
    fn retry_finishes_an_interrupted_restore_from_the_published_native_copy() {
        let temp = Temp::new("interrupted-restore");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        let legacy = serde_json::to_vec(&json!({
            "scale": 0.5,
            "launchAtLogin": true,
            "legacyMarker": "old",
        }))
        .unwrap();
        let legacy_backup = serde_json::to_vec(&json!({"scale": 0.4})).unwrap();
        fs::write(original.join("settings.json"), &legacy).unwrap();
        fs::write(original.join("settings.json.bak"), &legacy_backup).unwrap();
        let native = serde_json::to_vec(&json!({"scale": 1.4, "nativeMarker": "current"})).unwrap();
        let native_backup = serde_json::to_vec(&json!({"scale": 1.3})).unwrap();
        // `native` was published atomically before the live config changed.
        fs::create_dir(original.join(NATIVE)).unwrap();
        fs::write(original.join(NATIVE).join("settings.json"), &native).unwrap();
        fs::write(
            original.join(NATIVE).join("settings.json.bak"),
            &native_backup,
        )
        .unwrap();
        // The older attempt only got as far as the main file.
        fs::create_dir(original.join(LEGACY_ATTEMPT)).unwrap();
        fs::write(original.join(LEGACY_ATTEMPT).join("settings.json"), &native).unwrap();
        // The previous run restored settings.json and then stopped before .bak.
        fs::write(&path, &legacy).unwrap();
        fs::write(&backup, &native_backup).unwrap();

        let archive = rollback(&path, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json")).unwrap(),
            native
        );
        assert_eq!(
            fs::read(archive.join(NATIVE).join("settings.json.bak")).unwrap(),
            native_backup
        );
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert_eq!(fs::read(&backup).unwrap(), legacy_backup);
        assert!(!original.exists());
    }

    #[test]
    fn rollback_refuses_an_empty_snapshot_without_touching_files_or_login() {
        let temp = Temp::new("empty-snapshot");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        // 0.5 snapshotted an empty directory when --production first started
        // with neither a legacy settings file nor its backup.
        fs::create_dir(&original).unwrap();
        let native = serde_json::to_vec(&json!({"scale": 1.4, "launchAtLogin": false})).unwrap();
        let native_backup =
            serde_json::to_vec(&json!({"scale": 1.2, "launchAtLogin": false})).unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(&backup, &native_backup).unwrap();

        let mut logins = Vec::new();
        let error = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("没有旧版设置或备份"), "{error}");
        assert!(error.to_string().contains("未改动"), "{error}");
        // Refusal happens before the login startup entry is touched.
        assert!(logins.is_empty());
        assert_eq!(fs::read(&path).unwrap(), native);
        assert_eq!(fs::read(&backup).unwrap(), native_backup);
        assert!(original.is_dir());
        assert!(!original.join(NATIVE).exists());
        assert!(!original.join(ATTEMPT).exists());
    }

    #[test]
    fn rollback_accepts_a_backup_only_snapshot() {
        let temp = Temp::new("backup-only");
        let path = temp.settings();
        let backup = config::sibling(&path, ".bak");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        let legacy = serde_json::to_vec(&json!({
            "scale": 0.42,
            "launchAtLogin": true,
            "legacyMarker": "backup-only",
        }))
        .unwrap();
        fs::write(original.join("settings.json.bak"), &legacy).unwrap();
        let native = serde_json::to_vec(&json!({"scale": 1.4, "launchAtLogin": false})).unwrap();
        fs::write(&path, &native).unwrap();
        fs::write(
            &backup,
            &serde_json::to_vec(&json!({"scale": 1.3})).unwrap(),
        )
        .unwrap();

        let mut logins = Vec::new();
        let archive = rollback(
            &path,
            |enabled| {
                logins.push(enabled);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();

        // A legacy profile that only had a backup is still restorable.
        assert_eq!(logins, [true]);
        assert!(!path.exists());
        assert_eq!(fs::read(&backup).unwrap(), legacy);
        let restored = Settings::read(&backup).unwrap();
        assert_eq!(restored.scale, 0.42);
        assert_eq!(
            restored.other.get("legacyMarker"),
            Some(&Value::String("backup-only".into()))
        );
        assert_eq!(fs::read(archive.join("settings.json.bak")).unwrap(), legacy);
        assert!(archive.join(NATIVE).join("settings.json").is_file());
    }
}
