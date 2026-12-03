use std::{
    fs,
    io::Write,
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
    if destination.is_dir() {
        return Ok(());
    }
    let backup = config::sibling(path, ".bak");
    let legacy = read_legacy(path, &backup)?;
    let stage = destination.with_extension("partial");
    if stage.try_exists()? {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::create_dir(&stage)?;
    let copy = || {
        copy_settings_sanitized(path, &stage)?;
        for asset in assets(&legacy) {
            let target = asset.target(&stage);
            match asset.source.try_exists() {
                Ok(true) => {
                    fs::copy(asset.source, &target).map_err(|error| {
                        format!("备份 {} 失败：{error}", asset.source.display())
                    })?;
                }
                // The previous version let a deleted import abort the takeover.
                // The snapshot simply leaves that optional field out, so a later
                // rollback never points the old version at a file it cannot use.
                Ok(false) => eprintln!(
                    "跳过缺失的旧版素材 {}：{}",
                    asset.key,
                    asset.source.display()
                ),
                Err(error) => {
                    return Err(
                        format!("检查旧版素材 {} 失败：{error}", asset.source.display()).into(),
                    )
                }
            };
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
) -> Result<PathBuf> {
    let original = snapshot(path);
    if !original.is_dir() {
        return Err(format!("找不到切换前备份 {}", original.display()).into());
    }
    let saved = original.join(path.file_name().unwrap());
    let backup = config::sibling(path, ".bak");
    let saved_backup = config::sibling(&saved, ".bak");
    let legacy = read_legacy(&saved, &saved_backup)?;
    let native = original.join(NATIVE);
    if !native.is_dir() {
        let stage = original.join("native-rollback.partial");
        if stage.try_exists()? {
            fs::remove_dir_all(&stage)?;
        }
        fs::create_dir(&stage)?;
        if let Err(error) = copy_settings_raw(path, &stage) {
            if let Err(cleanup) = fs::remove_dir_all(&stage) {
                eprintln!("清理 {} 失败：{cleanup}", stage.display());
            }
            return Err(error.into());
        }
        fs::rename(&stage, &native)?;
    }
    let launch_at_login = legacy.launch_at_login;
    for asset in assets(&legacy) {
        if asset.source.try_exists()? {
            continue;
        }
        if asset.source.parent() != path.parent() {
            return Err(format!(
                "找不到旧版素材 {}；备份位于 {}",
                asset.source.display(),
                asset.target(&original).display()
            )
            .into());
        }
        // Recreate missing app-owned imports without writing over external user files.
        restore(asset.source, &asset.target(&original))?;
    }
    let attempt = original.join("native-attempt.partial");
    if attempt.try_exists()? {
        fs::remove_dir_all(&attempt)?;
    }
    fs::create_dir(&attempt)?;
    if let Err(error) = copy_settings_raw(path, &attempt) {
        if let Err(cleanup) = fs::remove_dir_all(&attempt) {
            eprintln!("清理 {} 失败：{cleanup}", attempt.display());
        }
        return Err(error.into());
    }
    let restored = restore(path, &saved).and_then(|()| restore(&backup, &saved_backup));
    if let Err(error) = restored {
        return Err(undo(
            path,
            &backup,
            &attempt,
            format!("恢复切换前配置失败：{error}"),
        ));
    }
    if let Err(error) = apply_login(launch_at_login) {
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
    if let Err(error) = fs::remove_dir_all(&attempt) {
        eprintln!("清理 {} 失败：{error}", attempt.display());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let archive = original.with_extension(format!("{stamp}"));
    fs::rename(original, &archive)?;
    Ok(archive)
}

/// Restores the config and `.bak` exactly as they were before this attempt.
fn undo(path: &Path, backup: &Path, attempt: &Path, message: String) -> Box<dyn std::error::Error> {
    let settings = attempt.join(path.file_name().unwrap());
    let saved_backup = attempt.join(backup.file_name().unwrap());
    let restored = restore(path, &settings).and_then(|()| restore(backup, &saved_backup));
    if let Err(error) = fs::remove_dir_all(attempt) {
        eprintln!("清理 {} 失败：{error}", attempt.display());
    }
    match restored {
        Ok(()) => format!("{message}；已恢复回退前配置，可修复原因后重试 --rollback").into(),
        Err(error) => format!(
            "{message}；恢复回退前配置也失败：{error}；切换前快照仍在 {}，可重试 --rollback",
            attempt.parent().unwrap().display()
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

fn copy_settings_sanitized(path: &Path, destination: &Path) -> std::io::Result<()> {
    for candidate in [path.to_path_buf(), config::sibling(path, ".bak")] {
        if candidate.try_exists()? {
            copy_settings_file(
                &candidate,
                &destination.join(candidate.file_name().unwrap()),
            )?;
        }
    }
    Ok(())
}

/// Missing optional assets stay out of the snapshot so a later rollback never
/// restores a settings file that points at a file the backup does not contain.
fn copy_settings_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    let Ok(settings) = Settings::read(source) else {
        return fs::copy(source, destination).map(|_| ());
    };
    let mut missing = Vec::new();
    for asset in assets(&settings) {
        if !asset.source.try_exists()? {
            missing.push(asset.key);
        }
    }
    if missing.is_empty() {
        // Byte-for-byte restoration matters when nothing has to be repaired.
        return fs::copy(source, destination).map(|_| ());
    }
    let mut value: Value =
        serde_json::from_slice(&fs::read(source)?).map_err(std::io::Error::other)?;
    let object = value.as_object_mut().expect("settings are a JSON object");
    for key in missing {
        object.remove(key);
    }
    let mut file = fs::File::create(destination)?;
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
        let archive = rollback(&path, |enabled| {
            logins.push(enabled);
            Ok(())
        })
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
        let error = rollback(&path, |enabled| {
            logins.push(enabled);
            Err(std::io::Error::other("registry denied"))
        })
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
        assert!(!original.join("native-attempt.partial").exists());

        let archive = rollback(&path, |enabled| {
            logins.push(enabled);
            Ok(())
        })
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

        let error = rollback(&path, |_| Err(std::io::Error::other("registry denied"))).unwrap_err();
        assert!(error.to_string().contains("回退前配置"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert!(original.is_dir());
        assert!(!original.join("native-attempt.partial").exists());
    }

    #[test]
    fn rollback_does_not_recreate_a_deleted_external_asset() {
        let temp = Temp::new("deleted-external");
        let path = temp.settings();
        let outside = temp.0.join("elsewhere");
        fs::create_dir(&outside).unwrap();
        let avatar = outside.join("avatar.png");
        fs::write(&avatar, b"EXTERNAL").unwrap();
        write(&path, &json!({"avatarPath": avatar, "scale": 0.7}));
        capture(&path).unwrap();
        let snapshot = temp.0.join(SNAPSHOT);
        assert_eq!(fs::read(snapshot.join("avatar.png")).unwrap(), b"EXTERNAL");

        // The user deletes the external file after takeover.
        fs::remove_file(&avatar).unwrap();
        write(&path, &json!({"scale": 1.2}));

        let error = rollback(&path, |_| Ok(())).unwrap_err();
        assert!(
            error.to_string().contains(&avatar.display().to_string()),
            "{error}"
        );
        assert!(!avatar.exists());
        assert_eq!(Settings::read(&path).unwrap().scale, 1.2);
        assert!(snapshot.is_dir());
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

        rollback(&path, |enabled| {
            assert!(!enabled);
            Ok(())
        })
        .unwrap();

        assert_eq!(fs::read(&avatar).unwrap(), b"OLD-IMAGE");
        assert_eq!(
            Settings::read(&path).unwrap().avatar_path.as_deref(),
            Some(avatar.as_path())
        );
    }

    #[test]
    fn rollback_rejects_a_missing_external_asset_without_touching_config() {
        let temp = Temp::new("rollback-external");
        let path = temp.settings();
        let external = temp.0.join("elsewhere").join("avatar.png");
        let original = temp.0.join(SNAPSHOT);
        fs::create_dir(&original).unwrap();
        write(
            &original.join("settings.json"),
            &json!({"avatarPath": external, "scale": 0.5}),
        );
        fs::write(original.join("avatar.png"), b"OLD").unwrap();
        let native = json!({"scale": 1.3});
        write(&path, &native);

        let error = rollback(&path, |_| Ok(())).unwrap_err();
        assert!(
            error.to_string().contains(&external.display().to_string()),
            "{error}"
        );
        assert_eq!(Settings::read(&path).unwrap().scale, 1.3);
        assert!(original.is_dir());
        assert!(!temp.0.join("elsewhere").exists());
    }
}
