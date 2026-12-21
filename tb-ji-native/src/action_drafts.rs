use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
};

use crate::{window, Pet};

/// Custom button ID between IDOK (save all) and IDCANCEL (keep editing).
const DISCARD: u16 = 1002;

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
    let mut form = crate::dialog::Form::new("TB 姬动作设置", 240, 104);
    let body = format!(
        "有 {count} 个动作的修改尚未应用。\n\n\
         保存全部：写入动作设置并关闭\n\
         放弃：丢弃这些修改并关闭\n\
         取消：返回设置继续编辑"
    );
    form.label(&body, 10, 8, 220, 64);
    form.button(1, "保存全部", 16, 80, 64, 16);
    form.button(DISCARD, "放弃", 88, 80, 64, 16);
    form.button(2, "取消", 160, 80, 64, 16);
    let mut choice = DraftChoice::Cancel;
    if let Err(error) = form.run(owner, |_, id| {
        choice = match id {
            1 => DraftChoice::Save,
            DISCARD => DraftChoice::Discard,
            _ => return false,
        };
        true
    }) {
        crate::dialog::error(owner, &format!("无法显示动作草稿关闭提示：{error}"));
    }
    choice
}
