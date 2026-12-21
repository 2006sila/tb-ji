use super::*;

impl Panel {
    pub fn open(owner: HWND, settings: &Settings, allow_size: bool) -> io::Result<Self> {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class_name = window::wide("TBJiNativeSettings");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            hIcon: unsafe { LoadIconW(instance, 1usize as *const u16) },
            cbWndExtra: chrome::EXTRA,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                return Err(error);
            }
        }
        let controls = INITCOMMONCONTROLSEX {
            dwSize: mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if unsafe { InitCommonControlsEx(&controls) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let thumbnails = Box::new(
            thumbnails::Thumbnails::new().map_err(|error| io::Error::other(error.to_string()))?,
        );
        let rounded_paint = chrome::RoundedPaint::start()?;
        let bounds = geometry::initial(owner, settings, STYLE, EX_STYLE, WIDTH, HEIGHT)?;
        let hwnd = unsafe {
            CreateWindowExW(
                EX_STYLE,
                class_name.as_ptr(),
                window::wide("TB 姬设置").as_ptr(),
                STYLE,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        chrome::round_window(hwnd);
        let panel = Self {
            hwnd,
            preview: Box::default(),
            thumbnails,
            action_busy: Cell::default(),
            manual: RefCell::default(),
            grid_offset: Cell::default(),
            grid_search: RefCell::default(),
            gallery_offset: Cell::default(),
            gallery_search: RefCell::default(),
            batch_selection: RefCell::default(),
            action_rows: RefCell::default(),
            action_clips: RefCell::default(),
            action_imported: Cell::default(),
            action_editable: Cell::default(),
            action_successors: RefCell::default(),
            action_drafts: RefCell::default(),
            paused_lines: Default::default(),
            preview_playing: Cell::default(),
            preview_seconds: Cell::default(),
            preview_modes: Cell::default(),
            fonts: RefCell::default(),
            layout_shape: Cell::default(),
            _rounded_paint: rounded_paint,
            focus_display: Cell::default(),
            close_hint_previous: RefCell::default(),
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner as isize);
        }
        for (id, title) in pages::titles() {
            panel.control(
                instance,
                "BUTTON",
                title,
                id,
                WS_TABSTOP | BS_OWNERDRAW as u32,
            )?;
        }
        for (id, title) in pages::LABELS {
            let style = match id {
                pages::ACTION_PREVIEW_NAME => SS_RIGHT | SS_ENDELLIPSIS,
                pages::ACTION_FOOTER => SS_RIGHT,
                _ => SS_NOPREFIX,
            };
            panel.control(instance, "STATIC", title, id, style)?;
        }
        for (id, title) in pages::NAV_GROUPS {
            panel.control(instance, "STATIC", title, id, 0)?;
        }
        panel.control(instance, "STATIC", "", FOCUS_STATUS, 0)?;
        for id in FOCUS_BUTTONS {
            panel.control(instance, "BUTTON", "", id, WS_TABSTOP)?;
        }
        panel.control(
            instance,
            "BUTTON",
            "保存当前时长",
            FOCUS_SAVE_PRESET,
            WS_TABSTOP,
        )?;
        panel.control(instance, "STATIC", "", FOCUS_PRESET_STATUS, SS_NOPREFIX)?;
        panel.control(instance, "STATIC", "", SYSTEM_STATUS, 0)?;
        for (id, title) in [
            (LAUNCH_AT_LOGIN, "登录 Windows 时启动"),
            (FULL_SCREEN_HIDE, "全屏时自动隐藏"),
            (RESUME_GREETING, "系统唤醒时打招呼"),
            (BATTERY_REACTIONS, "电源与电量互动"),
            (QUIET, "静默模式"),
        ] {
            panel.control(
                instance,
                "BUTTON",
                title,
                id,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            )?;
        }
        for (id, title) in [
            (BACKUP_EXPORT, "备份配置"),
            (BACKUP_RESTORE, "恢复配置"),
            (DIAGNOSTICS_EXPORT, "导出诊断"),
            (PRESETS_OPEN, "配置预设"),
            (REMINDERS_OPEN, "自定义提醒"),
            (UPDATE_CHECK, "检查更新"),
            (ACTION_HISTORY_OPEN, "动作历史"),
        ] {
            panel.control(instance, "BUTTON", title, id, WS_TABSTOP)?;
        }
        panel.control(instance, "STATIC", "", HOTKEY_STATUS, SS_NOPREFIX)?;
        for (id, title) in HOTKEY_FIELDS.into_iter().zip(crate::hotkeys::LABELS) {
            panel.control(instance, "STATIC", title, id + 100, SS_NOPREFIX)?;
            let combo = panel.control(
                instance,
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP
                    | CBS_DROPDOWNLIST as u32
                    | CBS_OWNERDRAWFIXED as u32
                    | CBS_HASSTRINGS as u32
                    | WS_VSCROLL,
            )?;
            add_combo_text(combo, "停用");
            for key in 1..=11 {
                add_combo_text(combo, &format!("Ctrl + Alt + F{key}"));
            }
        }
        let view = panel.control(instance, "STATIC", "", pages::PREVIEW, SS_OWNERDRAW)?;
        unsafe {
            SetWindowLongPtrW(
                view,
                GWLP_USERDATA,
                (&*panel.preview as *const RefCell<Preview>) as isize,
            );
        }
        panel.control(instance, "STATIC", "", pages::MATERIALS, 0)?;
        for (id, label, min, max) in SLIDERS
            .into_iter()
            .chain(WANDER_SLIDERS)
            .chain([SPEED_SLIDER, COOL_SLIDER])
        {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            panel.control(instance, "STATIC", "", id + 200, SS_RIGHT)?;
            let slider = panel.control(
                instance,
                "msctls_trackbar32",
                "",
                id,
                WS_TABSTOP | TBS_NOTICKS | TBS_FIXEDLENGTH,
            )?;
            unsafe {
                SendMessageW(slider, TBM_SETRANGEMIN, 0, min as isize);
                SendMessageW(slider, TBM_SETRANGEMAX, 1, max as isize);
            }
        }
        for (id, label) in CHECKBOXES.into_iter().chain(WANDER_CHECKS) {
            panel.control(
                instance,
                "BUTTON",
                label,
                id,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            )?;
        }
        for (id, label) in MEDIA_BUTTONS {
            panel.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (id, lines) in [
            (CUSTOM_LINES, &settings.custom_lines),
            (CLICK_LINES, &settings.press_squash_lines),
        ] {
            panel.control(
                instance,
                "EDIT",
                &lines.join("\r\n"),
                id,
                WS_TABSTOP
                    | WS_VSCROLL
                    | ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_WANTRETURN as u32,
            )?;
        }
        for (id, text, limit) in [
            (NAME_EDIT, settings.nickname.as_str(), 16usize),
            (BIRTH_EDIT, settings.birthday.as_str(), 5usize),
        ] {
            let edit = panel.control(
                instance,
                "EDIT",
                text,
                id,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
            )?;
            unsafe { SendMessageW(edit, EM_SETLIMITTEXT, limit, 0) };
        }
        for status in [CUSTOM_LINES_STATUS, CLICK_LINES_STATUS] {
            panel.control(instance, "STATIC", "", status, 0)?;
        }
        for id in [SPEECH_BACKGROUND, SPEECH_TEXT_COLOR] {
            panel.control(instance, "BUTTON", "", id, WS_TABSTOP)?;
        }
        panel.control(instance, "STATIC", "", MEDIA_STATUS, SS_NOPREFIX)?;
        for (id, label) in WANDER_COMBOS
            .into_iter()
            .chain(OTHER_COMBOS)
            .chain(bindings::combos())
        {
            panel.control(instance, "STATIC", label, id + 100, 0)?;
            let combo = panel.control(
                instance,
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP
                    | CBS_DROPDOWNLIST as u32
                    | CBS_OWNERDRAWFIXED as u32
                    | CBS_HASSTRINGS as u32
                    | WS_VSCROLL,
            )?;
            let add = |label: &str| add_combo_text(combo, label);
            match id {
                AUTO_PICK => (),
                _ if (bindings::AMBIENT..bindings::END).contains(&id) => (),
                AUTO_PERIOD => crate::motion::Period::ALL
                    .iter()
                    .for_each(|p| add(p.label())),
                AUTO_FESTIVAL => crate::motion::Festival::ALL
                    .iter()
                    .for_each(|f| add(f.label())),
                AUTO_CATEGORY => crate::motion::Category::ALL
                    .iter()
                    .for_each(|c| add(c.label())),
                CLICK_MODE => ["随机动作", "按压效果", "随机混合", "关闭动画", "动作＋按压"]
                    .into_iter()
                    .for_each(add),
                PRESS_MODE => ["Q 弹", "不倒翁", "组合", "关闭按压动画"]
                    .into_iter()
                    .for_each(add),
                SPEECH_FONT => SPEECH_FONTS.iter().for_each(|(_, label)| add(label)),
                WANDER_MODE => MODES.iter().for_each(|(_, label)| add(label)),
                WANDER_EDGE => ["允许离开边缘", "喜欢贴边"].into_iter().for_each(add),
                PROXIMITY_MODE => crate::proximity::MODES
                    .iter()
                    .for_each(|(_, label)| add(label)),
                WANDER_DURATION => DURATIONS.iter().for_each(|seconds| {
                    if *seconds == 0 {
                        add("一直运行");
                    } else {
                        add(&format!("{seconds} 秒"));
                    }
                }),
                FOCUS_PRESET => {}
                _ => unreachable!(),
            }
        }
        panel.create_action_controls(instance)?;
        panel.create_grid(instance)?;
        panel.create_gallery(instance)?;
        for (id, label) in [
            (bindings::PAGE, "动作联动"),
            (bindings::BACK, "返回台词"),
            (AUTO_PAGE, "自主活动与分类"),
            (AUTO_GRID, "分类与冷却"),
            (AUTO_BACK, "返回互动行为"),
            (AUTO_QUIET, "安静"),
            (AUTO_NORMAL, "日常"),
            (AUTO_LIVELY, "活泼"),
            (THROW_PAGE, "拖拽与甩抛"),
            (THROW_BACK, "返回互动行为"),
            (EMOTION_PAGE, "情绪互动"),
            (EMOTION_BACK, "返回互动行为"),
            (INTERACTION_EVENTS_OPEN, "互动事件"),
            (STATS_CLEAR, "清空统计"),
        ] {
            panel.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (id, label) in [
            (COMPANION_ROUTINE_TITLE, "作息节律"),
            (COMPANION_ROUTINE, ""),
            (COMPANION_STATS_TITLE, "陪伴统计"),
            (COMPANION_STATS, ""),
            (
                COMPANION_NOTE,
                "主动问候需开启随机台词。自定义台词可用 {称呼}。生日可留空。",
            ),
            (COMPANION_NAME_LABEL, "你的称呼"),
            (COMPANION_BIRTH_LABEL, "生日（MM-DD）"),
            (COMPANION_BIRTH_ERROR, ""),
        ] {
            panel.control(instance, "STATIC", label, id, SS_NOPREFIX)?;
        }
        panel.control(
            instance,
            "STATIC",
            "拖动角色时弹性跟随；松手后可把角色甩出去，并受重力下坠、落地反弹。\n\n\
             重力、反弹与撞击反馈只在「松手甩出角色」开启时可用。",
            THROW_NOTE,
            SS_NOPREFIX,
        )?;
        panel.control(
            instance,
            "STATIC",
            "连续点击、抚摸或反复拖动会影响她的心情。开启分区反馈后，点击头部、身体和脚部会有不同反应。\n\n\
             关闭总开关会暂停情绪互动，并保留各项设置。",
            EMOTION_NOTE,
            SS_NOPREFIX,
        )?;
        panel.control(
            instance,
            "BUTTON",
            "参与自主活动",
            AUTO_INCLUDE,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        for (id, label) in [
            (AUTO_STATUS, ""),
            (bindings::TITLE,"台词动作"),
            (bindings::EVENTS_TITLE,"事件动作"),
            (bindings::HELP,"先选台词，再选她说这句话时的动作。相同台词共用一个绑定。\n\n点击动作遵循「互动行为」中的点击模式。睡眠或播放其他动作时跳过联动。"),
            (AUTO_TITLE, "自主活动 · 分类权重"),
            (
                AUTO_HELP,
                "权重越大越常出现，0 表示不自动抽取。只计算有可用动作的分类。",
            ),
        ] {
            panel.control(instance, "STATIC", label, id, SS_NOPREFIX)?;
        }
        panel.control(
            instance,
            "BUTTON",
            "保存并关闭",
            CLOSE,
            WS_TABSTOP | BS_OWNERDRAW as u32,
        )?;
        panel.control(instance, "BUTTON", "", THEME, WS_TABSTOP)?;
        panel.create_manual(instance)?;
        help::install(hwnd)?;
        panel.set_theme(settings.settings_studio)?;
        panel.refresh(settings, allow_size);
        panel.populate_focus_presets(settings, "");
        panel.set_line_count(CUSTOM_LINES, settings.custom_lines.len(), 0);
        panel.set_line_count(CLICK_LINES, settings.press_squash_lines.len(), 0);
        pages::update_birthday_error(hwnd);
        pages::show(hwnd, pages::APPEARANCE_PAGE);
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(panel.item(pages::APPEARANCE_PAGE));
        }
        Ok(panel)
    }

    pub(super) fn control(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
        class: &str,
        text: &str,
        id: i32,
        style: u32,
    ) -> io::Result<HWND> {
        let style = if class == "BUTTON" && style & BS_TYPEMASK as u32 == BS_PUSHBUTTON as u32 {
            style | BS_OWNERDRAW as u32
        } else {
            style
        };
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                window::wide(class).as_ptr(),
                window::wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                self.hwnd,
                id as usize as _,
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let combo = class == "COMBOBOX";
        let kind = style & BS_TYPEMASK as u32;
        let check = class == "BUTTON"
            && [BS_AUTOCHECKBOX as u32, BS_AUTORADIOBUTTON as u32].contains(&kind);
        if combo || class == "BUTTON" || class == "msctls_trackbar32" {
            if unsafe {
                SetWindowSubclass(
                    hwnd,
                    Some(chrome::control_proc),
                    id as usize,
                    if combo {
                        1
                    } else if check {
                        0
                    } else {
                        2
                    },
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        } else if chrome::is_editor(id)
            && unsafe { SetWindowSubclass(hwnd, Some(chrome::edit_proc), id as usize, 0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(hwnd)
    }

    pub(super) fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id) }
    }

    fn create_action_controls(
        &self,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<()> {
        let combo_style = WS_TABSTOP
            | CBS_DROPDOWNLIST as u32
            | CBS_OWNERDRAWFIXED as u32
            | CBS_HASSTRINGS as u32
            | WS_VSCROLL;
        let list = self.control(
            instance,
            "LISTBOX",
            "动作库",
            ACTION_SELECT,
            WS_TABSTOP
                | LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | LBS_NOINTEGRALHEIGHT as u32,
        )?;
        let scroll = self.control(
            instance,
            "STATIC",
            "",
            ACTION_SCROLL,
            windows_sys::Win32::System::SystemServices::SS_NOTIFY,
        )?;
        unsafe {
            if SetWindowSubclass(
                list,
                Some(chrome::list_proc),
                ACTION_SELECT as usize,
                scroll as usize,
            ) == 0
                || SetWindowSubclass(
                    scroll,
                    Some(chrome::scroll_proc),
                    ACTION_SCROLL as usize,
                    list as usize,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            SetWindowLongPtrW(
                list,
                GWLP_USERDATA,
                (&*self.thumbnails as *const _) as isize,
            );
        }
        self.control(instance, "STATIC", "", ACTION_ID, SS_OWNERDRAW)?;
        self.control(instance, "STATIC", "", pages::ACTION_PROGRESS, SS_OWNERDRAW)?;
        self.control(instance, "STATIC", "0:00", pages::ACTION_TIME, SS_RIGHT)?;
        for id in ACTION_EDITS {
            let numeric = matches!(
                id,
                ACTION_FOOT_X | ACTION_FOOT_Y | ACTION_SCALE | ACTION_WEIGHT
            );
            let style = if numeric { ES_NUMBER as u32 } else { 0 };
            self.control(
                instance,
                "EDIT",
                "",
                id,
                WS_TABSTOP | ES_AUTOHSCROLL as u32 | style,
            )?;
        }
        let trigger = self.control(instance, "COMBOBOX", "", ACTION_TRIGGER, combo_style)?;
        for (_, label) in ACTION_TRIGGERS {
            add_combo_text(trigger, label);
        }
        self.control(instance, "COMBOBOX", "", ACTION_NEXT, combo_style)?;
        self.control(
            instance,
            "STATIC",
            search_accessibility::NAME,
            ACTION_QUERY_LABEL,
            SS_NOPREFIX,
        )?;
        self.control(
            instance,
            "EDIT",
            "",
            ACTION_QUERY,
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
        )?;
        let filter = self.control(instance, "COMBOBOX", "", ACTION_FILTER, combo_style)?;
        for filter_type in crate::action_library::FILTERS {
            add_combo_text(filter, filter_type.label());
        }
        unsafe { SendMessageW(filter, CB_SETCURSEL, 0, 0) };
        self.control(
            instance,
            "BUTTON",
            "禁止镜像",
            ACTION_NO_MIRROR,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        self.control(
            instance,
            "BUTTON",
            "启用此动作",
            ACTION_ENABLED,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        for (id, label) in [
            (ACTION_PREVIEW, "试播"),
            (ACTION_APPLY, "应用修改"),
            (ACTION_REMOVE, "移除动作"),
            (ACTION_PAGE_IMPORT, "导入视频"),
            (ACTION_PACK_IN, "导入动作包"),
            (ACTION_PACK_OUT, "导出动作包"),
            (ACTION_GROUP, "整组预览"),
            (ACTION_SEAM, "接缝对比"),
            (ACTION_SEAM_PREV, "上一帧"),
            (ACTION_SEAM_NEXT, "下一帧"),
            (ACTION_FAVORITE, "收藏"),
        ] {
            self.control(instance, "BUTTON", label, id, WS_TABSTOP)?;
        }
        for (id, label) in ACTION_BACKGROUNDS {
            let style = BS_AUTORADIOBUTTON as u32
                | if id == ACTION_BG {
                    WS_GROUP | WS_TABSTOP
                } else {
                    0
                };
            let button = self.control(instance, "BUTTON", label, id, style)?;
            if id == ACTION_BG {
                unsafe { SendMessageW(button, BM_SETCHECK, 1, 0) };
            }
        }
        self.control(
            instance,
            "BUTTON",
            "待机参考",
            ACTION_REFERENCE,
            WS_GROUP | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        )?;
        self.action_busy(false);
        Ok(())
    }
}
