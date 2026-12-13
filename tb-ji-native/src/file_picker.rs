use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, sync::mpsc, thread};

use windows::{
    core::{w, IUnknown, HRESULT},
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND as ShellWindow},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileDialog,
            FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT,
            FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
        },
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::{panel, Pet, Result};

pub(super) const READY: u32 = WM_APP + 32;

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Asset(i32),
    Pack { export: bool },
    Profile { export: bool },
    Diagnostics,
}

pub(super) struct Picker {
    operation: Operation,
    result: mpsc::Receiver<windows::core::Result<Option<PathBuf>>>,
}

impl Pet {
    pub(super) fn open_file_picker(&mut self, operation: Operation) {
        if self.file_picker.is_some() {
            return;
        }
        let owner = self
            .panel
            .as_ref()
            .expect("file picker requires settings")
            .hwnd as usize;
        let wake = self.hwnd as usize;
        let (sender, result) = mpsc::channel();
        // The shell runs a modal loop on its own STA. Only the settings window
        // is modal, while the pet keeps processing playback and timer events.
        match thread::Builder::new()
            .name("pet-file-picker".into())
            .spawn(move || {
                let picked = show(ShellWindow(owner as _), operation);
                if sender.send(picked).is_ok() {
                    unsafe { PostMessageW(wake as _, READY, 0, 0) };
                }
            }) {
            Ok(_) => self.file_picker = Some(Picker { operation, result }),
            Err(error) => self.set_media_status(format!("无法启动文件选择器：{error}")),
        }
    }

    pub(super) fn receive_file_picker(&mut self) -> Result<()> {
        let Some(picker) = &self.file_picker else {
            return Ok(());
        };
        let picked = match picker.result.try_recv() {
            Ok(result) => result.map_err(|error| format!("文件选择器失败：{error}")),
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err("文件选择器提前结束".into()),
        };
        let operation = picker.operation;
        self.file_picker = None;
        let result = match picked {
            Ok(Some(path)) => match operation {
                Operation::Asset(field) => self.asset_picked(field, path),
                Operation::Pack { export } => {
                    self.start_pack_job(path, export);
                    Ok(())
                }
                Operation::Profile { export } => {
                    self.start_profile_job(path, export);
                    Ok(())
                }
                Operation::Diagnostics => {
                    self.export_diagnostics(&path);
                    Ok(())
                }
            },
            Ok(None) => Ok(()),
            Err(error) => {
                match operation {
                    Operation::Profile { .. } | Operation::Diagnostics => {
                        self.system_status = Some(error);
                        self.refresh_system();
                    }
                    _ => self.set_media_status(error),
                }
                Ok(())
            }
        };
        self.refresh_close_hint();
        result
    }
}

fn show(owner: ShellWindow, operation: Operation) -> windows::core::Result<Option<PathBuf>> {
    let (name, filter, extension) = match operation {
        Operation::Asset(panel::ACTION_IMPORT) => (w!("动作视频（WebM）"), w!("*.webm"), None),
        Operation::Asset(panel::FONT_OPEN) => (
            w!("字体（TTF、OTF、WOFF、WOFF2）"),
            w!("*.ttf;*.otf;*.woff;*.woff2"),
            None,
        ),
        Operation::Asset(panel::AVATAR_OPEN | panel::BACKGROUND_OPEN) => (
            w!("图片（PNG、JPEG、WebP、GIF）"),
            w!("*.png;*.jpg;*.jpeg;*.webp;*.gif"),
            None,
        ),
        Operation::Pack { .. } => (
            w!("TB 姬动作包"),
            w!("*.tbjactions"),
            Some(w!("tbjactions")),
        ),
        Operation::Profile { .. } => (
            w!("TB 姬配置备份"),
            w!("*.tbjprofile"),
            Some(w!("tbjprofile")),
        ),
        Operation::Diagnostics => (w!("TB 姬诊断报告"), w!("*.json"), Some(w!("json"))),
        Operation::Asset(_) => unreachable!("unexpected asset picker"),
    };
    let save = matches!(
        operation,
        Operation::Pack { export: true }
            | Operation::Profile { export: true }
            | Operation::Diagnostics
    );
    let (class, options) = if save {
        (&FileSaveDialog, FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST)
    } else {
        (&FileOpenDialog, FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
    };
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let picked = unsafe {
        (|| {
            let dialog: IFileDialog =
                CoCreateInstance(class, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                dialog.GetOptions()? | options | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR,
            )?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: name,
                pszSpec: filter,
            }])?;
            if let Some(extension) = extension {
                dialog.SetDefaultExtension(extension)?;
            }
            if matches!(operation, Operation::Diagnostics) {
                let title = crate::window::wide(&crate::diagnostics::suggested_file_name());
                dialog.SetFileName(windows::core::PCWSTR(title.as_ptr()))?;
            }
            match dialog.Show(Some(owner)) {
                Ok(()) => {}
                Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                    return Ok(None)
                }
                Err(error) => return Err(error),
            }
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let name = OsString::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            Ok(Some(PathBuf::from(name)))
        })()
    };
    unsafe { CoUninitialize() };
    picked
}
