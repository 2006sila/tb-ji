use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

use windows::{
    core::{Interface, HSTRING},
    Data::Xml::Dom::{XmlDocument, XmlElement},
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{
            Com::StructuredStorage::{PropVariantClear, PROPVARIANT},
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM,
            },
            Variant::VT_LPWSTR,
        },
        UI::{
            Shell::PropertiesSystem::IPropertyStore,
            Shell::{IShellLinkW, SHStrDupW, ShellLink},
        },
    },
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
};

use super::TRAY_TITLE;

const PRODUCTION_APP_ID: &str = "com.tbji.desktop-pet.native";
const TRIAL_APP_ID: &str = "com.tbji.desktop-pet.native.trial";
const PRODUCTION_SHORTCUT: &str = "TB 姬桌宠.lnk";
const PRODUCTION_FALLBACK_SHORTCUT: &str = "TB 姬桌宠 (2).lnk";
const TRIAL_SHORTCUT: &str = "TB 姬桌宠 试用.lnk";
const TRIAL_FALLBACK_SHORTCUT: &str = "TB 姬桌宠 试用 (2).lnk";
const TRIAL_DISPLAY_NAME: &str = "TB 姬桌宠 试用";

#[derive(Clone, Copy)]
pub(crate) enum NotificationIcon {
    FocusEnd,
    BreakEnd,
    RecycleDone,
    RecycleWarning,
    Test,
}

impl NotificationIcon {
    fn asset(self) -> (&'static str, &'static [u8]) {
        macro_rules! asset {
            ($file:literal) => {
                (
                    $file,
                    include_bytes!(concat!("../../assets/notifications/", $file)),
                )
            };
        }
        match self {
            Self::FocusEnd => asset!("notify-focus-end.png"),
            Self::BreakEnd => asset!("notify-break-end.png"),
            Self::RecycleDone => asset!("notify-recycle-done.png"),
            Self::RecycleWarning => asset!("notify-recycle-warning.png"),
            Self::Test => asset!("notify-test.png"),
        }
    }
}

/// A portable build has no package identity. Windows files the toast in history
/// without a banner unless the AUMID has display metadata and a Start-menu
/// shortcut carrying `System.AppUserModel.ID`. Trial and production must own
/// separate identities so a trial toast cannot rewrite production's shortcut.
/// A shortcut name already holding someone else's file is never overwritten;
/// the fallback name is used instead.
pub(super) struct Identity {
    app_id: &'static str,
    display_name: &'static str,
    shortcut: &'static str,
    fallback_shortcut: &'static str,
    arguments: OsString,
}

impl Identity {
    pub(super) fn new(production: bool, settings: &Path) -> Self {
        if production {
            Self {
                app_id: PRODUCTION_APP_ID,
                display_name: TRAY_TITLE,
                shortcut: PRODUCTION_SHORTCUT,
                fallback_shortcut: PRODUCTION_FALLBACK_SHORTCUT,
                arguments: OsString::from("--production"),
            }
        } else {
            let mut arguments = OsString::from("--settings \"");
            arguments.push(settings.as_os_str());
            arguments.push("\"");
            Self {
                app_id: TRIAL_APP_ID,
                display_name: TRIAL_DISPLAY_NAME,
                shortcut: TRIAL_SHORTCUT,
                fallback_shortcut: TRIAL_FALLBACK_SHORTCUT,
                // Reuse the settings file, but never replay a one-shot import.
                arguments,
            }
        }
    }
}

pub(super) struct Notifier {
    toast: ToastNotifier,
    icons: PathBuf,
}

impl Notifier {
    pub(super) fn new(identity: &Identity) -> crate::Result<Self> {
        install_identity(identity)?;
        let toast =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(identity.app_id))
                .map_err(|error| format!("创建 Windows 通知器：{error}"))?;
        let appdata = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA 未设置")?;
        let icons = PathBuf::from(appdata)
            .join(identity.app_id)
            .join("notification-icons");
        Ok(Self { toast, icons })
    }

    pub(super) fn notify(
        &self,
        icon: NotificationIcon,
        title: &str,
        message: &str,
    ) -> crate::Result<()> {
        let path = cache_icon(&self.icons, icon)
            .map_err(|error| format!("准备 Windows 通知图标：{error}"))?;
        let content = toast_content(&file_uri(&path)?, title, message)?;
        let toast = ToastNotification::CreateToastNotification(&content)
            .map_err(|error| format!("创建 Windows 通知：{error}"))?;
        self.toast
            .Show(&toast)
            .map_err(|error| format!("提交 Windows 通知：{error}"))?;
        Ok(())
    }
}

