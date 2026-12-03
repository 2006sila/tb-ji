use std::{ffi::OsStr, path::PathBuf};

use windows::{
    core::{Interface, HSTRING},
    Data::Xml::Dom::XmlDocument,
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{
            Com::StructuredStorage::{PropVariantClear, PROPVARIANT},
            Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER},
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

const APP_ID: &str = "com.tbji.desktop-pet.native";
const SHORTCUT: &str = "TB 姬桌宠.lnk";

pub(super) struct Notifier {
    toast: ToastNotifier,
}

impl Notifier {
    pub(super) fn new() -> crate::Result<Self> {
        install_identity()?;
        let toast = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))
            .map_err(|error| format!("创建 Windows 通知器：{error}"))?;
        Ok(Self { toast })
    }

    pub(super) fn notify(&self, title: &str, message: &str) -> crate::Result<()> {
        let content = XmlDocument::new()?;
        content.LoadXml(&HSTRING::from(
            r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#,
        ))?;
        let text = content.GetElementsByTagName(&HSTRING::from("text"))?;
        text.Item(0)?.SetInnerText(&HSTRING::from(title))?;
        text.Item(1)?.SetInnerText(&HSTRING::from(message))?;
        let toast = ToastNotification::CreateToastNotification(&content)
            .map_err(|error| format!("创建 Windows 通知：{error}"))?;
        self.toast
            .Show(&toast)
            .map_err(|error| format!("提交 Windows 通知：{error}"))?;
        Ok(())
    }
}

/// A portable build has no package identity. Windows files the toast in history
/// without a banner unless the AUMID has display metadata and a Start-menu
/// shortcut carrying `System.AppUserModel.ID`.
fn install_identity() -> crate::Result<()> {
    let executable = std::env::current_exe()?;
    let key = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    crate::startup::set_value(&key, "DisplayName", OsStr::new(TRAY_TITLE))?;
    crate::startup::set_value(&key, "IconUri", executable.as_os_str())?;
    crate::startup::set_value(&key, "IconBackgroundColor", OsStr::new("FFDDDDDD"))?;
    let shortcut = shortcut_path()?;
    create_shortcut(&shortcut, &executable)?;
    Ok(())
}

fn shortcut_path() -> crate::Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").ok_or("APPDATA 未设置")?;
    Ok(PathBuf::from(appdata).join(format!(r"Microsoft\Windows\Start Menu\Programs\{SHORTCUT}")))
}

fn create_shortcut(path: &PathBuf, executable: &PathBuf) -> crate::Result<()> {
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
    if std::env::args_os().any(|argument| argument == "--production") {
        unsafe { link.SetArguments(&HSTRING::from("--production")) }
            .map_err(|error| format!("设置通知快捷方式参数：{error}"))?;
    }
    unsafe { link.SetIconLocation(&target, 0) }
        .map_err(|error| format!("设置通知快捷方式图标：{error}"))?;
    let store: IPropertyStore = link.cast()?;
    let mut variant = PROPVARIANT::default();
    let app_id = unsafe { SHStrDupW(&HSTRING::from(APP_ID)) }?;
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
