use std::{
    ffi::{OsStr, OsString},
    io, mem,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR},
    System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    },
};

use crate::window::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "TBJiPet";
const MAX_RUN_CHARS: usize = 260;

pub(super) fn sync(enabled: bool) -> io::Result<()> {
    let command = if enabled {
        Some(command_for(
            &std::env::current_exe()?,
            "--production --autostart",
        )?)
    } else {
        None
    };
    update(RUN_KEY, VALUE_NAME, command.as_deref())
}

pub(super) fn sync_legacy(enabled: bool, executable: &Path) -> io::Result<()> {
    let command = if enabled {
        Some(command_for(executable, "--autostart")?)
    } else {
        None
    };
    update(RUN_KEY, VALUE_NAME, command.as_deref())
}

fn command_for(exe: &Path, arguments: &str) -> io::Result<OsString> {
    let mut command = OsString::from("\"");
    command.push(exe.as_os_str());
    command.push("\" ");
    command.push(arguments);
    let chars = command.encode_wide().count();
    if chars > MAX_RUN_CHARS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("开机自启命令行超过 {MAX_RUN_CHARS} 个字符"),
        ));
    }
    Ok(command)
}

fn update(subkey: &str, value_name: &str, command: Option<&OsStr>) -> io::Result<()> {
    match command {
        Some(command) => set_value(subkey, value_name, command),
        None => delete_value(subkey, value_name),
    }
}

pub(super) fn set_value(subkey: &str, value_name: &str, value: &OsStr) -> io::Result<()> {
    let subkey = wide(subkey);
    let value_name = wide(value_name);
    let data: Vec<u16> = value.encode_wide().chain([0]).collect();
    let mut key = ptr::null_mut();
    check(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            ptr::null(),
            &mut key,
            ptr::null_mut(),
        )
    })?;
    let code = unsafe {
        RegSetValueExW(
            key,
            value_name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            (data.len() * mem::size_of::<u16>()) as u32,
        )
    };
    unsafe { RegCloseKey(key) };
    check(code)
}

fn delete_value(subkey: &str, value_name: &str) -> io::Result<()> {
    let subkey = wide(subkey);
    let mut key = ptr::null_mut();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(opened)?;
    let value_name = wide(value_name);
    let code = unsafe { RegDeleteValueW(key, value_name.as_ptr()) };
    unsafe { RegCloseKey(key) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(code)
}

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows_sys::Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{RegDeleteKeyW, RegGetValueW, RRF_NOEXPAND, RRF_RT_REG_SZ},
    };

    use super::*;

    struct TempKey(String);

    impl TempKey {
        fn new(label: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let subkey = format!(
                r"Software\TBJiNativeStartupTest-{}-{}-{label}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let _ = delete_key(&subkey);
            Self(subkey)
        }
    }

    impl Drop for TempKey {
        fn drop(&mut self) {
            let _ = update(&self.0, VALUE_NAME, None);
            let _ = delete_key(&self.0);
        }
    }

    fn read(subkey: &str) -> Option<String> {
        let subkey = wide(subkey);
        let value_name = wide(VALUE_NAME);
        let mut data = [0u16; MAX_RUN_CHARS + 1];
        let mut bytes = (data.len() * mem::size_of::<u16>()) as u32;
        let mut kind = 0;
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_SZ | RRF_NOEXPAND,
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return None;
        }
        check(code).unwrap();
        let len = bytes as usize / mem::size_of::<u16>();
        Some(String::from_utf16(&data[..len - 1]).unwrap())
    }

    fn delete_key(subkey: &str) -> io::Result<()> {
        let subkey = wide(subkey);
        let code = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, subkey.as_ptr()) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(code)
    }

    #[test]
    fn enable_replaces_existing_value() {
        let key = TempKey::new("replace");
        let old = command_for(Path::new(r"C:\旧版\TBJiPet.exe"), "--autostart").unwrap();
        update(&key.0, VALUE_NAME, Some(&old)).unwrap();
        let new = command_for(Path::new(r"C:\TBJiPet.exe"), "--production --autostart").unwrap();
        update(&key.0, VALUE_NAME, Some(&new)).unwrap();

        assert_eq!(
            read(&key.0).as_deref(),
            Some(r#""C:\TBJiPet.exe" --production --autostart"#)
        );
    }

    #[test]
    fn both_command_formats_share_value_slot() {
        let key = TempKey::new("formats");
        let exe = Path::new(r"C:\Program Files\TB Ji\TBJiPet.exe");
        let current = command_for(exe, "--production --autostart").unwrap();
        update(&key.0, VALUE_NAME, Some(&current)).unwrap();
        assert_eq!(
            read(&key.0).as_deref(),
            Some(r#""C:\Program Files\TB Ji\TBJiPet.exe" --production --autostart"#)
        );

        let legacy = command_for(exe, "--autostart").unwrap();
        update(&key.0, VALUE_NAME, Some(&legacy)).unwrap();
        assert_eq!(
            read(&key.0).as_deref(),
            Some(r#""C:\Program Files\TB Ji\TBJiPet.exe" --autostart"#)
        );
    }

    #[test]
    fn disable_removes_value_tolerates_missing() {
        let key = TempKey::new("disable");
        let command =
            command_for(Path::new(r"C:\TBJiPet.exe"), "--production --autostart").unwrap();
        update(&key.0, VALUE_NAME, Some(&command)).unwrap();
        update(&key.0, VALUE_NAME, None).unwrap();
        assert_eq!(read(&key.0), None);

        update(&key.0, VALUE_NAME, None).unwrap();
        delete_key(&key.0).unwrap();
        update(&key.0, VALUE_NAME, None).unwrap();
    }

    #[test]
    fn enable_preserves_spaces_and_unicode() {
        let key = TempKey::new("unicode");
        let command = command_for(
            Path::new(r"C:\程序 文件\TB 姬 😀\宠物.exe"),
            "--production --autostart",
        )
        .unwrap();
        update(&key.0, VALUE_NAME, Some(&command)).unwrap();

        assert_eq!(
            read(&key.0).as_deref(),
            Some(r#""C:\程序 文件\TB 姬 😀\宠物.exe" --production --autostart"#)
        );
    }

    #[test]
    fn command_rejects_paths_over_run_limit() {
        let suffix = "--production --autostart";
        let overhead = suffix.len() + 3;
        let allowed = "a".repeat(MAX_RUN_CHARS - overhead);
        assert_eq!(
            command_for(Path::new(&allowed), suffix)
                .unwrap()
                .encode_wide()
                .count(),
            260
        );
        let rejected = "a".repeat(MAX_RUN_CHARS - overhead + 1);
        assert_eq!(
            command_for(Path::new(&rejected), suffix)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
