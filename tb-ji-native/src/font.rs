use std::{ffi::c_void, fs::File, io::Read, path::Path, ptr};

use windows_sys::Win32::{
    Foundation::HANDLE,
    Graphics::Gdi::{RemoveFontMemResourceEx, LOGFONTW},
};

use crate::{config::MAX_ASSET_BYTES, Result};

pub(super) const DEFAULT_FAMILY: &str = "Microsoft YaHei UI";
pub(super) const IMPORTED_FAMILY: &str = "TBImportedFont";

extern "C" {
    fn tbji_font_register(
        bytes: *const c_void,
        len: u32,
        font: *mut LOGFONTW,
        resource: *mut HANDLE,
    ) -> i32;
}

pub(super) struct Font {
    face: LOGFONTW,
    resource: HANDLE,
}

impl Font {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_ASSET_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_ASSET_BYTES {
            return Err("字体文件不得超过 64 MiB".into());
        }
        if !matches!(
            bytes.get(..4),
            Some(b"\0\x01\0\0" | b"OTTO" | b"wOFF" | b"wOF2")
        ) {
            return Err("请选择 TTF、OTF、WOFF 或 WOFF2 字体".into());
        }
        let mut face = LOGFONTW::default();
        let mut resource = ptr::null_mut();
        let status = unsafe {
            tbji_font_register(
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                &mut face,
                &mut resource,
            )
        };
        if status < 0 {
            return Err(format!("Windows 无法加载该字体（{:#010x}）", status as u32).into());
        }
        Ok(Self { face, resource })
    }

    pub(super) fn logfont(&self) -> LOGFONTW {
        self.face
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe { RemoveFontMemResourceEx(self.resource) };
    }
}
