use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::WindowsAndMessaging::{
        DialogBoxIndirectParamW, EndDialog, MessageBoxW, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
        DS_CENTER, DS_MODALFRAME, DS_SETFONT, DS_SETFOREGROUND, IDCANCEL, IDOK, MB_ICONERROR,
        MB_OK, WM_CLOSE, WM_COMMAND, WM_INITDIALOG, WS_CAPTION, WS_CHILD, WS_POPUP, WS_SYSMENU,
        WS_TABSTOP, WS_VISIBLE,
    },
};

use crate::{window, Pet};

/// Custom button ID between IDOK (save all) and IDCANCEL (keep editing).
const DISCARD: i32 = 1002;

enum DraftChoice {
    Save,
    Discard,
    Cancel,
}

impl Pet {
    /// Called before the settings window or the application closes. Returns
    /// `false` when the close must stop: the user cancelled, or saving an edit
    /// failed. On failure the unsaved drafts and the window stay in place.
    pub(super) fn confirm_action_drafts(&mut self) -> bool {
        let (owner, edits) = match &self.panel {
            Some(panel) => (panel.hwnd, panel.pending_action_edits(&self.catalog)),
            None => return true,
        };
        if edits.is_empty() {
            return true;
        }
        match ask_about_drafts(owner, edits.len()) {
            DraftChoice::Cancel => false,
            DraftChoice::Discard => {
                self.panel
                    .as_ref()
                    .unwrap()
                    .discard_action_edits(&self.catalog);
                true
            }
            DraftChoice::Save => self.save_action_drafts(edits),
        }
    }

    fn save_action_drafts(
        &mut self,
        edits: Vec<(
            usize,
            std::result::Result<crate::motion::ActionOptions, String>,
        )>,
    ) -> bool {
        let panel = self.panel.as_ref().unwrap();
        let parsed = edits
            .into_iter()
            .map(|(clip, options)| {
                options
                    .map(|value| (clip, value))
                    .map_err(|error| format!("“{}”：{error}", self.catalog.actions[clip].label))
            })
            .collect::<std::result::Result<Vec<_>, _>>();
        let result = parsed.and_then(|edits| {
            self.catalog
                .save_drafts(edits, &mut self.store)
                .map_err(|error| error.to_string())
        });
        if let Err(error) = result {
            show_save_failure(
                panel.hwnd,
                &format!("{error}\n\n草稿已保留，请修正后重新保存。"),
            );
            return false;
        }
        panel.discard_action_edits(&self.catalog);
        true
    }
}

fn show_save_failure(owner: HWND, message: &str) {
    let title = window::wide("无法保存动作修改");
    let text = window::wide(message);
    unsafe {
        MessageBoxW(owner, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

fn ask_about_drafts(owner: HWND, count: usize) -> DraftChoice {
    let template = dialog_template(count);
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let result = unsafe {
        DialogBoxIndirectParamW(
            instance,
            template.words.as_ptr().cast(),
            owner,
            Some(dialog_proc),
            0,
        )
    };
    if result == IDOK as isize {
        DraftChoice::Save
    } else if result == DISCARD as isize {
        DraftChoice::Discard
    } else {
        if result == -1 {
            eprintln!("无法显示动作草稿关闭提示");
        }
        DraftChoice::Cancel
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
) -> isize {
    match message {
        WM_INITDIALOG => 1,
        WM_COMMAND => {
            let id = (wparam & 0xffff) as i32;
            if id == IDOK || id == DISCARD || id == IDCANCEL {
                EndDialog(hwnd, id as isize);
                1
            } else {
                0
            }
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
            1
        }
        _ => 0,
    }
}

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
        for unit in text.encode_utf16() {
            self.word(unit);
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
        self.align();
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

fn dialog_template(count: usize) -> Template {
    const BUTTON: u16 = 0x0080;
    const STATIC: u16 = 0x0082;
    const WIDTH: i16 = 240;
    const HEIGHT: i16 = 104;

    let mut template = Template::new();
    template.dword(
        WS_POPUP
            | WS_CAPTION
            | WS_SYSMENU
            | (DS_MODALFRAME | DS_SETFONT | DS_CENTER | DS_SETFOREGROUND) as u32,
    );
    template.dword(0);
    template.word(4);
    template.word(0);
    template.word(0);
    template.word(WIDTH as u16);
    template.word(HEIGHT as u16);
    template.word(0);
    template.word(0);
    template.text("TB 姬动作设置");
    template.word(9);
    template.text("Microsoft YaHei UI");

    let body = format!(
        "有 {count} 个动作的修改尚未应用。\n\n\
         保存全部：写入动作设置并关闭\n\
         放弃：丢弃这些修改并关闭\n\
         取消：返回设置继续编辑"
    );
    template.item(
        WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX,
        1000,
        10,
        8,
        220,
        64,
        STATIC,
        &body,
    );
    let button = |default: bool| {
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | (if default {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            }) as u32
    };
    template.item(
        button(true),
        IDOK as u16,
        16,
        80,
        64,
        16,
        BUTTON,
        "保存全部",
    );
    template.item(
        button(false),
        DISCARD as u16,
        88,
        80,
        64,
        16,
        BUTTON,
        "放弃",
    );
    template.item(
        button(false),
        IDCANCEL as u16,
        160,
        80,
        64,
        16,
        BUTTON,
        "取消",
    );
    template
}