fn cache_icon(directory: &Path, icon: NotificationIcon) -> crate::Result<PathBuf> {
    let (name, bytes) = icon.asset();
    let target = directory.join(name);
    match fs::read(&target) {
        Ok(previous) if previous == bytes => return Ok(target),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir_all(directory)?;
    let staged = crate::config::sibling(&target, &format!(".{}.tmp", std::process::id()));
    fs::write(&staged, bytes)?;
    crate::config::replace(&target, &staged, None)?;
    Ok(target)
}

fn file_uri(path: &Path) -> crate::Result<HSTRING> {
    use windows_sys::Win32::UI::Shell::UrlCreateFromPathW;

    let input = HSTRING::from(path.as_os_str());
    // INTERNET_MAX_URL_LENGTH, including room for the terminating NUL.
    let mut output = [0u16; 2084];
    let mut len = output.len() as u32;
    let hr = unsafe { UrlCreateFromPathW(input.as_ptr(), output.as_mut_ptr(), &mut len, 0) };
    windows::core::HRESULT(hr)
        .ok()
        .map_err(|error| format!("转换通知图标路径 {}：{error}", path.display()))?;
    Ok(HSTRING::from_wide(&output[..len as usize]))
}

fn toast_content(uri: &HSTRING, title: &str, message: &str) -> crate::Result<XmlDocument> {
    let content = XmlDocument::new()?;
    content.LoadXml(&HSTRING::from(concat!(
        r#"<toast><visual><binding template="ToastGeneric">"#,
        r#"<image placement="appLogoOverride"/><text/><text/>"#,
        "</binding></visual></toast>"
    )))?;
    let image: XmlElement = content
        .GetElementsByTagName(&HSTRING::from("image"))?
        .Item(0)?
        .cast()?;
    image.SetAttribute(&HSTRING::from("src"), uri)?;
    let text = content.GetElementsByTagName(&HSTRING::from("text"))?;
    text.Item(0)?.SetInnerText(&HSTRING::from(title))?;
    text.Item(1)?.SetInnerText(&HSTRING::from(message))?;
    Ok(content)
}

fn install_identity(identity: &Identity) -> crate::Result<()> {
    let executable = std::env::current_exe()?;
    let key = format!(r"Software\Classes\AppUserModelId\{}", identity.app_id);
    crate::startup::set_value(&key, "DisplayName", OsStr::new(identity.display_name))?;
    crate::startup::set_value(&key, "IconUri", executable.as_os_str())?;
    crate::startup::set_value(&key, "IconBackgroundColor", OsStr::new("FFDDDDDD"))?;
    let primary = shortcut_path(identity.shortcut)?;
    let fallback = shortcut_path(identity.fallback_shortcut)?;
    place_shortcut(
        identity,
        [primary.as_path(), fallback.as_path()],
        &executable,
    )
}

/// Updates our existing shortcut, or uses the first available name.
fn place_shortcut(identity: &Identity, paths: [&Path; 2], executable: &Path) -> crate::Result<()> {
    let mut available = None;
    for path in paths {
        let occupied = path
            .try_exists()
            .map_err(|error| format!("检查开始菜单通知快捷方式 {}：{error}", path.display()))?;
        if !occupied {
            available.get_or_insert(path);
        } else if shortcut_has_app_id(path, identity.app_id)? {
            return create_shortcut(identity, path, executable);
        }
    }
    if let Some(path) = available {
        return create_shortcut(identity, path, executable);
    }
    Err(format!(
        "开始菜单通知快捷方式 {} 和 {} 均已被其他程序占用",
        paths[0].display(),
        paths[1].display()
    )
    .into())
}

fn shortcut_path(name: &str) -> crate::Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").ok_or("APPDATA 未设置")?;
    Ok(PathBuf::from(appdata).join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}")))
}

