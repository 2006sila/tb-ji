//! Multi-row operations for the action grid.
//!
//! The checked rows live in `Panel::batch_selection` as catalog indexes. They
//! survive paging, but an operation only touches clips that are still in the
//! current query/filter result, so actions hidden by the filter are never
//! changed.

use crate::{panel::grid, Pet};

const SPEED_MIN: u16 = 50;
const SPEED_MAX: u16 = 200;
const SPEED_STEP: u16 = 10;

#[derive(Clone, Copy)]
enum SpeedChange {
    Slower,
    Faster,
    Set(u16),
}

impl Pet {
    pub(super) fn batch_field(&mut self, field: i32) -> crate::Result<()> {
        if self.action_ui.pack_busy() || self.media.action_importing {
            let panel = self.panel.as_ref().unwrap();
            panel.sync_batch();
            panel.batch_message("请等待导入完成");
            return Ok(());
        }
        if (grid::BATCH_FIRST..grid::BATCH_ROW_END).contains(&field) {
            let clip = self.panel.as_ref().unwrap().batch_row(field);
            if let Some(clip) = clip {
                self.panel.as_ref().unwrap().batch_toggle(clip);
            }
            return Ok(());
        }
        match field {
            grid::BATCH_SELECT_PAGE => {
                self.panel.as_ref().unwrap().batch_select_page();
            }
            grid::BATCH_CLEAR => {
                self.panel.as_ref().unwrap().batch_clear();
            }
            grid::BATCH_ENABLE => self.batch_enabled(field, true),
            grid::BATCH_DISABLE => self.batch_enabled(field, false),
            grid::BATCH_SLOWER => self.batch_speed(field, SpeedChange::Slower),
            grid::BATCH_FASTER => self.batch_speed(field, SpeedChange::Faster),
            grid::BATCH_SPEED_100 => self.batch_speed(field, SpeedChange::Set(100)),
            grid::BATCH_SPEED_200 => self.batch_speed(field, SpeedChange::Set(200)),
            _ => {}
        }
        Ok(())
    }

    fn batch_enabled(&mut self, field: i32, enabled: bool) {
        let (targets, total) = self.panel.as_ref().unwrap().batch_targets();
        if targets.is_empty() {
            self.batch_no_targets();
            return;
        }
        let skipped = total.saturating_sub(targets.len());
        let mut done = 0;
        let mut unchanged = 0;
        let mut errors = Vec::new();
        for clip in targets {
            if self.catalog.actions[clip].enabled() == enabled {
                unchanged += 1;
                continue;
            }
            let label = self.catalog.actions[clip].label.clone();
            match self.catalog.set_enabled(clip, enabled, &mut self.store) {
                Ok(()) => {
                    done += 1;
                    if !enabled {
                        if let Err(error) = self.stop_disabled_action(clip) {
                            errors.push(format!("{label}：已保存，但停止播放失败：{error}"));
                        }
                    }
                    self.reconsider_sleep_action(clip);
                }
                Err(error) => errors.push(format!("{label}：{error}")),
            }
        }
        self.refresh_grid(field);
        self.report_batch(
            if enabled { "启用" } else { "停用" },
            done,
            unchanged,
            skipped,
            &errors,
        );
    }

    fn batch_speed(&mut self, field: i32, change: SpeedChange) {
        let (targets, total) = self.panel.as_ref().unwrap().batch_targets();
        if targets.is_empty() {
            self.batch_no_targets();
            return;
        }
        let skipped = total.saturating_sub(targets.len());
        let mut done = 0;
        let mut unchanged = 0;
        let mut errors = Vec::new();
        for clip in targets {
            let current = self.catalog.actions[clip].options.speed_percent;
            let speed = match change {
                SpeedChange::Slower => current.saturating_sub(SPEED_STEP).max(SPEED_MIN),
                SpeedChange::Faster => current.saturating_add(SPEED_STEP).min(SPEED_MAX),
                SpeedChange::Set(speed) => speed.clamp(SPEED_MIN, SPEED_MAX),
            };
            if speed == current {
                unchanged += 1;
                continue;
            }
            let label = self.catalog.actions[clip].label.clone();
            let id = self.catalog.actions[clip].id.clone();
            let mut options = self.catalog.actions[clip].options.clone();
            if !self.catalog.actions[clip].imported {
                options.label = Some(label.clone());
            }
            options.speed_percent = speed;
            match self.save_action_options(clip, options) {
                Ok(()) => {
                    done += 1;
                    self.panel.as_ref().unwrap().sync_speed(&id, speed);
                }
                Err(error) => errors.push(format!("{label}：{error}")),
            }
        }
        self.refresh_grid(field);
        let verb = match change {
            SpeedChange::Slower => "调慢",
            SpeedChange::Faster => "调快",
            SpeedChange::Set(_) => "设置倍速",
        };
        self.report_batch(verb, done, unchanged, skipped, &errors);
    }

    fn batch_no_targets(&self) {
        let panel = self.panel.as_ref().unwrap();
        panel.batch_message("未改动所选动作");
        panel.grid_error("勾选的动作都被当前筛选隐藏或已移出列表，未做修改。");
    }

    fn report_batch(
        &self,
        verb: &str,
        done: usize,
        unchanged: usize,
        skipped: usize,
        errors: &[String],
    ) {
        let panel = self.panel.as_ref().unwrap();
        let compact = if errors.is_empty() {
            if done == 0 {
                "没有可更改的动作".to_string()
            } else {
                format!("已{verb} {done} 个动作")
            }
        } else if done == 0 {
            format!("{} 个失败", errors.len())
        } else {
            format!("已{verb} {done} 个，{} 失败", errors.len())
        };
        panel.batch_message(&compact);
        let mut detail = format!("批量{verb}：成功 {done} 个，未变 {unchanged} 个");
        if skipped > 0 {
            detail.push_str(&format!("，跳过列表外 {skipped} 个"));
        }
        if let Some(error) = errors.first() {
            detail.push_str(&format!("；失败：{error}"));
        }
        panel.grid_error(&detail);
    }
}
