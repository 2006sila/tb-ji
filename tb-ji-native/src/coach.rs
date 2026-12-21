//! Independent, non-activating tutorial window. Dispatch its messages (including
//! child BUTTON messages) normally; only NEXT and SKIP go to the pet owner.

use std::{cell::Cell, io, ptr, rc::Rc};

use windows_sys::w;
use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        BeginPaint, CreateFontIndirectW, CreateRoundRectRgn, DeleteObject, DrawTextW, EndPaint,
        FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkMode,
        SetDCBrushColor, SetDCPenColor, SetTextColor, SetWindowRgn, DC_BRUSH, DC_PEN, DT_LEFT,
        DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HBRUSH, HDC, HFONT, PAINTSTRUCT,
        TRANSPARENT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_SELECTED},
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) const NEXT: u32 = WM_APP + 301;
pub(super) const SKIP: u32 = WM_APP + 302;
const NEXT_ID: usize = 1;
const SKIP_ID: usize = 2;

const STEPS: [(*const u16, *const u16, *const u16); 5] = [
    (
        w!("步骤 1/5"),
        w!("你好，我是 TB 姬"),
        w!("用几个小互动认识我吧。\n随时都可以跳过，以后再看指南。"),
    ),
    (
        w!("步骤 2/5"),
        w!("点我一下"),
        w!("在我身上轻点一下，\n看看我会有什么反应。"),
    ),
    (
        w!("步骤 3/5"),
        w!("摸摸我的头"),
        w!("不用按鼠标键，\n在我的头部左右来回移动鼠标。"),
    ),
    (
        w!("步骤 4/5"),
        w!("带我换个位置"),
        w!("按住我的身体拖动，\n移到喜欢的位置后松开。"),
    ),
    (
        w!("步骤 5/5"),
        w!("更多玩法在这里"),
        w!("右键点击我，打开菜单。\n在设置里的「使用指南」了解更多。"),
    ),
];

