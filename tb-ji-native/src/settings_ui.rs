use super::*;

impl Pet {
    pub(super) fn show_settings(&mut self) -> Result<()> {
        if let Some(panel) = &self.panel {
            panel.bring_to_front();
        } else {
            self.panel = Some(Panel::open(
                self.hwnd,
                &self.store.settings,
                self.fixed_pixels.is_none(),
            )?);
            self.panel
                .as_ref()
                .unwrap()
                .refresh_focus(&self.store.settings);
        }
        self.refresh_media();
        self.refresh_system();
        self.dirty = true;
        Ok(())
    }

    pub(super) fn save_and_close_settings(&mut self) {
        if self.close_blocked() {
            self.panel.as_ref().unwrap().show_close_blocked();
            return;
        }
        if !self.confirm_action_drafts() {
            return;
        }
        if let Err(error) = self.record_panel_bounds() {
            eprintln!("读取设置窗口位置失败：{error}");
        }
        match self.save() {
            Ok(()) => {
                // Let the decoder release its buffers while Win32 destroys the controls.
                let _ = self.worker.requests.send(Request::ActionPreviewStop);
                self.panel = None;
                self.action_ui.remove_pending = None;
                self.show_seam_status(false);
            }
            Err(error) => {
                let title = window::wide("无法保存 TB 姬设置");
                let detail = window::wide(&error.to_string());
                let owner = self.panel.as_ref().unwrap().hwnd;
                unsafe {
                    MessageBoxW(owner, detail.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
                }
            }
        }
    }

    pub(super) fn record_panel_bounds(&mut self) -> io::Result<()> {
        if let Some(panel) = &self.panel {
            if panel.record_bounds(&mut self.store.settings)? {
                self.changed();
            }
        }
        Ok(())
    }

    pub(super) fn refresh_system(&self) {
        if let Some(panel) = &self.panel {
            let status = self.system_status.as_deref().unwrap_or(if self.production {
                "由当前 Windows 用户的登录启动项管理。"
            } else {
                "此试用配置使用独立设置。登录启动在切换到正式配置后可用。"
            });
            panel.refresh_system(
                self.production && self.store.settings.launch_at_login,
                self.production,
                status,
            );
            panel.refresh_desktop_options(
                &self.store.settings,
                self.modes.quiet(),
                self.hotkey_status.as_deref(),
            );
            panel.set_profile_busy(self.profile_job.is_some());
        }
    }

    pub(super) fn export_diagnostics(&mut self, path: &std::path::Path) {
        let export = || -> io::Result<()> {
            if path.try_exists()? {
                let output = path.canonicalize()?;
                for protected in [self.store.path().to_owned(), self.store.backup_path()] {
                    if protected.try_exists()? && output == protected.canonicalize()? {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "请选择不同于当前配置及其备份的路径",
                        ));
                    }
                }
            }
            diagnostics::export(path)
        };
        self.system_status = Some(match export() {
            Ok(()) => "已导出诊断报告。".into(),
            Err(error) => {
                diagnostics::note(Code::DiagnosticsExport);
                format!("无法导出诊断：{error}")
            }
        });
        self.refresh_system();
    }

    pub(super) fn set_startup(&mut self, enabled: bool) {
        if self.production {
            let previous = self.store.settings.launch_at_login;
            let update = (|| -> Result<()> {
                startup::sync(enabled)?;
                self.store.settings.launch_at_login = enabled;
                self.changed();
                if let Err(save) = self.save() {
                    self.store.settings.launch_at_login = previous;
                    self.changed();
                    startup::sync(previous)
                        .map_err(|error| format!("{save}；恢复登录启动项失败：{error}"))?;
                    return Err(save);
                }
                Ok(())
            })();
            self.system_status = update.err().map(|error| {
                let message = format!("登录启动设置失败：{error}");
                eprintln!("{message}");
                message
            });
        }
        self.refresh_system();
    }

    pub(super) fn set_field(&mut self, field: i32, value: isize) -> Result<()> {
        if self.profile_job.is_some() {
            return Ok(());
        }
        match field {
            panel::PRESETS_OPEN => return self.preset_command(107),
            panel::REMINDERS_OPEN => return self.edit_reminders(),
            panel::UPDATE_CHECK => return self.check_updates(),
            panel::ACTION_HISTORY_OPEN => return self.show_play_history(),
            panel::INTERACTION_EVENTS_OPEN => return self.edit_interaction_events(),
            _ => {}
        }
        use panel::manual;
        if field == manual::HELP || (panel::help::INLINE..panel::help::END).contains(&field) {
            self.panel.as_ref().unwrap().open_help(field);
            return Ok(());
        }
        if (manual::FIRST..manual::END).contains(&field) {
            match field {
                manual::REPLAY => return self.replay_tutorial(),
                manual::DAILY => {
                    self.store.settings.daily_tips = value != 0;
                    self.changed();
                }
                _ => self
                    .panel
                    .as_ref()
                    .unwrap()
                    .manual_command(field, &self.store.settings),
            }
            return Ok(());
        }
        if matches!(
            field,
            panel::ROUTINE_ENABLED | panel::STATS_ENABLED | panel::STATS_CLEAR | panel::NAME_ON
                ..=panel::ANNIV_ON
        ) {
            self.companion_field(field, value != 0);
            if matches!(field, panel::NAME_ON | panel::NAME_EDIT) {
                self.refresh_bubble()?;
            }
            return Ok(());
        }
        if field == panel::THEME {
            let studio = !self.store.settings.settings_studio;
            self.panel.as_ref().unwrap().set_theme(studio)?;
            self.store.settings.settings_studio = studio;
            self.changed();
            self.dirty = true;
            return Ok(());
        }
        if (panel::bindings::AMBIENT..panel::bindings::END).contains(&field) {
            if self.panel.as_ref().unwrap().binding_field(
                field,
                &mut self.store.settings,
                &self.catalog,
            ) {
                self.changed();
            }
            return Ok(());
        }
        if (panel::AUTO_PICK..=panel::AUTO_COOL).contains(&field)
            || matches!(field, panel::AUTO_PERIOD | panel::AUTO_FESTIVAL)
        {
            self.activity_field(field, value);
            self.mastered(hints::Skill::Auto);
            return Ok(());
        }
        if (panel::AUTO_QUIET..=panel::AUTO_LIVELY).contains(&field) {
            self.store.settings.autonomy_enabled = field != panel::AUTO_QUIET;
            if field != panel::AUTO_QUIET {
                self.store.settings.autonomy_interval_seconds =
                    if field == panel::AUTO_NORMAL { 60 } else { 20 };
            }
            self.reset_autonomy();
            self.changed();
            if self.store.settings.autonomy_enabled {
                self.offer_hint(hints::Skill::Auto);
            }
            let panel = self.panel.as_ref().unwrap();
            for key in [panel::AUTO_ENABLED, panel::AUTO_INTERVAL] {
                panel.refresh_field(&self.store.settings, self.fixed_pixels.is_none(), key);
            }
            return Ok(());
        }
        if action_ui::is_field(field) {
            return self.action_field(field);
        }
        if field == panel::LAUNCH_AT_LOGIN {
            self.set_startup(value != 0);
            return Ok(());
        }
        let picker = match field {
            panel::BACKUP_EXPORT => Some(file_picker::Operation::Profile { export: true }),
            panel::BACKUP_RESTORE => Some(file_picker::Operation::Profile { export: false }),
            panel::DIAGNOSTICS_EXPORT => Some(file_picker::Operation::Diagnostics),
            _ => None,
        };
        if let Some(operation) = picker {
            self.open_file_picker(operation);
            return Ok(());
        }
        if field == panel::QUIET {
            return self.toggle_quiet();
        }
        if let Some(slot) = panel::HOTKEY_FIELDS.iter().position(|&id| id == field) {
            let key = u8::try_from(value).expect("shortcut selection fits in a byte");
            self.hotkey_status = match self.hotkeys.set(slot, key) {
                Ok(()) => {
                    self.store.settings.hotkeys[slot] = key;
                    self.changed();
                    None
                }
                Err(error) => Some(format!("{}：{error}", hotkeys::LABELS[slot])),
            };
            self.refresh_system();
            return Ok(());
        }
        if matches!(
            field,
            panel::AVATAR_DIRECT
                ..=panel::BACKGROUND_RESET
                    | panel::FONT_OPEN
                    | panel::FONT_RESET
                    | panel::ACTION_IMPORT
        ) {
            return self.media_field(field, value);
        }
        if (panel::WANDER_ENABLED..=panel::WANDER_PAUSE).contains(&field) {
            self.stop_walk_playback()?;
            self.wander_field(field, value);
            return Ok(());
        }
        if matches!(field, panel::CUSTOM_LINES | panel::CLICK_LINES) {
            let panel = self.panel.as_mut().unwrap();
            let lines = panel.read_line_edit(field);
            let settings = &mut self.store.settings;
            let click = field == panel::CLICK_LINES;
            let (target, bindings) = if click {
                (
                    &mut settings.press_squash_lines,
                    &mut settings.click_actions,
                )
            } else {
                (&mut settings.custom_lines, &mut settings.ambient_actions)
            };
            if *target != lines {
                speech_lines::reconcile_bindings(
                    &lines,
                    click,
                    bindings,
                    &mut panel.paused_lines[usize::from(click)],
                );
                *target = lines;
                self.changed();
            }
            return Ok(());
        }
        if matches!(field, panel::SPEECH_BACKGROUND | panel::SPEECH_TEXT_COLOR) {
            return self.choose_bubble_color(field);
        }
        let enabled = value != 0;
        if self.physics.flying()
            && (matches!(field, panel::PIN | panel::SCALE)
                || enabled && matches!(field, panel::FOLLOW | panel::THROUGH)
                || field == panel::DRAG_THROW && !enabled)
        {
            self.settle_throw()?;
        }
        let settings = &mut self.store.settings;
        let mut preset_status = None;
        match field {
            panel::SCALE if self.fixed_pixels.is_none() && !settings.pet_size_locked => {
                settings.scale = value.clamp(15, 140) as f64 / 100.
            }
            panel::SQUASH => settings.squash_strength = value.clamp(0, 100) as f64,
            panel::OPACITY => settings.speech_opacity = value.clamp(35, 100) as f64 / 100.,
            panel::SPEECH_INTERVAL => settings.speech_interval_minutes = value.clamp(1, 120) as f64,
            panel::SPEECH_WIDTH if !settings.speech_size_locked => {
                settings.speech_width = value.clamp(40, 414) as f64
            }
            panel::SPEECH_HEIGHT if !settings.speech_size_locked => {
                settings.speech_height = value.clamp(28, 594) as f64
            }
            panel::SPEECH_X => settings.speech_text_x = value.clamp(-80, 160) as f64,
            panel::SPEECH_Y => settings.speech_text_y = value.clamp(-50, 200) as f64,
            panel::SPEECH_SIZE_LOCK => settings.speech_size_locked = enabled,
            panel::SPEECH_FOLLOW => self.set_speech_follow(enabled),
            panel::SPEECH_POSITION_LOCK => settings.speech_position_locked = enabled,
            panel::SPEECH_FONT if settings.speech_font_path.is_none() => {
                settings.speech_font_family = panel::SPEECH_FONTS[value as usize].0.into();
            }
            panel::SIZE_LOCK => settings.pet_size_locked = enabled,
            panel::PRESS_MODE => {
                use press_motion::Mode;
                settings.press_effect_mode = Mode::ALL.get(value as usize).copied();
                settings.press_squash_enabled =
                    matches!(settings.press_effect_mode, Some(Mode::Squash | Mode::Combo));
                settings.press_wobble_enabled =
                    matches!(settings.press_effect_mode, Some(Mode::Wobble | Mode::Combo));
            }
            panel::PRESS_HOLD => settings.press_squash_hold = enabled,
            panel::PRESS_RANDOM => settings.press_random_enabled = enabled,
            panel::PRESS_RANDOM_COUNT => settings.press_random_count_enabled = enabled,
            panel::PRESS_SQUASH_COUNT => {
                settings.press_squash_count =
                    value.clamp(1, config::PRESS_COUNT_MAX as isize) as f64
            }
            panel::PRESS_WOBBLE_COUNT => {
                settings.press_wobble_count =
                    value.clamp(1, config::PRESS_COUNT_MAX as isize) as f64
            }
            panel::PRESS_SQUASH_SPEED => {
                settings.press_squash_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::PRESS_WOBBLE_SPEED => {
                settings.press_wobble_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::PRESS_COMBO_SPEED => {
                settings.press_combo_speed = value.clamp(25, 300) as f64 / 100.
            }
            panel::MIRROR => settings.mirrored = enabled,
            panel::TURN => settings.mirror_on_move = enabled,
            panel::HIDE_GEAR => settings.settings_button_hidden = enabled,
            panel::FULL_SCREEN_HIDE => settings.full_screen_hide = enabled,
            panel::RESUME_GREETING => settings.resume_greeting = enabled,
            panel::BATTERY_REACTIONS => settings.battery_reactions = enabled,
            panel::SPEECH => settings.speech_enabled = enabled,
            panel::KEEP_SPEECH => settings.speech_always_visible = enabled,
            panel::SNAP => settings.edge_snap_enabled = enabled,
            panel::DRAG_ELASTIC => settings.drag_elastic = enabled,
            panel::DRAG_THROW => settings.drag_throw = enabled,
            panel::THROW_GRAVITY => settings.throw_gravity = enabled,
            panel::THROW_BOUNCE => settings.throw_bounce = enabled,
            panel::IMPACT_FEEDBACK => settings.impact_feedback = enabled,
            panel::SNAP_DISTANCE => settings.edge_snap_distance = value.clamp(0, 160) as f64,
            panel::RETURN_EDGE => settings.drag_return_to_edge_enabled = enabled,
            panel::PIN if !settings.follow_mouse => settings.bottom_pinned = enabled,
            panel::FOLLOW => {
                if enabled && settings.click_through {
                    window::set_click_through(self.hwnd, false)?;
                }
                settings.follow_mouse = enabled;
                if enabled {
                    settings.click_through = false;
                    settings.bottom_pinned = false;
                }
            }
            panel::FOLLOW_INTERVAL => {
                settings.follow_mouse_interval_ms = value.clamp(1, 100) as f64
            }
            panel::PEEK => settings.auto_peek_enabled = enabled,
            panel::PEEK_VISIBLE => settings.peek_visible_pixels = value.clamp(24, 180) as f64,
            panel::PEEK_TRIGGER => settings.peek_trigger_distance = value.clamp(8, 240) as f64,
            panel::PROXIMITY => settings.proximity_reaction_enabled = enabled,
            panel::PROXIMITY_RADIUS => {
                settings.proximity_reaction_distance = value.clamp(60, 480) as f64
            }
            panel::PROXIMITY_AMPLITUDE => {
                settings.proximity_reaction_amplitude = value.clamp(0, 500) as f64
            }
            panel::PROXIMITY_MODE => {
                settings.proximity_reaction_mode = proximity::Mode::from_index(value as usize)
            }
            panel::CLICK_MODE => {
                use config::ClickMode::*;
                settings.click_mode = [Random, Press, Mixed, Off, Together][value as usize];
            }
            panel::EMOTION_ENABLED => settings.emotion_enabled = enabled,
            panel::EMOTION_CLICKS => settings.emotion_clicks = enabled,
            panel::EMOTION_PET => settings.emotion_pet = enabled,
            panel::EMOTION_ZONES => settings.emotion_zones = enabled,
            panel::EMOTION_DRAG => settings.emotion_drag = enabled,
            panel::EMOTION_AUTO => settings.emotion_auto = enabled,
            panel::EMOTION_LINES => settings.emotion_lines = enabled,
            panel::IDLE_INTERVAL => settings.idle_interval_seconds = value.clamp(30, 600) as f64,
            panel::IDLE_ACTIONS => settings.idle_actions_enabled = enabled,
            panel::VIDEO_WALK => settings.video_walk = enabled,
            panel::AUTO_ENABLED => settings.autonomy_enabled = enabled,
            panel::AUTO_INTERVAL => {
                settings.autonomy_interval_seconds = value.clamp(15, 600) as u16
            }
            panel::GROUP_FIRST..=panel::GROUP_LAST => {
                settings.category_weights[(field - panel::GROUP_FIRST) as usize] =
                    value.clamp(0, 100) as u16
            }
            panel::IDLE_ENABLED => settings.idle_state_enabled = enabled,
            panel::IDLE_DELAY => settings.idle_delay_seconds = value.clamp(30, 1800) as f64,
            panel::SLEEP_DELAY => settings.sleep_delay_seconds = value.clamp(60, 3600) as f64,
            panel::IDLE_SNAP => settings.idle_snap_enabled = enabled,
            panel::IDLE_WAKE => settings.idle_wake_on_input = enabled,
            panel::DREAM_TALK => settings.dream_talk = enabled,
            panel::BREAK_NUDGE => {
                settings.break_nudge = enabled;
                self.companion.reset_break();
            }
            panel::AUTO_PAIRS => settings.auto_pairs = enabled,
            panel::RANDOM_SLEEP => settings.random_sleep = enabled,
            panel::FOCUS_ENABLED => self.set_focus_enabled(enabled)?,
            panel::FOCUS_NOTIFY => settings.focus_notify_windows = enabled,
            panel::FOCUS_MINUTES => settings.focus_duration_minutes = value.clamp(5, 180) as f64,
            panel::BREAK_MINUTES => settings.break_duration_minutes = value.clamp(1, 60) as f64,
            panel::FOCUS_PRESET => {
                let index = value as usize;
                if let Some(preset) = focus_presets::get(&settings.focus_presets, index) {
                    settings.focus_preset = index;
                    settings.focus_duration_minutes = preset.focus_minutes as f64;
                    settings.break_duration_minutes = preset.break_minutes as f64;
                }
            }
            panel::FOCUS_SAVE_PRESET => {
                let outcome = focus_presets::save(
                    &mut settings.focus_presets,
                    settings.focus_preset,
                    settings.focus_duration_minutes.round() as u64,
                    settings.break_duration_minutes.round() as u64,
                );
                settings.focus_preset = outcome.index();
                preset_status = Some(outcome.status());
            }
            panel::FOCUS_REMINDER => settings.focus_ending_reminder_enabled = enabled,
            panel::FOCUS_REMINDER_MINUTES => {
                settings.focus_ending_reminder_minutes = value.clamp(1, 15) as f64;
            }
            panel::RECYCLE_ENABLED => settings.recycle_drop_enabled = enabled,
            panel::RECYCLE_DIRECT => settings.recycle_drop_skip_confirmation = enabled,
            panel::THROUGH if !settings.follow_mouse => {
                window::set_click_through(self.hwnd, enabled)?;
                settings.click_through = enabled;
            }
            _ => return Ok(()),
        }
        if matches!(
            field,
            panel::RECYCLE_ENABLED | panel::THROUGH | panel::FOLLOW
        ) {
            self.sync_recycle();
        }
        if matches!(
            field,
            panel::PEEK
                | panel::SCALE
                | panel::PIN
                | panel::MIRROR
                | panel::TURN
                | panel::THROUGH
                | panel::FOLLOW
        ) {
            self.reset_desktop_effects(Instant::now());
        } else if matches!(
            field,
            panel::PROXIMITY
                | panel::PEEK_VISIBLE
                | panel::PEEK_TRIGGER
                | panel::PROXIMITY_RADIUS
                | panel::PROXIMITY_AMPLITUDE
                | panel::PROXIMITY_MODE
        ) {
            self.desktop.next = None;
        }
        if matches!(
            field,
            panel::IDLE_ENABLED..=panel::IDLE_WAKE | panel::FOLLOW
        ) {
            self.reset_idle(Instant::now());
        } else if matches!(field, panel::THROUGH | panel::IDLE_ACTIONS) {
            self.rest.next = None;
        }
        if enabled && matches!(field, panel::FOLLOW | panel::THROUGH) {
            self.press = None;
            self.cancel_drag()?;
        }
        if matches!(
            field,
            panel::FOLLOW | panel::PIN | panel::SNAP | panel::RETURN_EDGE
        ) && !self.store.settings.keeps_landed_edge()
        {
            self.store.settings.landed_edge = None;
        }
        if matches!(field, panel::SPEECH | panel::SPEECH_INTERVAL) {
            self.speech_at = None;
        }
        if enabled && field == panel::SPEECH_POSITION_LOCK {
            self.floating_speech.cancel_drag();
        }
        match field {
            panel::SPEECH => self.companion.reset_greetings(),
            panel::FOLLOW => {
                self.follow.next = None;
                self.stop_walk_playback()?;
            }
            panel::FOLLOW_INTERVAL => self.follow.next = None,
            panel::THROUGH | panel::VIDEO_WALK => self.stop_walk_playback()?,
            panel::AUTO_INTERVAL => self.mastered(hints::Skill::Auto),
            panel::FOCUS_SAVE_PRESET => self.mastered(hints::Skill::Focus),
            panel::AUTO_ENABLED => {
                self.reset_autonomy();
                if enabled {
                    self.offer_hint(hints::Skill::Auto);
                }
            }
            panel::EMOTION_ENABLED
            | panel::EMOTION_CLICKS
            | panel::EMOTION_PET
            | panel::EMOTION_ZONES
            | panel::EMOTION_DRAG
            | panel::EMOTION_AUTO
            | panel::EMOTION_LINES => self.reset_emotion(),
            panel::MIRROR | panel::TURN => {
                self.stop_walk_playback()?;
                self.reanchor_to_edge()?;
            }
            panel::SCALE | panel::PIN => {
                if field == panel::SCALE {
                    // Trim only on a user resize, never during a squash or edge peek.
                    let side = self.size() as i32;
                    if self
                        .scene
                        .bitmap
                        .as_ref()
                        .is_some_and(|b| b.width > side * 2 && b.height > side * 2)
                    {
                        self.scene.bitmap = None;
                    }
                }
                self.stop_walk_playback()?;
                self.place_in_work_area()?;
                self.record_position();
            }
            panel::PRESS_MODE | panel::CLICK_MODE => self.press = None,
            panel::PRESS_HOLD if !enabled => {
                if let Some(drag) = &mut self.drag {
                    drag.hold_at = None;
                    drag.held = false;
                }
            }
            panel::KEEP_SPEECH if enabled && self.bubble.is_none() => {
                let line = self.last_line.take().unwrap_or(Cow::Borrowed("我在。"));
                self.say(line, Instant::now(), Priority::Click)?;
            }
            panel::OPACITY
            | panel::SPEECH_WIDTH
            | panel::SPEECH_HEIGHT
            | panel::SPEECH_X
            | panel::SPEECH_Y
            | panel::SPEECH_FONT => self.refresh_bubble()?,
            _ => {}
        }
        self.dirty = true;
        self.changed();
        if let Some(panel) = &self.panel {
            if matches!(field, panel::FOCUS_PRESET | panel::FOCUS_SAVE_PRESET) {
                panel.refresh_focus_presets(&self.store.settings, preset_status.unwrap_or(""));
            } else {
                panel.refresh_field(&self.store.settings, self.fixed_pixels.is_none(), field);
            }
        }
        if field == panel::FULL_SCREEN_HIDE {
            self.refresh_fullscreen()?;
        }
        Ok(())
    }
}
