use super::*;
use action_runtime::local_time;

impl Pet {
    pub(super) fn update_companion(&mut self, now: Instant) {
        let active = self.visible && self.store.settings.stats_enabled;
        if self.store.settings.stats_enabled
            && self.stats_clock.update(
                &mut self.store.settings.companion,
                active,
                now,
                local_time(),
            )
        {
            self.changed();
        }
        self.stats_due = if let Some(panel) = self.panel.as_ref().filter(|p| p.companion_visible())
        {
            panel.refresh_companion(&self.store.settings);
            Some(now + Duration::from_secs(1))
        } else if active {
            Some(now + Duration::from_secs(60))
        } else {
            None
        };
    }

    pub(super) fn record_interaction(&mut self, kind: companion::Interaction, now: Instant) {
        if self.visible && self.store.settings.stats_enabled {
            self.store.settings.companion.record(kind, local_time());
            self.update_companion(now);
            self.changed();
        }
    }

    pub(super) fn companion_field(&mut self, field: i32, enabled: bool) {
        match field {
            panel::NAME_ON => self.store.settings.nickname_enabled = enabled,
            panel::NAME_EDIT => {
                let text = self.panel.as_ref().unwrap().text(field);
                self.store.settings.nickname = text.trim().to_owned();
            }
            panel::RICH_ON => self.store.settings.richer_lines = enabled,
            panel::RETURN_ON => self.store.settings.return_greeting = enabled,
            panel::HOLIDAY_ON => self.store.settings.holiday_greetings = enabled,
            panel::BIRTH_ON => self.store.settings.birthday_enabled = enabled,
            panel::BIRTH_EDIT => {
                let text = self.panel.as_ref().unwrap().text(field);
                if !crate::calendar::valid_birthday(&text) {
                    return;
                }
                self.store.settings.birthday = text;
            }
            panel::ANNIV_ON => {
                let s = &mut self.store.settings;
                s.anniversary_enabled = enabled;
                if enabled && s.first_met == 0 {
                    s.first_met = crate::companion::day_key(local_time());
                }
            }
            panel::ROUTINE_ENABLED => {
                self.store.settings.routine_enabled = enabled;
                self.reset_autonomy();
            }
            panel::STATS_ENABLED => {
                if !enabled {
                    self.update_companion(Instant::now());
                    self.stats_clock = Default::default();
                }
                self.store.settings.stats_enabled = enabled;
            }
            panel::STATS_CLEAR => {
                let answer = unsafe {
                    MessageBoxW(
                        self.panel.as_ref().unwrap().hwnd,
                        window::wide("清空累计时长、陪伴日期和全部互动记录？\n若统计仍开启，将从现在重新累计。已导出的备份不受影响。").as_ptr(),
                        window::wide("清空陪伴统计").as_ptr(),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                if answer != IDYES {
                    return;
                }
                self.store.settings.companion = Default::default();
                self.store.settings.milestones = 0;
                self.stats_clock = Default::default();
            }
            _ => unreachable!(),
        }
        if field == panel::RETURN_ON {
            self.companion.reset_greetings();
        } else {
            self.companion.next_occasion = None;
        }
        self.changed();
        self.update_companion(Instant::now());
    }
}
