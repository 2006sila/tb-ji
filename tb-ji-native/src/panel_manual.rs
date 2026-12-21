use super::*;
use crate::guide::{self, ARTICLES};
use windows_sys::Win32::Foundation::HINSTANCE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

pub(crate) const PAGE: i32 = pages::WELCOME;
pub(crate) const HELP: i32 = 2390;
pub(crate) const SEARCH: i32 = 2391;
pub(super) const SWITCH: i32 = 2392;
const QUICK: [&str; 10] = [
    "睡觉",
    "吸附",
    "生日",
    "摸头",
    "气泡",
    "台词",
    "倍速",
    "巡游",
    "快捷键",
    "备份",
];
pub(crate) const FIRST: i32 = 2400;
pub(super) const QUERY: i32 = FIRST;
pub(super) const TOPICS: i32 = FIRST + 1;
pub(super) const TITLE: i32 = FIRST + 2;
pub(super) const STATUS: i32 = FIRST + 3;
pub(super) const HINT: i32 = FIRST + 4;
const BODY: i32 = FIRST + 5;
const BACK: i32 = FIRST + 6;
const NEXT: i32 = FIRST + 7;
pub(super) const GO: i32 = FIRST + 8;
pub(crate) const REPLAY: i32 = FIRST + 9;
pub(crate) const DAILY: i32 = FIRST + 10;
const CLEAR: i32 = FIRST + 11;
pub(super) const CATEGORIES: i32 = FIRST + 12;
const TOPIC_NAMES: [&str; 10] = [
    "快速上手",
    "情绪互动",
    "动作中心",
    "自主活动",
    "桌面行为",
    "生活状态",
    "对话与台词",
    "实用功能",
    "系统联动",
    "常见问题",
];
pub(super) const END_CATEGORIES: i32 = CATEGORIES + TOPIC_NAMES.len() as i32;
const ROWS: usize = 6;
pub(crate) const END: i32 = END_CATEGORIES + ROWS as i32;

#[derive(Default)]
pub(super) struct State {
    topic: usize,
    results: Vec<usize>,
    hits: Vec<search::Hit>,
    finding: bool,
    pending: Option<(i32, i32)>,
    page: usize,
    detail: Option<usize>,
    origin: Option<i32>,
    clearing_query: bool,
}

impl State {
    fn search(&mut self, text: &str) {
        self.detail = None;
        self.origin = None;
        self.page = 0;
        if self.finding {
            self.hits = search::find(text);
            return;
        }
        let q = text.trim().to_lowercase();
        self.results.clear();
        self.results
            .extend(ARTICLES.iter().enumerate().filter_map(|(i, a)| {
                let matches = if q.is_empty() {
                    a.category == TOPIC_NAMES[self.topic]
                } else {
                    [a.title, a.category, a.body, a.hint]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&q))
                };
                matches.then_some(i)
            }));
        if !q.is_empty() {
            self.results
                .sort_by_key(|&i| !ARTICLES[i].title.to_lowercase().contains(&q));
        }
        if self.results.is_empty() && !q.is_empty() {
            for hit in search::find(text) {
                if let Some(index) = ARTICLES.iter().position(|a| a.target == hit.page) {
                    if !self.results.contains(&index) {
                        self.results.push(index);
                    }
                }
            }
        }
    }

    fn count(&self) -> usize {
        if self.finding {
            self.hits.len()
        } else {
            self.results.len()
        }
    }
}

pub(super) fn layout(width: i32, height: i32, place: &mut impl FnMut(i32, i32, i32, i32, i32)) {
    let card = pages::page_cards(width, height).preview;
    let x = card.left + 15;
    let w = card.right - x - 15;
    let bottom = card.bottom - 14;
    place(TOPICS, 185, 105, 166, 22);
    place(SWITCH, 355, 99, 116, 28);
    place(QUERY, 185, 134, 226, 27);
    place(CLEAR, 417, 134, 54, 27);
    for i in 0..10 {
        place(CATEGORIES + i, 185 + i % 2 * 146, 171 + i / 2 * 37, 140, 31);
    }
    place(DAILY, 185, 366, 286, 28);
    place(REPLAY, 185, 405, 286, 32);
    place(TITLE, x, 105, w, 42);
    let body_y = if w < 315 { 218 } else { 195 };
    place(STATUS, x, 150, w, body_y - 154);
    place(BODY, x, body_y, w, bottom - body_y - 72);
    place(HINT, x, 148, w, 28);
    for i in 0..ROWS as i32 {
        place(END_CATEGORIES + i, x, 178 + i * 38, w, 32);
    }
    place(GO, x, bottom - 66, w, 29);
    let half = (w - 8) / 2;
    place(BACK, x, bottom - 28, half, 28);
    place(NEXT, x + half + 8, bottom - 28, half, 28);
}

