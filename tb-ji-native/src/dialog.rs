use crate::{panel::chrome, scene::physical, window::wide};
use std::{cell::RefCell, io};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::{
        DrawTextW, GetStockObject, SelectObject, SetBkColor, SetBkMode, SetDCBrushColor,
        SetTextColor, DC_BRUSH, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
        HDC, TRANSPARENT,
    },
    System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_NOPREFIX},
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED},
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::VK_RETURN,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const HEADING: u16 = 0xfffe;
const CAPTION: u16 = 0xfffd;

/// In-memory dialog template. `DialogBoxIndirectParamW` needs every item to
/// start on a DWORD boundary, so words accumulate in `u32` cells and `align`
/// zeroes the unused half word.
struct Template {
    words: Vec<u32>,
    half: bool,
}

impl Template {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            half: false,
        }
    }

    fn word(&mut self, value: u16) {
        if self.half {
            *self
                .words
                .last_mut()
                .expect("template words are paired from the first word") |= u32::from(value) << 16;
            self.half = false;
        } else {
            self.words.push(u32::from(value));
            self.half = true;
        }
    }

    fn dword(&mut self, value: u32) {
        self.align();
        self.words.push(value);
    }

    fn align(&mut self) {
        self.half = false;
    }

    fn text(&mut self, text: &str) {
        // Embedded NULs in release notes or user text must not terminate the
        // template field early and turn the remaining text into control data.
        for unit in text.encode_utf16() {
            self.word(if unit == 0 { 0xfffd } else { unit });
        }
        self.word(0);
    }

    fn item(
        &mut self,
        style: u32,
        id: u16,
        x: i16,
        y: i16,
        cx: i16,
        cy: i16,
        class: u16,
        text: &str,
    ) {
        // cdit is the low word after style and extended style.
        self.words[2] += 1;
        self.dword(style);
        self.dword(0);
        self.word(x as u16);
        self.word(y as u16);
        self.word(cx as u16);
        self.word(cy as u16);
        self.word(id);
        self.word(0xffff);
        self.word(class);
        self.text(text);
        self.word(0);
        self.align();
    }
}

pub(super) struct Form {
    template: Template,
    dark: Option<bool>,
    primary: Vec<u16>,
}
impl Form {
    pub(super) fn new(title: &str, width: i16, height: i16) -> Self {
        let mut t = Template::new();
        t.dword(
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | (DS_MODALFRAME | DS_SETFONT | DS_CENTER | DS_SETFOREGROUND) as u32,
        );
        t.dword(0);
        for v in [0, 0, 0, width as u16, height as u16, 0, 0] {
            t.word(v);
        }
        t.text(title);
        t.word(9);
        t.text("Microsoft YaHei UI");
        Self {
            template: t,
            dark: None,
            primary: Vec::new(),
        }
    }

    pub(super) fn styled(title: &str, width: i16, height: i16, dark: bool) -> Self {
        let mut form = Self::new(title, width, height);
        form.dark = Some(dark);
        form
    }

    pub(super) fn label(&mut self, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.label_with_id(0xffff, text, x, y, w, h);
    }

    pub(super) fn heading(&mut self, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.label_with_id(HEADING, text, x, y, w, h);
    }

    pub(super) fn caption(&mut self, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.label_with_id(CAPTION, text, x, y, w, h);
    }