fn create_shortcut(identity: &Identity, path: &Path, executable: &Path) -> crate::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let link: IShellLinkW = unsafe {
        CoCreateInstance(
            &ShellLink,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|error| format!("创建开始菜单快捷方式：{error}"))?;
    let target = HSTRING::from(executable.as_os_str());
    unsafe { link.SetPath(&target) }.map_err(|error| format!("设置通知快捷方式目标：{error}"))?;
    if let Some(directory) = executable.parent() {
        let directory = HSTRING::from(directory.as_os_str());
        unsafe { link.SetWorkingDirectory(&directory) }
            .map_err(|error| format!("设置通知快捷方式工作目录：{error}"))?;
    }
    unsafe { link.SetArguments(&HSTRING::from(identity.arguments.as_os_str())) }
        .map_err(|error| format!("设置通知快捷方式参数：{error}"))?;
    unsafe { link.SetIconLocation(&target, 0) }
        .map_err(|error| format!("设置通知快捷方式图标：{error}"))?;
    let store: IPropertyStore = link.cast()?;
    let mut variant = PROPVARIANT::default();
    let app_id = unsafe { SHStrDupW(&HSTRING::from(identity.app_id)) }?;
    unsafe {
        let value = &mut *variant.Anonymous.Anonymous;
        value.vt = VT_LPWSTR;
        value.Anonymous.pwszVal = app_id;
    }
    let set = unsafe { store.SetValue(&PKEY_AppUserModel_ID, &variant) };
    let clear = unsafe { PropVariantClear(&mut variant) };
    set.map_err(|error| format!("设置通知快捷方式 AUMID：{error}"))?;
    clear?;
    unsafe { store.Commit() }.map_err(|error| format!("保存通知快捷方式属性：{error}"))?;
    let file: IPersistFile = link.cast()?;
    unsafe { file.Save(&HSTRING::from(path.as_os_str()), true) }
        .map_err(|error| format!("写入开始菜单快捷方式：{error}"))?;
    Ok(())
}

/// Removes the production Start-menu shortcuts after a successful rollback.
///
/// Rollback runs before the tray and notification identity are installed, so
/// COM is initialized here. Both the primary and the collision fallback names
/// are checked, but only a shortcut carrying the production AUMID is removed; a
/// missing shortcut is already clean, while trial, manually created, and
/// older-version shortcuts with the same names keep their bytes.
pub(crate) fn remove_production_notification_shortcut() -> crate::Result<()> {
    let primary = shortcut_path(PRODUCTION_SHORTCUT)?;
    let fallback = shortcut_path(PRODUCTION_FALLBACK_SHORTCUT)?;
    remove_owned_shortcuts([primary.as_path(), fallback.as_path()], PRODUCTION_APP_ID)
}

fn remove_owned_shortcuts(paths: [&Path; 2], app_id: &str) -> crate::Result<()> {
    let primary = remove_shortcut_if_owned(paths[0], app_id);
    let fallback = remove_shortcut_if_owned(paths[1], app_id);
    primary.and(fallback)
}

fn remove_shortcut_if_owned(path: &Path, app_id: &str) -> crate::Result<()> {
    if !path
        .try_exists()
        .map_err(|error| format!("检查开始菜单通知快捷方式 {}：{error}", path.display()))?
    {
        return Ok(());
    }
    let _com = ComInit::new()?;
    if !shortcut_has_app_id(path, app_id)? {
        return Ok(());
    }
    std::fs::remove_file(path)
        .map_err(|error| format!("删除开始菜单通知快捷方式 {}：{error}", path.display()))?;
    Ok(())
}

struct ComInit;

impl ComInit {
    fn new() -> crate::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|error| format!("初始化 COM 以清理通知快捷方式：{error}"))?;
        Ok(Self)
    }
}

impl Drop for ComInit {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn shortcut_has_app_id(path: &Path, app_id: &str) -> crate::Result<bool> {
    let link: IShellLinkW = unsafe {
        CoCreateInstance(
            &ShellLink,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|error| format!("打开开始菜单快捷方式：{error}"))?;
    let file: IPersistFile = link.cast()?;
    unsafe { file.Load(&HSTRING::from(path.as_os_str()), STGM(0)) }
        .map_err(|error| format!("读取开始菜单快捷方式 {}：{error}", path.display()))?;
    let store: IPropertyStore = link.cast()?;
    let mut property = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }
        .map_err(|error| format!("读取通知快捷方式 AUMID：{error}"))?;
    let owned = unsafe {
        let value = &*property.Anonymous.Anonymous;
        value.vt == VT_LPWSTR
            && !value.Anonymous.pwszVal.is_null()
            && value
                .Anonymous
                .pwszVal
                .as_wide()
                .iter()
                .copied()
                .eq(app_id.encode_utf16())
    };
    unsafe { PropVariantClear(&mut property) }
        .map_err(|error| format!("释放通知快捷方式属性：{error}"))?;
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str =
        r"C:\Users\Test User\AppData\Roaming\com.tbji.desktop-pet.native\settings.json";