impl Panel {
    pub(super) fn create_manual(&self, instance: HINSTANCE) -> io::Result<()> {
        self.control(instance, "BUTTON", "?", HELP, WS_TABSTOP)?;
        self.control(instance, "BUTTON", "搜索设置", SEARCH, WS_TABSTOP)?;
        self.control(instance, "BUTTON", "查找设置  ›", SWITCH, WS_TABSTOP)?;
        for id in help::INLINE..help::END {
            self.control(instance, "BUTTON", "?", id, WS_TABSTOP)?;
        }
        for id in FIRST..END {
            let (class, label, style) = match id {
                TOPICS => ("STATIC", "搜索或选择分类", SS_NOPREFIX),
                TITLE | STATUS | HINT => ("STATIC", "", SS_NOPREFIX),
                BODY => (
                    "EDIT",
                    "",
                    WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                ),
                QUERY => ("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32),
                DAILY => (
                    "BUTTON",
                    "每天最多一条玩法提示",
                    WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                ),
                _ => (
                    "BUTTON",
                    match id {
                        CLEAR => "清空",
                        GO => "前往相关设置  ›",
                        REPLAY => "重新开始新手教程",
                        CATEGORIES..END_CATEGORIES => TOPIC_NAMES[(id - CATEGORIES) as usize],
                        _ => "",
                    },
                    WS_TABSTOP,
                ),
            };
            self.control(instance, class, label, id, style)?;
        }
        Ok(())
    }

    fn set_manual_labels(&self, finding: bool) {
        let text = |id, label: &str| unsafe {
            SetWindowTextW(self.item(id), window::wide(label).as_ptr());
        };
        text(
            TOPICS,
            if finding {
                "搜索设置  ·  Ctrl+F"
            } else {
                "搜索或选择分类"
            },
        );
        text(
            SWITCH,
            if finding {
                "查相关教程  ›"
            } else {
                "查找设置  ›"
            },
        );
        let labels = if finding { &QUICK } else { &TOPIC_NAMES };
        for (index, label) in labels.iter().enumerate() {
            text(CATEGORIES + index as i32, label);
        }
    }

    pub(crate) fn open_help(&self, id: i32) {
        let origin = self.current_page();
        let index = help::destination(id, origin);
        let mut s = self.manual.borrow_mut();
        if s.finding {
            // Inline help can follow a result jump without visiting the guide list.
            s.finding = false;
            self.set_manual_labels(false);
        }
        s.topic = TOPIC_NAMES
            .iter()
            .position(|&topic| topic == ARTICLES[index].category)
            .unwrap();
        if !self.text(QUERY).is_empty() {
            s.clearing_query = true;
            unsafe {
                SetWindowTextW(self.item(QUERY), window::wide("").as_ptr());
            }
        }
        s.search("");
        s.detail = s.results.iter().position(|&i| i == index);
        s.origin = Some(origin);
        self.manual_page(PAGE);
    }

    pub(crate) fn finish_search_navigation(&self, target: i32) {
        if target == SEARCH {
            unsafe {
                SetFocus(self.item(QUERY));
                SendMessageW(
                    self.item(QUERY),
                    windows_sys::Win32::UI::Controls::EM_SETSEL,
                    0,
                    -1,
                );
            }
            return;
        }
        let Some((page, mut field)) = self.manual.borrow_mut().pending.take() else {
            return;
        };
        if page != target {
            return;
        }
        unsafe {
            // Do not change the user's click mode just to reveal a conditional setting.
            if IsWindowVisible(self.item(field)) == 0 {
                if page == grid::INTERACT {
                    field = CLICK_MODE;
                } else if page == ACTION_PAGE {
                    SendMessageW(self.item(pages::ADVANCED), BM_CLICK, 0, 0);
                }
            }
            let control = self.item(field);
            if IsWindowEnabled(control) != 0 && IsWindowVisible(control) != 0 {
                SetFocus(control);
            }
        }
        chrome::highlight(self.hwnd, field);
    }

    fn manual_page(&self, target: i32) {
        unsafe {
            PostMessageW(
                GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as HWND,
                PAGE_REQUESTED,
                self.hwnd as usize,
                target as isize,
            );
        }
    }

    pub(crate) fn manual_command(&self, id: i32, settings: &Settings) {
        let mut s = self.manual.borrow_mut();
        if id == QUERY && mem::take(&mut s.clearing_query) {
            return;
        }
        if !matches!(self.current_page(), PAGE | SEARCH) {
            return;
        }
        match id {
            CATEGORIES..END_CATEGORIES if s.finding => {
                let term = QUICK[(id - CATEGORIES) as usize];
                unsafe {
                    SetWindowTextW(self.item(QUERY), window::wide(term).as_ptr());
                }
                return;
            }
            QUERY => s.search(&self.text(QUERY)),
            CLEAR | CATEGORIES..END_CATEGORIES => {
                if id != CLEAR {
                    s.topic = (id - CATEGORIES) as usize;
                }
                unsafe {
                    SetWindowTextW(self.item(QUERY), window::wide("").as_ptr());
                }
                s.search("");
            }
            END_CATEGORIES..END => {
                let pos = s.page * ROWS + (id - END_CATEGORIES) as usize;
                if s.finding {
                    if let Some(&hit) = s.hits.get(pos) {
                        let page = hit.page;
                        s.pending = Some((page, hit.field));
                        self.manual_page(page);
                    }
                    return;
                } else if pos < s.results.len() {
                    s.detail = Some(pos);
                }
            }
            BACK => {
                if let Some(page) = s.origin.take() {
                    self.manual_page(page);
                    return;
                }
                if let Some(pos) = s.detail.take() {
                    s.page = pos / ROWS;
                } else {
                    s.page = s.page.saturating_sub(1);
                }
            }
            NEXT => {
                if let Some(pos) = s.detail {
                    if pos + 1 < s.results.len() {
                        s.detail = Some(pos + 1);
                    }
                } else if (s.page + 1) * ROWS < s.count() {
                    s.page += 1;
                }
            }
            GO => {
                if let Some(pos) = s.detail {
                    let target = ARTICLES[s.results[pos]].target;
                    s.origin = None;
                    self.manual_page(target);
                    return;
                }
            }
            _ => {}
        }
        drop(s);
        self.refresh_manual(settings);
    }

    pub(crate) fn refresh_manual(&self, settings: &Settings) {
        let page = self.current_page();
        if !matches!(page, PAGE | SEARCH) {
            return;
        }
        let mut s = self.manual.borrow_mut();
        let query = self.text(QUERY);
        let finding = page == SEARCH;
        let switching = s.finding != finding;
        if switching || (s.count() == 0 && query.trim().is_empty()) {
            s.finding = finding;
            s.search(&query);
        }
        let detail = s.detail.is_some();
        let text = |id, label: &str| unsafe {
            SetWindowTextW(self.item(id), window::wide(label).as_ptr());
        };
        unsafe {
            SendMessageW(
                self.item(DAILY),
                BM_SETCHECK,
                settings.daily_tips as usize,
                0,
            );
            for id in CATEGORIES..END_CATEGORIES {
                let i = (id - CATEGORIES) as usize;
                SetWindowLongPtrW(
                    self.item(id),
                    GWLP_USERDATA,
                    isize::from(if finding {
                        query.trim() == QUICK[i]
                    } else {
                        (query.trim().is_empty() || s.origin.is_some()) && i == s.topic
                    }),
                );
            }
            if switching {
                self.set_manual_labels(finding);
            }
            let (back, next) = if let Some(pos) = s.detail {
                let index = s.results[pos];
                let article = &ARTICLES[index];
                text(TITLE, article.title);
                text(STATUS, &guide::status(index, settings));
                text(BODY, &article.body.replace("\n", "\r\n"));
                text(
                    BACK,
                    if s.origin.is_some() {
                        "‹ 返回设置"
                    } else {
                        "‹ 返回列表"
                    },
                );
                text(NEXT, "下一篇 ›");
                (true, pos + 1 < s.results.len())
            } else {
                let label = match (finding, query.trim().is_empty()) {
                    (true, true) => "常用设置",
                    (false, true) => TOPIC_NAMES[s.topic],
                    _ => "搜索结果",
                };
                let unit = if finding { "项" } else { "篇" };
                text(TITLE, &format!("{label}   ·   {} {unit}", s.count()));
                text(
                    HINT,
                    if s.count() == 0 {
                        "未找到，试试“点击”或“电量”。"
                    } else if finding {
                        "点击定位，回车打开首项。"
                    } else {
                        "选一篇查看方法和当前设置。"
                    },
                );
                for (row, pos) in (s.page * ROWS..s.count()).take(ROWS).enumerate() {
                    let id = END_CATEGORIES + row as i32;
                    if finding {
                        let hit = s.hits[pos];
                        text(id, &format!("{}  ·  {}", hit.section, hit.title));
                    } else {
                        text(id, ARTICLES[s.results[pos]].title);
                    }
                }
                text(BACK, "‹ 上一页");
                text(NEXT, "下一页 ›");
                (s.page > 0, (s.page + 1) * ROWS < s.count())
            };
            EnableWindow(self.item(BACK), back.into());
            EnableWindow(self.item(NEXT), next.into());
            for id in FIRST..END {
                let visible = match id {
                    STATUS | BODY | GO => detail,
                    DAILY | REPLAY => !finding,
                    HINT => !detail,
                    END_CATEGORIES..END => {
                        !detail && s.page * ROWS + ((id - END_CATEGORIES) as usize) < s.count()
                    }
                    _ => true,
                };
                ShowWindow(self.item(id), if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
        self.redraw();
    }
}

#[test]
fn quick_terms_have_destinations_and_related_guides() {
    let mut state = State::default();
    for term in QUICK {
        state.finding = true;
        state.search(term);
        assert!(!state.hits.is_empty(), "{term}");
        state.finding = false;
        state.search(term);
        assert!(!state.results.is_empty(), "{term}");
    }
}

#[test]
fn every_topic_has_guidance_and_search_works_across_categories() {
    let mut state = State::default();
    for i in 0..TOPIC_NAMES.len() {
        state.topic = i;
        state.search("");
        assert!(!state.results.is_empty(), "{}", TOPIC_NAMES[i]);
    }
    state.search(" 摸头 ");
    assert!(state
        .results
        .iter()
        .any(|&i| ARTICLES[i].category == "情绪互动"));
    state.search("不存在的操作123xyz");
    assert!(state.results.is_empty());
}
