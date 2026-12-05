use std::io;

use windows_sys::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_F1,
    },
};

pub(super) const DEFAULT_KEYS: [u8; 4] = [8, 9, 10, 11];
pub(super) const LABELS: [&str; 4] = ["显示或隐藏", "解除鼠标穿透", "找回角色", "开始或暂停专注"];
const FIRST_ID: i32 = 0x7400;

pub(super) struct Hotkeys {
    hwnd: HWND,
    keys: [u8; 4],
}

impl Hotkeys {
    pub(super) fn new(hwnd: HWND) -> Self {
        Self { hwnd, keys: [0; 4] }
    }

    pub(super) fn set(&mut self, slot: usize, key: u8) -> io::Result<()> {
        let old = self.keys[slot];
        if old == key {
            return Ok(());
        }
        if key != 0 {
            if key > 11 || self.keys.contains(&key) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "快捷键不可用或已分配",
                ));
            }
            let vk = u32::from(VK_F1) + u32::from(key - 1);
            if unsafe {
                RegisterHotKey(
                    self.hwnd,
                    FIRST_ID + i32::from(key),
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    vk,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if old != 0 && unsafe { UnregisterHotKey(self.hwnd, FIRST_ID + i32::from(old)) } == 0 {
            let error = io::Error::last_os_error();
            if key != 0 {
                unsafe { UnregisterHotKey(self.hwnd, FIRST_ID + i32::from(key)) };
            }
            return Err(error);
        }
        self.keys[slot] = key;
        Ok(())
    }

    pub(super) fn slot(&self, id: usize) -> Option<usize> {
        let key = id.checked_sub(FIRST_ID as usize)?;
        if !(1..=11).contains(&key) {
            return None;
        }
        self.keys
            .iter()
            .position(|&registered| usize::from(registered) == key)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        for key in self.keys.into_iter().filter(|&key| key != 0) {
            unsafe { UnregisterHotKey(self.hwnd, FIRST_ID + i32::from(key)) };
        }
    }
}