    #[test]
    fn toast_reads_the_selected_icon_from_a_local_file_uri() {
        let _com = ComInit::new().unwrap();
        let directory = temp_directory("通知 icons #&");
        let icons = [
            NotificationIcon::FocusEnd,
            NotificationIcon::BreakEnd,
            NotificationIcon::RecycleDone,
            NotificationIcon::RecycleWarning,
            NotificationIcon::Test,
        ];
        let mut seen = std::collections::HashSet::new();
        for icon in icons {
            let path = cache_icon(&directory, icon).unwrap();
            assert!(seen.insert(path.clone()));
            assert_eq!(fs::read(&path).unwrap(), icon.asset().1);
            let uri = file_uri(&path).unwrap();
            let content = toast_content(&uri, "专注 & 休息", "回收 < 30 项").unwrap();
            let image: XmlElement = content
                .GetElementsByTagName(&HSTRING::from("image"))
                .unwrap()
                .Item(0)
                .unwrap()
                .cast()
                .unwrap();
            assert_eq!(image.GetAttribute(&HSTRING::from("src")).unwrap(), uri);
            let uri = uri.to_string_lossy();
            assert!(uri.starts_with("file:///"), "{uri}");
            assert!(uri.contains("%20icons%20%23"), "{uri}");
            assert!(uri.ends_with(icon.asset().0), "{uri}");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn production_and_trial_keep_separate_notification_identities() {
        let production = Identity::new(true, Path::new(SETTINGS));
        let trial = Identity::new(false, Path::new(SETTINGS));
        assert_eq!(production.app_id, "com.tbji.desktop-pet.native");
        assert_eq!(production.shortcut, "TB 姬桌宠.lnk");
        assert_eq!(production.fallback_shortcut, "TB 姬桌宠 (2).lnk");
        assert_eq!(production.display_name, TRAY_TITLE);
        assert_eq!(trial.app_id, "com.tbji.desktop-pet.native.trial");
        assert_eq!(trial.shortcut, "TB 姬桌宠 试用.lnk");
        assert_eq!(trial.fallback_shortcut, "TB 姬桌宠 试用 (2).lnk");
        assert_eq!(trial.display_name, "TB 姬桌宠 试用");
    }

    #[test]
    fn production_shortcut_only_launches_production() {
        let production = Identity::new(true, Path::new(SETTINGS));
        assert_eq!(production.arguments, OsString::from("--production"));
    }

    #[test]
    fn trial_shortcut_reuses_settings_without_replaying_import() {
        let settings =
            r"C:\Users\测试 用户\AppData\Roaming\com.tbji.desktop-pet.native\settings.json";
        let trial = Identity::new(false, Path::new(settings));
        assert_eq!(
            trial.arguments,
            OsString::from(format!("--settings \"{settings}\""))
        );
    }

    #[test]
    fn owned_shortcut_is_updated_and_foreign_shortcuts_are_preserved() {
        let _com = ComInit::new().unwrap();
        let directory = temp_directory("shortcut-place");
        let production = Identity::new(true, Path::new(SETTINGS));
        let primary = directory.join(PRODUCTION_SHORTCUT);
        let fallback = directory.join(PRODUCTION_FALLBACK_SHORTCUT);
        let paths = [primary.as_path(), fallback.as_path()];
        let first = directory.join("first.exe");
        let second = directory.join("second.exe");

        // A free primary name receives our shortcut without a fallback.
        place_shortcut(&production, paths, &first).unwrap();
        assert!(shortcut_has_app_id(&primary, PRODUCTION_APP_ID).unwrap());
        assert!(!fallback.exists());

        // Our own shortcut is rewritten in place, not treated as a collision.
        let updated = Identity {
            app_id: PRODUCTION_APP_ID,
            display_name: TRAY_TITLE,
            shortcut: PRODUCTION_SHORTCUT,
            fallback_shortcut: PRODUCTION_FALLBACK_SHORTCUT,
            arguments: OsString::from("--production --updated"),
        };
        place_shortcut(&updated, paths, &second).unwrap();
        assert_eq!(shortcut_arguments(&primary), "--production --updated");
        assert!(shortcut_has_app_id(&primary, PRODUCTION_APP_ID).unwrap());
        assert!(!fallback.exists());

        // A same-name file belonging to the user or an older version is kept
        // byte for byte, and our shortcut lands on the fallback name.
        std::fs::remove_file(&primary).unwrap();
        save_link_without_app_id(&primary, &directory.join("legacy.exe"));
        let preserved = std::fs::read(&primary).unwrap();
        place_shortcut(&production, paths, &first).unwrap();
        assert_eq!(std::fs::read(&primary).unwrap(), preserved);
        assert!(shortcut_has_app_id(&fallback, PRODUCTION_APP_ID).unwrap());

        std::fs::remove_file(&primary).unwrap();
        place_shortcut(&updated, paths, &second).unwrap();
        assert_eq!(shortcut_arguments(&fallback), "--production --updated");
        assert!(!primary.exists());
        save_link_without_app_id(&primary, &directory.join("legacy.exe"));
        let preserved = std::fs::read(&primary).unwrap();

        // With both names taken by foreign files, installation fails instead of
        // overwriting either one.
        std::fs::remove_file(&fallback).unwrap();
        save_link_without_app_id(&fallback, &directory.join("user.exe"));
        let preserved_fallback = std::fs::read(&fallback).unwrap();
        let error = place_shortcut(&production, paths, &first).unwrap_err();
        assert!(error.to_string().contains("已被其他程序占用"));
        assert_eq!(std::fs::read(&primary).unwrap(), preserved);
        assert_eq!(std::fs::read(&fallback).unwrap(), preserved_fallback);

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn trial_shortcut_honours_the_same_collision_policy() {
        let _com = ComInit::new().unwrap();
        let directory = temp_directory("shortcut-trial-place");
        let production = Identity::new(true, Path::new(SETTINGS));
        let trial = Identity::new(false, Path::new(SETTINGS));
        let primary = directory.join(TRIAL_SHORTCUT);
        let fallback = directory.join(TRIAL_FALLBACK_SHORTCUT);
        let paths = [primary.as_path(), fallback.as_path()];
        let executable = directory.join("tb-ji.exe");

        // A shortcut carrying another AUMID is foreign to the trial identity.
        create_shortcut(&production, &primary, &executable).unwrap();
        let preserved = std::fs::read(&primary).unwrap();
        place_shortcut(&trial, paths, &executable).unwrap();
        assert_eq!(std::fs::read(&primary).unwrap(), preserved);
        assert!(shortcut_has_app_id(&fallback, TRIAL_APP_ID).unwrap());

        // Its own fallback shortcut is reused instead of colliding with itself.
        place_shortcut(&trial, paths, &executable).unwrap();
        assert!(shortcut_has_app_id(&fallback, TRIAL_APP_ID).unwrap());

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn removes_owned_production_shortcuts_from_both_names() {
        let _com = ComInit::new().unwrap();
        let directory = temp_directory("shortcut-cleanup");
        let executable = std::env::current_exe().unwrap();
        let production = Identity::new(true, Path::new(SETTINGS));
        let trial = Identity::new(false, Path::new(SETTINGS));
        let primary = directory.join(PRODUCTION_SHORTCUT);
        let fallback = directory.join(PRODUCTION_FALLBACK_SHORTCUT);
        let paths = [primary.as_path(), fallback.as_path()];

        create_shortcut(&production, &primary, &executable).unwrap();
        create_shortcut(&production, &fallback, &executable).unwrap();
        remove_owned_shortcuts(paths, PRODUCTION_APP_ID).unwrap();
        assert!(!primary.exists());
        assert!(!fallback.exists());

        create_shortcut(&trial, &primary, &executable).unwrap();
        save_link_without_app_id(&fallback, &executable);
        let preserved = std::fs::read(&fallback).unwrap();
        remove_owned_shortcuts(paths, PRODUCTION_APP_ID).unwrap();
        assert!(primary.exists());
        assert_eq!(std::fs::read(&fallback).unwrap(), preserved);

        let missing = directory.join("missing.lnk");
        let missing_fallback = directory.join("missing-fallback.lnk");
        remove_owned_shortcuts(
            [missing.as_path(), missing_fallback.as_path()],
            PRODUCTION_APP_ID,
        )
        .unwrap();

        std::fs::remove_dir_all(&directory).unwrap();
    }

    fn temp_directory(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("tbji-{label}-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        directory
    }

    fn shortcut_arguments(path: &Path) -> String {
        use std::os::windows::ffi::OsStringExt;

        let link: IShellLinkW = unsafe {
            CoCreateInstance(
                &ShellLink,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .unwrap();
        let file: IPersistFile = link.cast().unwrap();
        unsafe { file.Load(&HSTRING::from(path.as_os_str()), STGM(0)) }.unwrap();
        let mut arguments = [0u16; 260];
        unsafe { link.GetArguments(&mut arguments) }.unwrap();
        let length = arguments
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(arguments.len());
        OsString::from_wide(&arguments[..length])
            .to_string_lossy()
            .into_owned()
    }

    fn save_link_without_app_id(path: &Path, executable: &Path) {
        let link: IShellLinkW = unsafe {
            CoCreateInstance(
                &ShellLink,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .unwrap();
        unsafe { link.SetPath(&HSTRING::from(executable.as_os_str())) }.unwrap();
        let file: IPersistFile = link.cast().unwrap();
        unsafe { file.Save(&HSTRING::from(path.as_os_str()), true) }.unwrap();
    }
}