    fn label_with_id(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.template.item(
            WS_CHILD | WS_VISIBLE | SS_NOPREFIX,
            id,
            x,
            y,
            w,
            h,
            0x82,
            text,
        );
    }
    pub(super) fn button(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        let style = if self.dark.is_some() {
            BS_OWNERDRAW
        } else if id == IDOK as u16 {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        self.template.item(
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style as u32,
            id,
            x,
            y,
            w,
            h,
            0x80,
            text,
        );
    }
    pub(super) fn primary(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.primary.push(id);
        self.button(id, text, x, y, w, h);
    }

    pub(super) fn card(
        &mut self,
        id: u16,
        title: &str,
        description: &str,
        x: i16,
        y: i16,
        w: i16,
        h: i16,
    ) {
        self.button(id, &format!("{title}\n{description}"), x, y, w, h);
    }

    pub(super) fn check(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.template.item(
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            id,
            x,
            y,
            w,
            h,
            0x80,
            text,
        );
    }
    pub(super) fn edit(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        self.template.item(
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            id,
            x,
            y,
            w,
            h,
            0x81,
            text,
        );
    }
    pub(super) fn notes(&mut self, id: u16, text: &str, x: i16, y: i16, w: i16, h: i16) {
        let style = WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | WS_BORDER
            | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32;
        self.template
            .item(style, id, x, y, w, h, 0x81, &text.replace('\n', "\r\n"));
    }
    pub(super) fn run<F: FnMut(HWND, u16) -> bool>(
        self,
        owner: HWND,
        handler: F,
    ) -> io::Result<bool> {
        // Keep the closure on this stack until DialogBox returns. While handling a
        // command a nested message box may pump messages for the disabled owner.
        let _paint = self
            .dark
            .map(|_| chrome::RoundedPaint::start())
            .transpose()?;
        let context = Context {
            handler: RefCell::new(handler),
            dark: self.dark,
            primary: &self.primary,
        };
        let result = unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(std::ptr::null()),
                self.template.words.as_ptr().cast(),
                owner,
                Some(dispatch::<F>),
                std::ptr::addr_of!(context) as isize,
            )
        };
        match result {
            -1 | 0 => Err(io::Error::last_os_error()),
            _ => Ok(result == IDOK as isize),
        }
    }
}
struct Context<'a, F> {
    handler: RefCell<F>,
    dark: Option<bool>,
    primary: &'a [u16],
}

unsafe extern "system" fn dispatch<F: FnMut(HWND, u16) -> bool>(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
    }
    // Child creation can notify the dialog before WM_INITDIALOG.
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Context<'_, F>;
    let Some(context) = ptr.as_ref() else {
        return 0;
    };
    if let Some(dark) = context.dark {
        if let Some(result) = paint_dialog(hwnd, msg, wp, lp, dark, context.primary) {
            return result;
        }
    }
    let id = match msg {
        WM_INITDIALOG => 0,
        WM_CLOSE => IDCANCEL as u16,
        WM_COMMAND if wp >> 16 == 0 => wp as u16,
        _ => return 0,
    };
    if id == IDCANCEL as u16 {
        EndDialog(hwnd, IDCANCEL as isize);
        return 1;
    }
    if let Ok(mut f) = context.handler.try_borrow_mut() {
        if f(hwnd, id) {
            EndDialog(hwnd, IDOK as isize);
        }
    }
    1
}
unsafe fn paint_dialog(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    dark: bool,
    primary: &[u16],
) -> Option<isize> {
    let p = chrome::palette_for(dark);
    match msg {
        WM_INITDIALOG => {
            chrome::set_caption(hwnd, dark);
            chrome::round_window(hwnd);
            EnumChildWindows(hwnd, Some(keyboard_buttons), 0);
            None
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
            let dc = wp as HDC;
            let id = if msg == WM_CTLCOLORDLG {
                0
            } else {
                GetDlgCtrlID(lp as HWND) as u16
            };
            let edit =
                msg == WM_CTLCOLOREDIT || (msg == WM_CTLCOLORSTATIC && edit_control(lp as HWND));
            let background = if edit { p.input } else { p.surface };
            let color = match id {
                HEADING => p.accent,
                CAPTION => p.muted,
                _ => p.ink,
            };
            SetTextColor(dc, color);
            SetBkColor(dc, background);
            SetDCBrushColor(dc, background);
            Some(GetStockObject(DC_BRUSH) as isize)
        }
        WM_DRAWITEM => {
            draw_button(hwnd, &*(lp as *const DRAWITEMSTRUCT), p, primary);
            Some(1)
        }
        _ => None,
    }
}

unsafe extern "system" fn keyboard_buttons(hwnd: HWND, _: LPARAM) -> i32 {
    if GetWindowLongW(hwnd, GWL_STYLE) & BS_TYPEMASK == BS_OWNERDRAW {
        SetWindowSubclass(hwnd, Some(button_keyboard), 0, 0);
    }
    1
}

