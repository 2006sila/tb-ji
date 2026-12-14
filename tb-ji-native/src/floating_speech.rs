use std::{io, ptr};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
        WindowsAndMessaging::*,
    },
};

use crate::{config::Settings, cursor_position, scene::Bubble, window};

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLOSE {
        return 0;
    }
    if message == WM_CAPTURECHANGED {
        unsafe { PostMessageW(hwnd, window::CAPTURE_LOST, 0, 0) };
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[derive(Default)]
pub(super) struct FloatingSpeech {
    hwnd: HWND,
    origin: Option<(i32, i32)>,
    repaint: bool,
    click_through: bool,
    drag: Option<(POINT, POINT)>,
}

impl FloatingSpeech {
    pub(super) fn owns(&self, hwnd: HWND) -> bool {
        !hwnd.is_null() && hwnd == self.hwnd
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn invalidate(&mut self) {
        self.repaint = true;
    }

    pub(super) fn show(
        &mut self,
        owner: HWND,
        bubble: &Bubble,
        rect: RECT,
        click_through: bool,
    ) -> io::Result<()> {
        let origin = Some((rect.left, rect.top));
        if self.hwnd.is_null() {
            let name = window::wide("TBJiNativeSpeech");
            let title = window::wide("TB 姬对话框");
            let instance = unsafe { GetModuleHandleW(ptr::null()) };
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            if unsafe { RegisterClassW(&class) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    name.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    owner,
                    ptr::null_mut(),
                    instance,
                    ptr::null(),
                )
            };
            if self.hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
        }
        if self.click_through != click_through {
            window::set_click_through(self.hwnd, click_through)?;
            self.click_through = click_through;
            if click_through {
                self.cancel_drag();
            }
        }
        if !self.repaint && self.origin.is_some() {
            if self.origin != origin {
                self.move_to(rect.left, rect.top)?;
            }
            return Ok(());
        }
        bubble.present(self.hwnd, rect)?;
        if self.origin.is_none() {
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
        self.origin = origin;
        self.repaint = false;
        Ok(())
    }

    // The layered window retains its pixels until the bubble content changes.
    fn move_to(&mut self, x: i32, y: i32) -> io::Result<()> {
        if unsafe {
            SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.origin = Some((x, y));
        Ok(())
    }

    pub(super) fn hide(&mut self) {
        self.cancel_drag();
        if self.origin.take().is_some() {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        if self.drag.take().is_some() && unsafe { GetCapture() } == self.hwnd {
            unsafe { ReleaseCapture() };
        }
    }

    pub(super) fn input(
        &mut self,
        message: &MSG,
        bubble: &Bubble,
        settings: &mut Settings,
        area: RECT,
    ) -> io::Result<bool> {
        match message.message {
            WM_LBUTTONDOWN
                if !settings.click_through
                    && !settings.speech_follow_pet
                    && !settings.speech_position_locked =>
            {
                if let Some((x, y)) = self.origin {
                    let cursor = cursor_position()?;
                    unsafe { SetCapture(self.hwnd) };
                    if unsafe { GetCapture() } == self.hwnd {
                        self.drag = Some((cursor, POINT { x, y }));
                    }
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.dragging() => {
                if unsafe { GetCapture() } != self.hwnd {
                    self.cancel_drag();
                    return Ok(false);
                }
                let (start, origin) = self.drag.unwrap();
                let cursor = cursor_position()?;
                let rect = bubble.clamp_position(
                    origin.x + cursor.x - start.x,
                    origin.y + cursor.y - start.y,
                    area,
                );
                if message.message == WM_LBUTTONUP {
                    self.cancel_drag();
                }
                let next = (rect.left, rect.top);
                let changed = (settings.speech_x, settings.speech_y) != next;
                if self.origin != Some(next) {
                    self.move_to(rect.left, rect.top)?;
                }
                (settings.speech_x, settings.speech_y) = next;
                return Ok(changed);
            }
            window::CAPTURE_LOST if unsafe { GetCapture() } != self.hwnd => self.cancel_drag(),
            _ => unsafe {
                DispatchMessageW(message);
            },
        }
        Ok(false)
    }
}

impl Drop for FloatingSpeech {
    fn drop(&mut self) {
        self.cancel_drag();
        if !self.hwnd.is_null() {
            unsafe { DestroyWindow(self.hwnd) };
        }
    }
}