fn button_label(primary: bool, step: usize) -> *const u16 {
    if !primary {
        w!("跳过")
    } else if step == STEPS.len() - 1 {
        w!("完成")
    } else {
        w!("下一步")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    dpi: u32,
    dark: bool,
    step: usize,
}

#[derive(Default)]
struct State {
    hwnd: Cell<HWND>,
    owner: Cell<HWND>,
    style: Cell<Option<Style>>,
    font: Cell<HFONT>,
}

impl Drop for State {
    fn drop(&mut self) {
        let font = self.font.get();
        if !font.is_null() {
            unsafe { DeleteObject(font) };
        }
    }
}

#[derive(Default)]
pub(super) struct Coach {
    buttons: [HWND; 2],
    // The allocation stays put when Coach moves; GWLP_USERDATA borrows it.
    state: Rc<State>,
    layout_dpi: Option<u32>,
    shown: Option<[i32; 4]>,
}

impl Coach {
    /// `owner` is the pet window for the lifetime of this coach.
    pub(super) fn show(
        &mut self,
        owner: HWND,
        pet: RECT,
        work: RECT,
        dpi: u32,
        dark: bool,
        step: usize,
    ) -> io::Result<()> {
        let px = |value| crate::scene::physical(value, dpi);
        let (width, height) = (px(304), px(202));
        let Some((left, top)) = placement(pet, work, width, height, px(14)) else {
            // Hands-on steps must never cover the pet, even in a tiny work area.
            self.hide();
            return Ok(());
        };
        if self.state.hwnd.get().is_null() {
            let mut window = Self::default();
            window.create(owner)?;
            *self = window;
        }
        let hwnd = self.state.hwnd.get();
        let style = Style { dpi, dark, step };
        if self.state.style.get() != Some(style) {
            self.update_style(style)?;
        }
        if self.layout_dpi != Some(dpi) {
            self.update_layout(width, height, dpi)?;
            self.layout_dpi = Some(dpi);
        }
        let bounds = [left, top, width, height];
        if self.shown != Some(bounds) {
            let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
            if self.shown.is_some_and(|old| old[2..] == bounds[2..]) {
                flags |= SWP_NOSIZE | SWP_NOZORDER;
            }
            if unsafe { SetWindowPos(hwnd, HWND_TOPMOST, left, top, width, height, flags) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.shown = Some(bounds);
        }
        Ok(())
    }

    fn update_style(&self, style: Style) -> io::Result<()> {
        let previous = self.state.style.get();
        if previous.is_none_or(|old| old.step != style.step) {
            for (index, button) in self.buttons.into_iter().enumerate() {
                if unsafe { SetWindowTextW(button, button_label(index == 1, style.step)) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        if previous.is_none_or(|old| old.dpi != style.dpi) {
            let mut face = crate::scene::system_font(crate::font::DEFAULT_FAMILY);
            face.lfHeight = -crate::scene::physical(14, style.dpi).max(1);
            let font = unsafe { CreateFontIndirectW(&face) };
            if font.is_null() {
                return Err(io::Error::last_os_error());
            }
            for button in self.buttons {
                unsafe { SendMessageW(button, WM_SETFONT, font as usize, 1) };
            }
            let old = self.state.font.replace(font);
            if !old.is_null() {
                unsafe { DeleteObject(old) };
            }
        }
        self.state.style.set(Some(style));
        unsafe {
            InvalidateRect(self.state.hwnd.get(), ptr::null(), 0);
        }
        Ok(())
    }

    fn update_layout(&self, width: i32, height: i32, dpi: u32) -> io::Result<()> {
        let px = |value| crate::scene::physical(value, dpi);
        let region = unsafe { CreateRoundRectRgn(0, 0, width, height, px(22), px(22)) };
        if region.is_null() {
            return Err(io::Error::last_os_error());
        }
        // USER32 takes ownership only on success.
        if unsafe { SetWindowRgn(self.state.hwnd.get(), region, 1) } == 0 {
            let error = io::Error::last_os_error();
            unsafe { DeleteObject(region) };
            return Err(error);
        }
        for (index, button) in self.buttons.into_iter().enumerate() {
            let button_width = px(if index == 0 { 64 } else { 88 });
            let x = if index == 0 {
                px(18)
            } else {
                width - px(18) - button_width
            };
            if unsafe {
                SetWindowPos(
                    button,
                    ptr::null_mut(),
                    x,
                    height - px(50),
                    button_width,
                    px(32),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub(super) fn visible(&self) -> bool {
        self.shown.is_some()
    }

    pub(super) fn hide(&mut self) {
        let hwnd = self.state.hwnd.get();
        if self.shown.take().is_some() && !hwnd.is_null() {
            if self.buttons.contains(&unsafe { GetCapture() }) {
                unsafe { ReleaseCapture() };
            }
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    fn create(&mut self, owner: HWND) -> io::Result<()> {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            lpszClassName: w!("TB姬教学窗"),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                return Err(error);
            }
        }
        self.state.owner.set(owner);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.lpszClassName,
                windows_sys::w!("TB 姬新手教学"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                0,
                0,
                owner,
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.state.hwnd.set(hwnd);
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&self.state) as isize) };
        for (index, id) in [SKIP_ID, NEXT_ID].into_iter().enumerate() {
            let button = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    windows_sys::w!("BUTTON"),
                    windows_sys::w!(""),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    id as HMENU,
                    instance,
                    ptr::null(),
                )
            };
            if button.is_null() {
                return Err(io::Error::last_os_error());
            }
            self.buttons[index] = button;
            if unsafe { SetWindowSubclass(button, Some(button_proc), 1, 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

impl Drop for Coach {
    fn drop(&mut self) {
        self.hide();
        let hwnd = self.state.hwnd.get();
        if !hwnd.is_null() {
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

fn placement(pet: RECT, work: RECT, width: i32, height: i32, gap: i32) -> Option<(i32, i32)> {
    let max_x = work.right - width;
    let max_y = work.bottom - height;
    if max_x < work.left || max_y < work.top {
        return None;
    }
    let x = pet.left + (pet.right - pet.left - width) / 2;
    let y = pet.top + (pet.bottom - pet.top - height) / 2;
    // Prefer either side; drop only the gap when space is tight.
    [
        (pet.right + gap, y),
        (pet.left - width - gap, y),
        (x, pet.top - height - gap),
        (x, pet.bottom + gap),
    ]
    .into_iter()
    .map(|(x, y)| (x.clamp(work.left, max_x), y.clamp(work.top, max_y)))
    .find(|&(x, y)| {
        x >= pet.right || x + width <= pet.left || y >= pet.bottom || y + height <= pet.top
    })
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        BM_CLICK => {
            SendMessageW(
                GetParent(hwnd),
                WM_COMMAND,
                GetDlgCtrlID(hwnd) as usize,
                hwnd as isize,
            );
            return 0;
        }
        // Native BUTTON takes focus on mouse-down. Track the press without
        // changing keyboard focus, and keep native painting and button identity.
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            SetCapture(hwnd);
            SendMessageW(hwnd, BM_SETSTATE, 1, 0);
            return 0;
        }
        WM_MOUSEMOVE | WM_LBUTTONUP if GetCapture() == hwnd => {
            let point = POINT {
                x: lparam as i16 as i32,
                y: (lparam >> 16) as i16 as i32,
            };
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            let inside =
                point.x >= 0 && point.y >= 0 && point.x < rect.right && point.y < rect.bottom;
            if message == WM_MOUSEMOVE {
                SendMessageW(hwnd, BM_SETSTATE, usize::from(inside), 0);
            } else {
                ReleaseCapture();
                SendMessageW(hwnd, BM_SETSTATE, 0, 0);
                if inside {
                    SendMessageW(hwnd, BM_CLICK, 0, 0);
                }
            }
            return 0;
        }
        WM_CANCELMODE => {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            SendMessageW(hwnd, BM_SETSTATE, 0, 0);
        }
        WM_CAPTURECHANGED => {
            SendMessageW(hwnd, BM_SETSTATE, 0, 0);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_CLOSE => return 0,
        WM_ERASEBKGND => return 1,
        _ => {}
    }
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
    if let Some(state) = state.as_ref() {
        match message {
            WM_COMMAND if lparam != 0 && ((wparam >> 16) & 0xffff) == BN_CLICKED as usize => {
                let command = match wparam & 0xffff {
                    NEXT_ID => NEXT,
                    SKIP_ID => SKIP,
                    _ => return 0,
                };
                if PostMessageW(state.owner.get(), command, 0, 0) == 0 {
                    eprintln!("发送教学操作失败：{}", io::Error::last_os_error());
                }
                return 0;
            }
            WM_DRAWITEM => {
                if let Some(style) = state.style.get() {
                    let draw = &*(lparam as *const DRAWITEMSTRUCT);
                    let primary = draw.CtlID == NEXT_ID as u32;
                    let [surface, ink, _, accent] = colors(style.dark);
                    let dc = draw.hDC;
                    let rect = draw.rcItem;
                    let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
                    let old_brush = SelectObject(dc, GetStockObject(DC_BRUSH));
                    SetDCBrushColor(dc, surface);
                    FillRect(dc, &rect, GetStockObject(DC_BRUSH) as HBRUSH);
                    let filled = primary != (draw.itemState & ODS_SELECTED != 0);
                    SetDCPenColor(dc, accent);
                    SetDCBrushColor(dc, if filled { accent } else { surface });
                    let radius = crate::scene::physical(15, style.dpi);
                    RoundRect(
                        dc,
                        rect.left,
                        rect.top,
                        rect.right,
                        rect.bottom,
                        radius,
                        radius,
                    );
                    SelectObject(dc, old_brush);
                    SelectObject(dc, old_pen);
                    text(
                        dc,
                        state.font.get(),
                        button_label(primary, style.step),
                        rect,
                        if filled { 0xffffff } else { ink },
                        DT_SINGLELINE | DT_VCENTER | windows_sys::Win32::Graphics::Gdi::DT_CENTER,
                    );
                }
                return 1;
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if let Some(style) = state.style.get() {
                    let mut rect = RECT::default();
                    GetClientRect(hwnd, &mut rect);
                    paint_card(dc, rect, style, state.font.get());
                }
                EndPaint(hwnd, &paint);
                return 0;
            }
            WM_NCDESTROY => {
                state.hwnd.set(ptr::null_mut());
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn colors(dark: bool) -> [u32; 4] {
    // COLORREF, in BGR order: surface, text, muted text, accent.
    if dark {
        [0x3e2d35, 0xfaeafa, 0xceb4ce, 0xa45582]
    } else {
        [0xffeff7, 0x573249, 0x7d5571, 0xaa4782]
    }
}

unsafe fn text(dc: HDC, font: HFONT, value: *const u16, mut rect: RECT, color: u32, flags: u32) {
    let previous = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    DrawTextW(dc, value, -1, &mut rect, flags | DT_NOPREFIX);
    SelectObject(dc, previous);
}

unsafe fn paint_card(dc: HDC, rect: RECT, style: Style, font: HFONT) {
    let px = |n| crate::scene::physical(n, style.dpi);
    let [surface, ink, muted, accent] = colors(style.dark);
    SetDCBrushColor(dc, surface);
    FillRect(dc, &rect, GetStockObject(DC_BRUSH) as HBRUSH);
    let pad = px(20);
    let line = |top, bottom| RECT {
        left: pad,
        top: px(top),
        right: rect.right - pad,
        bottom: px(bottom),
    };
    let (progress, title, body) = STEPS[style.step];
    text(
        dc,
        font,
        progress,
        line(15, 35),
        muted,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    text(
        dc,
        font,
        title,
        line(43, 66),
        ink,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    text(dc, font, body, line(77, 133), ink, DT_LEFT | DT_WORDBREAK);
    let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
    let old_brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    SetDCPenColor(dc, accent);
    SetDCBrushColor(dc, accent);
    let track = rect.right - pad * 2;
    RoundRect(
        dc,
        pad,
        px(140),
        pad + track * (style.step as i32 + 1) / STEPS.len() as i32,
        px(143),
        px(3),
        px(3),
    );
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
}
