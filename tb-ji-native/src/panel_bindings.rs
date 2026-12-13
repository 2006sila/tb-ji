use super::*;
use crate::{motion::Catalog, speech_lines};

pub const PAGE: i32 = 1500;
pub const BACK: i32 = 1501;
pub const HELP: i32 = 1502;
pub const TITLE: i32 = 1503;
pub const EVENTS_TITLE: i32 = 1504;
pub const AMBIENT: i32 = 1510;
pub const CLICK: i32 = 1512;
pub const FIRST_EVENT: i32 = 1514;
pub const EVENTS: [(&str, &str); 8] = [
    ("focus_start", "专注开始"),
    ("focus_reminder", "专注将结束"),
    ("focus_end", "专注结束"),
    ("break_start", "休息开始"),
    ("break_end", "休息结束"),
    ("recycle_done", "回收成功"),
    ("recycle_warning", "回收有异常"),
    ("work_done", "脚本任务完成"),
];
pub const END: i32 = FIRST_EVENT + EVENTS.len() as i32;
pub fn combos() -> impl Iterator<Item = (i32, &'static str)> {
    [
        (AMBIENT, "随机台词"),
        (AMBIENT + 1, "对应动作"),
        (CLICK, "点击台词"),
        (CLICK + 1, "对应动作"),
    ]
    .into_iter()
    .chain(
        EVENTS
            .iter()
            .enumerate()
            .map(|(i, &(_, label))| (FIRST_EVENT + i as i32, label)),
    )
}

fn lines(settings: &Settings, id: i32) -> impl Iterator<Item = &str> {
    let click = id == CLICK;
    speech_lines::choices(
        if click {
            &settings.press_squash_lines
        } else {
            &settings.custom_lines
        },
        click,
    )
}

impl Panel {
    pub(crate) fn binding_list(&self, settings: &Settings, catalog: &Catalog) {
        for id in [AMBIENT, CLICK] {
            let list = self.item(id);
            unsafe {
                SendMessageW(list, CB_RESETCONTENT, 0, 0);
            }
            for (row, line) in lines(settings, id).enumerate() {
                add_combo_text(list, &format!("{}. {line}", row + 1));
            }
            unsafe {
                SendMessageW(list, CB_SETCURSEL, 0, 0);
            }
            self.binding_actions(id + 1, settings, catalog);
        }
        for id in FIRST_EVENT..END {
            self.binding_actions(id, settings, catalog);
        }
    }

    fn binding_key<'a>(&self, id: i32, settings: &'a Settings) -> Option<&'a str> {
        if id >= FIRST_EVENT {
            Some(EVENTS[(id - FIRST_EVENT) as usize].0)
        } else {
            lines(settings, id - 1).nth(self.combo_index(id - 1)?)
        }
    }

    fn binding_actions(&self, id: i32, settings: &Settings, catalog: &Catalog) {
        let Some(key) = self.binding_key(id, settings) else {
            return;
        };
        let map = if id == AMBIENT + 1 {
            &settings.ambient_actions
        } else if id == CLICK + 1 {
            &settings.click_actions
        } else {
            &settings.event_actions
        };
        let current = map.get(key);
        let list = self.item(id);
        unsafe {
            SendMessageW(list, CB_RESETCONTENT, 0, 0);
        }
        add_combo_text(
            list,
            if id == CLICK + 1 {
                "按点击设置"
            } else if id >= FIRST_EVENT && key == "work_done" {
                "使用素材包默认值"
            } else {
                "不播放动作"
            },
        );
        let mut selected = 0;
        for (index, action) in catalog.actions.iter().enumerate() {
            if !action.editable() || !action.enabled() || action.options.trigger.is_sleep() {
                continue;
            }
            let row = unsafe {
                SendMessageW(
                    list,
                    CB_ADDSTRING,
                    0,
                    window::wide(&action.label).as_ptr() as isize,
                ) as usize
            };
            unsafe {
                SendMessageW(list, CB_SETITEMDATA, row, index as isize);
            }
            if current == Some(&action.id) {
                selected = row;
            }
        }
        if let Some(unavailable) = current.filter(|_| selected == 0) {
            selected = unsafe { SendMessageW(list, CB_GETCOUNT, 0, 0) as usize };
            let label = catalog
                .index_by_id(unavailable)
                .map_or(unavailable, |index| &catalog.actions[index].label);
            add_combo_text(list, &format!("不可用 · {label}"));
            unsafe {
                SendMessageW(list, CB_SETITEMDATA, selected, -1);
            }
        }
        unsafe {
            SendMessageW(list, CB_SETCURSEL, selected, 0);
        }
    }

    pub(crate) fn binding_field(
        &self,
        id: i32,
        settings: &mut Settings,
        catalog: &Catalog,
    ) -> bool {
        if matches!(id, AMBIENT | CLICK) {
            self.binding_actions(id + 1, settings, catalog);
            return false;
        }
        let Some(row) = self.combo_index(id) else {
            return false;
        };
        let Some(key) = self.binding_key(id, settings).map(str::to_owned) else {
            return false;
        };
        let map = if id == AMBIENT + 1 {
            &mut settings.ambient_actions
        } else if id == CLICK + 1 {
            &mut settings.click_actions
        } else {
            &mut settings.event_actions
        };
        if row == 0 {
            return map.remove(&key).is_some();
        }
        let index = unsafe { SendMessageW(self.item(id), CB_GETITEMDATA, row, 0) };
        let Some(action) = catalog.actions.get(index as usize) else {
            return false;
        };
        map.insert(key, action.id.clone());
        true
    }
}
