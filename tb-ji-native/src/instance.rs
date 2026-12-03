use std::{io, ptr};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
    },
    System::{
        DataExchange::COPYDATASTRUCT,
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, CreateMutexW, SetEvent},
    },
    UI::WindowsAndMessaging::*,
};

use crate::{window::wide, Result};

const LEGACY_ID: &str = "com.tbji.desktop-pet";
const LEGACY_WAKE: usize = 1542;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) struct Instance {
    _legacy: Option<Legacy>,
    _mutex: Handle,
    wake: Handle,
}

impl Instance {
    // Create the event before claiming the mutex so duplicates can signal during startup.
    pub fn start(production: bool, activate_duplicate: bool) -> Result<Option<Self>> {
        let id = if production {
            "TBJiNativeProduction"
        } else {
            "TBJiNativeDesktopPet"
        };
        let event = wide(&format!("Local\\{id}-wake"));
        let handle = unsafe { CreateEventW(ptr::null(), 0, 0, event.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let wake = Handle(handle);
        let (mutex, duplicate) = mutex(&format!("Local\\{id}"))?;
        if duplicate {
            if !activate_duplicate {
                return Err("请先从托盘退出原生正式版，再回退配置。".into());
            }
            if unsafe { SetEvent(wake.0) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            return Ok(None);
        }
        let legacy = if production {
            Some(Legacy::claim(wake.0)?)
        } else {
            None
        };
        Ok(Some(Self {
            _legacy: legacy,
            _mutex: mutex,
            wake,
        }))
    }

    pub fn wake(&self) -> HANDLE {
        self.wake.0
    }
}

fn mutex(name: &str) -> io::Result<(Handle, bool)> {
    let handle = unsafe { CreateMutexW(ptr::null(), 0, wide(name).as_ptr()) };
    let previous = unsafe { GetLastError() };
    if handle.is_null() {
        Err(io::Error::from_raw_os_error(previous as i32))
    } else {
        Ok((Handle(handle), previous == ERROR_ALREADY_EXISTS))
    }
}

struct Legacy {
    hwnd: HWND,
    _mutex: Handle,
}

impl Legacy {
    fn claim(wake: HANDLE) -> Result<Self> {
        let class = wide(&format!("{LEGACY_ID}-sic"));
        let title = wide(&format!("{LEGACY_ID}-siw"));
        let module = unsafe { GetModuleHandleW(ptr::null()) };
        let descriptor = WNDCLASSW {
            lpfnWndProc: Some(legacy_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&descriptor) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        // The legacy single-instance plugin requires a window as well as its mutex.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                module,
                wake.cast_const(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        match mutex(&format!("{LEGACY_ID}-sim")) {
            Ok((guard, false)) => Ok(Self {
                hwnd,
                _mutex: guard,
            }),
            result => {
                unsafe { DestroyWindow(hwnd) };
                match result {
                    Ok(_) => Err("请先从托盘退出旧版 TB 姬，再启动原生正式配置。".into()),
                    Err(error) => Err(error.into()),
                }
            }
        }
    }
}

impl Drop for Legacy {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

unsafe extern "system" fn legacy_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_NCCREATE => {
                let create = &*(lparam as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_COPYDATA
                if lparam != 0 && (*(lparam as *const COPYDATASTRUCT)).dwData == LEGACY_WAKE =>
            {
                let wake = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HANDLE;
                SetEvent(wake) as LRESULT
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