unsafe extern "system" fn button_keyboard(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> isize {
    // Owner-draw buttons do not advertise the standard push-button dialog code.
    // Claim Enter for the focused button without asking the dialog manager to
    // replace BS_OWNERDRAW with BS_DEFPUSHBUTTON.
    if wp == VK_RETURN as usize {
        if msg == WM_GETDLGCODE && lp != 0 && (*(lp as *const MSG)).message == WM_KEYDOWN {
            return DefSubclassProc(hwnd, msg, wp, lp) | DLGC_WANTMESSAGE as isize;
        }
        if msg == WM_KEYDOWN {
            SendMessageW(hwnd, BM_CLICK, 0, 0);
            return 0;
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe fn edit_control(hwnd: HWND) -> bool {
    let mut class = [0u16; 5];
    GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) == 4
        && class == [b'E' as u16, b'd' as u16, b'i' as u16, b't' as u16, 0]
}

unsafe fn draw_button(hwnd: HWND, draw: &DRAWITEMSTRUCT, p: &chrome::Palette, primary: &[u16]) {
    let dc = draw.hDC;
    let disabled = draw.itemState & ODS_DISABLED != 0;
    let focused = draw.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let pressed = draw.itemState & ODS_SELECTED != 0;
    let mut label = [0u16; 128];
    let length = GetWindowTextW(draw.hwndItem, label.as_mut_ptr(), label.len() as i32);
    let label = &label[..length as usize];
    let card = label.iter().position(|&ch| ch == b'\n' as u16);
    let (fill, edge, ink) = if disabled {
        (p.surface, p.line, p.disabled)
    } else if pressed {
        (p.tint, p.accent, p.accent)
    } else if primary.contains(&(draw.CtlID as u16)) {
        (p.accent, p.accent, p.on_accent)
    } else if card.is_some() {
        (p.tint, p.line, p.accent)
    } else {
        (p.card, p.line, p.ink)
    };
    let edge = if focused && !disabled && edge == p.accent && fill == p.accent {
        p.ink
    } else if focused && !disabled {
        p.accent
    } else {
        edge
    };
    let px = |dip| physical(dip, GetDpiForWindow(hwnd));
    let mut bounds = draw.rcItem;
    chrome::fill(dc, &bounds, p.surface);
    chrome::rounded(dc, bounds, px(12), fill, edge);
    bounds.left += px(5);
    bounds.right -= px(5);
    let old_font = SelectObject(dc, SendMessageW(draw.hwndItem, WM_GETFONT, 0, 0) as _);
    SetBkMode(dc, TRANSPARENT as i32);
    let flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    if let Some(split) = card {
        let middle = (bounds.top + bounds.bottom) / 2;
        draw_text(
            dc,
            &label[..split],
            RECT {
                top: bounds.top + px(3),
                bottom: middle,
                ..bounds
            },
            ink,
            flags,
        );
        draw_text(
            dc,
            &label[split + 1..],
            RECT {
                top: middle,
                bottom: bounds.bottom - px(3),
                ..bounds
            },
            p.muted,
            flags,
        );
    } else {
        draw_text(dc, label, bounds, ink, flags);
    }
    SelectObject(dc, old_font);
}

unsafe fn draw_text(dc: HDC, text: &[u16], mut bounds: RECT, color: u32, flags: u32) {
    SetTextColor(dc, color);
    DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut bounds, flags);
}

pub(super) fn text(hwnd: HWND, id: u16) -> String {
    unsafe {
        let item = GetDlgItem(hwnd, id.into());
        let mut buf = vec![0; GetWindowTextLengthW(item) as usize + 1];
        let n = GetWindowTextW(item, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}
pub(super) fn set_text(hwnd: HWND, id: u16, text: &str) {
    unsafe {
        SetDlgItemTextW(hwnd, id.into(), wide(text).as_ptr());
    }
}
pub(super) fn checked(hwnd: HWND, id: u16) -> bool {
    unsafe { SendDlgItemMessageW(hwnd, id.into(), BM_GETCHECK, 0, 0) == 1 }
}
pub(super) fn set_checked(hwnd: HWND, id: u16, on: bool) {
    unsafe {
        SendDlgItemMessageW(hwnd, id.into(), BM_SETCHECK, on as usize, 0);
    }
}
pub(super) fn error(hwnd: HWND, message: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide("TB 姬").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
