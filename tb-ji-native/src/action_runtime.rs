use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    action_ipc::{self, Command},
    motion::{Catalog, Trigger},
    video::{Frame, Request},
    Pet, Result,
};

const HISTORY: usize = 64;
const IDLE_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Accepted,
    Playing,
    Ended,
    Failed,
    Cancelled,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    request_id: u64,
    #[serde(skip)]
    clip: usize,
    action_id: String,
    label: String,
    state: Stage,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Receipt {
    fn pending(&self) -> bool {
        matches!(self.state, Stage::Accepted | Stage::Playing)
    }

    fn message(&self) -> String {
        match self.state {
            Stage::Accepted => format!("已接收「{}」的播放请求。", self.label),
            Stage::Playing => format!("正在播放「{}」。", self.label),
            Stage::Ended => format!("「{}」已播完。", self.label),
            Stage::Failed => format!("「{}」播放失败。", self.label),
            Stage::Cancelled => format!("已取消播放「{}」。", self.label),
        }
    }
}

struct Successor {
    id: u64,
    clip: usize,
    first: Option<Result<Frame, String>>,
}

#[derive(Default)]
pub(super) struct State {
    next_request: u64,
    receipts: VecDeque<Receipt>,
    successor: Option<Successor>,
    sleep_attempted: bool,
    last_click: Option<usize>,
    last_idle: Option<usize>,
    idle_at: Option<Instant>,
    sleep: Option<[usize; 3]>,
    held: Option<usize>,
}

/// Picks the configured three-stage sleep chain without depending on catalog order.
///
/// A chain is complete when the sleep-start action's `next` names a sleep-loop
/// action whose own `next` names a sleep-end action. Among complete chains the
/// built-in ones win over imported ones, and the smallest sleep-start action ID
/// breaks the tie, so importing clips in another order or reloading the catalog
/// at startup selects the same chain. Without a complete chain the historical
/// behaviour remains: pair up the triggers only when each one is unambiguous.
pub(super) fn configured_sleep_clips(
    catalog: &Catalog,
    accept: impl Fn([usize; 3]) -> bool,
) -> Option<[usize; 3]> {
    fn rank(catalog: &Catalog, index: usize) -> (bool, &str) {
        let action = &catalog.actions[index];
        (action.imported, action.id.as_str())
    }

    let matching = |trigger| {
        catalog
            .actions
            .iter()
            .enumerate()
            .filter(move |(_, action)| {
                !action.removed
                    && !(action.imported && action.hidden)
                    && action.options.trigger == trigger
            })
    };
    let linked = |from: usize, trigger| {
        let id = catalog.actions[from].options.next.as_deref()?;
        matching(trigger)
            .find(|(_, action)| action.id == id)
            .map(|(index, _)| index)
    };
    let mut best: Option<[usize; 3]> = None;
    for (start, _) in matching(Trigger::SleepStart) {
        let Some(looping) = linked(start, Trigger::SleepLoop) else {
            continue;
        };
        let Some(end) = linked(looping, Trigger::SleepEnd) else {
            continue;
        };
        let group = [start, looping, end];
        if accept(group)
            && best.is_none_or(|[current, _, _]| rank(catalog, start) < rank(catalog, current))
        {
            best = Some(group);
        }
    }
    if best.is_some() {
        return best;
    }
    let unique = |trigger| {
        let mut clips = matching(trigger);
        let (index, _) = clips.next()?;
        clips.next().is_none().then_some(index)
    };
    let group = [
        unique(Trigger::SleepStart)?,
        unique(Trigger::SleepLoop)?,
        unique(Trigger::SleepEnd)?,
    ];
    accept(group).then_some(group)
}

fn playable_sleep_clips(catalog: &Catalog) -> Option<[usize; 3]> {
    let enabled = |clips: [usize; 3]| clips.iter().all(|&clip| catalog.actions[clip].enabled());
    configured_sleep_clips(catalog, enabled)
        .or_else(|| catalog.bindings.sleep.filter(|&clips| enabled(clips)))
}

impl Pet {
    pub(super) fn can_play_action(&self) -> bool {
        self.visible && !self.media.avatar_showing && self.media.avatar_load.is_none()
    }

    pub(super) fn request_action(&mut self, clip: usize) -> Result<u64> {
        let action = &self.catalog.actions[clip];
        if !self.can_play_action() {
            return Err("请先显示默认角色再播放动作".into());
        }
        if !action.enabled() {
            return Err("该动作已停用。".into());
        }
        self.clear_action_request();
        let action = &self.catalog.actions[clip];
        self.actions.next_request += 1;
        let id = self.actions.next_request;
        let row = Receipt {
            request_id: id,
            clip,
            action_id: action.id.clone(),
            label: action.label.clone(),
            state: Stage::Accepted,
            error: None,
        };
        let status = row.message();
        if self.actions.receipts.len() == HISTORY {
            self.actions.receipts.pop_front();
        }
        self.actions.receipts.push_back(row);
        self.set_media_status(status);
        self.select(clip)?;
        Ok(id)
    }

    pub(super) fn clear_action_request(&mut self) {
        self.actions.successor = None;
        self.actions.held = None;
        if let Some(row) = self.actions.receipts.back_mut().filter(|row| row.pending()) {
            row.state = Stage::Cancelled;
            let status = row.message();
            self.set_media_status(status);
        }
    }

    pub(super) fn clear_successor(&mut self) {
        self.actions.successor = None;
    }

    pub(super) fn action_started(&mut self, clip: usize) {
        self.update_action(clip, Stage::Accepted, Stage::Playing, None);
        self.record_library_play(clip);
    }

    pub(super) fn action_ended(&mut self, clip: usize) {
        self.update_action(clip, Stage::Playing, Stage::Ended, None);
    }

    pub(super) fn action_failed(&mut self, clip: usize, error: &str, opening: bool) {
        let from = if opening {
            Stage::Accepted
        } else {
            Stage::Playing
        };
        if self.update_action(clip, from, Stage::Failed, Some(error)) {
            return;
        }
        if clip != self.catalog.idle {
            let status = format!("「{}」播放失败：{error}", self.catalog.actions[clip].label);
            self.set_media_status(status);
        }
    }

    fn update_action(&mut self, clip: usize, from: Stage, to: Stage, error: Option<&str>) -> bool {
        let Some(row) = self.actions.receipts.back_mut() else {
            return false;
        };
        if (row.clip, row.state) != (clip, from) {
            return false;
        }
        row.state = to;
        row.error = error.map(str::to_owned);
        let status = row.message();
        self.set_media_status(status);
        true
    }

    pub(super) fn receive_action_commands(&mut self) {
        while let Some((command, reply)) = self
            .action_ipc
            .as_ref()
            .and_then(action_ipc::Server::try_recv)
        {
            let response = match command {
                Command::List => {
                    let actions: Vec<_> = self.catalog.actions.iter().enumerate()
                        .filter(|(clip, action)| *clip != self.catalog.idle && action.listed())
                        .map(|(_, action)| json!({"id":action.id,"label":action.label,"imported":action.imported}))
                        .collect();
                    json!({"ok":true,"available":self.can_play_action(),"actions":actions})
                }
                Command::Play(id) => self.play_action_id(&id),
                Command::Event(event) => self.play_action_event(&event),
                Command::Status(id) => self
                    .actions
                    .receipts
                    .iter()
                    .find(|row| row.request_id == id)
                    .map_or_else(
                        || json!({"ok":false,"error":"unknown_request"}),
                        |row| json!({"ok":true,"playback":row}),
                    ),
            };
            let _ = reply.send(response);
        }
    }

    fn play_action_id(&mut self, id: &str) -> Value {
        let Some(clip) = self
            .catalog
            .actions
            .iter()
            .enumerate()
            .position(|(clip, action)| {
                clip != self.catalog.idle && action.listed() && action.id == id
            })
        else {
            return json!({"ok":false,"error":"unknown_action"});
        };
        if !self.can_play_action() {
            return json!({"ok":false,"error":"default_character_unavailable"});
        }
        self.wake_idle(Instant::now());
        self.interrupt_sleep_action();
        self.action_response(clip)
    }

    fn play_action_event(&mut self, event: &str) -> Value {
        if event != "work_done" {
            return json!({"ok":false,"error":"unknown_event"});
        }
        let Some(clip) = self.catalog.bindings.work_done else {
            return json!({"ok":false,"error":"event_unbound"});
        };
        if !self.catalog.actions[clip].enabled() {
            return json!({"ok":false,"error":"action_disabled"});
        }
        if !self.can_play_action() {
            return json!({"ok":false,"error":"default_character_unavailable"});
        }
        if !self.idle_for_auto()
            || self.rest.sleeping()
            || self.actions.sleep.is_some()
            || self.wander.motion_start().is_some()
        {
            return json!({"ok":false,"error":"character_busy"});
        }
        self.action_response(clip)
    }

    fn action_response(&mut self, clip: usize) -> Value {
        match self.request_action(clip) {
            Ok(request) => json!({"ok":true,"requestId":request,"state":"accepted"}),
            Err(error) => json!({"ok":false,"error":error.to_string()}),
        }
    }

    fn idle_for_auto(&self) -> bool {
        self.can_play_action()
            && self.pending.is_none()
            && self.drag.is_none()
            && self.press.is_none()
            && !self.store.settings.follow_mouse
            && !self.focus_pending()
            && !self.recycle.pending()
            && self.drop_count == 0
            && !self.desktop.peek.is_hidden()
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.clip == Some(self.catalog.idle))
    }

    fn pick_action(&self, trigger: Trigger, previous: Option<usize>) -> Option<usize> {
        let candidates = || {
            self.catalog
                .actions
                .iter()
                .enumerate()
                .filter(|(_, action)| action.enabled() && action.options.trigger == trigger)
        };
        let skip = previous.filter(|&index| candidates().any(|(clip, _)| clip != index));
        let pool = || candidates().filter(|(clip, _)| Some(*clip) != skip);
        let total: u64 = pool()
            .map(|(_, action)| u64::from(action.options.weight))
            .sum();
        if total == 0 {
            return None;
        }
        let mut roll = ((crate::sample().1 * total as f64) as u64).min(total - 1);
        pool().find_map(|(clip, action)| {
            let weight = u64::from(action.options.weight);
            if roll < weight {
                Some(clip)
            } else {
                roll -= weight;
                None
            }
        })
    }

    pub(super) fn play_click_action(&mut self) -> Result<bool> {
        if !self.idle_for_auto() || self.rest.sleeping() || self.actions.sleep.is_some() {
            return Ok(false);
        }
        let Some(clip) = self.pick_action(Trigger::Click, self.actions.last_click) else {
            return Ok(false);
        };
        self.actions.last_click = Some(clip);
        self.request_action(clip)?;
        Ok(true)
    }

    pub(super) fn held_clip_active(&self, clip: usize) -> bool {
        self.actions.held == Some(clip)
    }

    pub(super) fn sync_motion_action(&mut self) -> Result<()> {
        let bindings = &self.catalog.bindings;
        if bindings.drag.is_none() && bindings.wander.is_none() {
            return Ok(());
        }
        let desired = if !self.can_play_action()
            || self.rest.sleeping()
            || self.focus_pending()
            || self.recycle.pending()
            || self.drop_count != 0
        {
            None
        } else if let Some(drag) = &self.drag {
            bindings.drag.filter(|_| drag.moved)
        } else {
            self.wander.motion_start().and(bindings.wander)
        };
        let desired = desired.filter(|&clip| self.catalog.actions[clip].enabled());
        if self.actions.held == desired {
            return Ok(());
        }
        if let Some(previous) = self.actions.held.take() {
            if self.pending.is_some_and(|(_, clip)| clip == Some(previous))
                || self
                    .active
                    .as_ref()
                    .is_some_and(|active| active.clip == Some(previous))
            {
                self.clear_successor();
                return self.select(self.catalog.idle);
            }
        }
        if let Some(clip) = desired.filter(|_| {
            self.pending.is_none()
                && self
                    .active
                    .as_ref()
                    .is_some_and(|active| active.clip == Some(self.catalog.idle))
        }) {
            self.clear_successor();
            self.actions.held = Some(clip);
            self.select(clip)?;
        }
        Ok(())
    }

    pub(super) fn action_tick(&mut self, now: Instant) -> Result<()> {
        if self.rest.sleeping() {
            self.actions.idle_at = None;
            if !self.actions.sleep_attempted && self.idle_for_auto() {
                self.actions.sleep_attempted = true;
                if let Some(clips) = playable_sleep_clips(&self.catalog) {
                    self.actions.sleep = Some(clips);
                    self.select(clips[0])?;
                }
            }
        } else if let Some([start, looping, end]) = self.actions.sleep.take() {
            self.actions.sleep_attempted = false;
            let displayed = self.displayed.as_ref().and_then(|(clip, _)| *clip);
            if self.can_play_action() && displayed == Some(looping) {
                self.select(end)?;
            } else if displayed == Some(start)
                || self.pending.is_some_and(|(_, clip)| clip == Some(start))
            {
                self.select(self.catalog.idle)?;
            }
        } else if self.rest.resting() {
            self.actions.sleep_attempted = false;
            if self.actions.idle_at.is_none_or(|due| now >= due) && self.idle_for_auto() {
                self.actions.idle_at = Some(now + IDLE_INTERVAL);
                if let Some(clip) = self.pick_action(Trigger::Idle, self.actions.last_idle) {
                    self.actions.last_idle = Some(clip);
                    self.request_action(clip)?;
                }
            }
        } else {
            self.actions.sleep_attempted = false;
            self.actions.idle_at = None;
        }
        Ok(())
    }

    pub(super) fn reconsider_sleep_action(&mut self, clip: usize) {
        if self.actions.sleep.is_none()
            && (self
                .catalog
                .bindings
                .sleep
                .is_some_and(|group| group.contains(&clip))
                || matches!(
                    self.catalog.actions[clip].options.trigger,
                    Trigger::SleepStart | Trigger::SleepLoop | Trigger::SleepEnd
                ))
        {
            self.actions.sleep_attempted = false;
        }
    }

    pub(super) fn interrupt_sleep_action(&mut self) {
        self.actions.sleep = None;
    }

    pub(super) fn sleep_video_on_screen(&self) -> bool {
        let Some([start, looping, _]) = self.actions.sleep else {
            return false;
        };
        self.displayed
            .as_ref()
            .and_then(|(clip, _)| *clip)
            .is_some_and(|clip| clip == start || clip == looping)
    }

    pub(super) fn sleep_clip_failed(&mut self, clip: usize) {
        if self
            .actions
            .sleep
            .is_some_and(|clips| clips.contains(&clip))
        {
            self.interrupt_sleep_action();
        }
    }

    fn next_action(&self, clip: usize) -> usize {
        if let Some([start, looping, _]) = self.actions.sleep {
            if clip == start || clip == looping {
                return looping;
            }
        }
        if self
            .catalog
            .bindings
            .sleep
            .is_some_and(|[_, looping, _]| looping == clip)
        {
            return self.catalog.idle;
        }
        if [self.catalog.bindings.drag, self.catalog.bindings.wander].contains(&Some(clip)) {
            return if self.held_clip_active(clip) {
                clip
            } else {
                self.catalog.idle
            };
        }
        let next = self.catalog.after(clip);
        if self.catalog.actions[next].enabled() {
            next
        } else {
            self.catalog.idle
        }
    }

    pub(super) fn predecode_next_action(&mut self, clip: usize) -> Result<()> {
        if self.pending.is_some() || self.media.avatar_load.is_some() {
            return Ok(());
        }
        let next = self.next_action(clip);
        self.generation += 1;
        let id = self.generation;
        let source = self.catalog.actions[next].source.clone();
        self.worker
            .requests
            .send(Request::Prepare(id, Some(source), self.size()))?;
        self.actions.successor = Some(Successor {
            id,
            clip: next,
            first: None,
        });
        Ok(())
    }

    pub(super) fn store_predecoded(&mut self, id: u64, frame: Result<Frame, String>) {
        if let Some(next) = self.actions.successor.as_mut().filter(|next| next.id == id) {
            next.first = Some(frame);
        }
    }

    pub(super) fn finish_clip(&mut self, clip: usize) -> Result<()> {
        self.action_ended(clip);
        let next = self.next_action(clip);
        if let Some(successor) = self
            .actions
            .successor
            .take()
            .filter(|item| item.clip == next)
        {
            if let Some(first) = successor.first {
                return self.prepared(successor.id, Some(next), first);
            }
            self.pending = Some((successor.id, Some(next)));
            return Ok(());
        }
        self.select(next)
    }

    pub(super) fn stop_disabled_action(&mut self, clip: usize) -> Result<()> {
        let sleep = self.actions.sleep.filter(|group| group.contains(&clip));
        let switch = self.catalog.action_switch_index(clip);
        if sleep.is_some() {
            self.interrupt_sleep_action();
        }
        let affected = |index| {
            self.catalog.action_switch_index(index) == switch
                || sleep.is_some_and(|group| group.contains(&index))
        };
        let next = self.pending.map_or_else(
            || self.active.as_ref().and_then(|active| active.clip),
            |(_, pending)| pending,
        );
        let stop_queued = self.queued.is_some_and(affected);
        let stop_current = next.is_some_and(affected);
        self.clear_successor();
        if stop_queued {
            self.queued = None;
            self.clear_action_request();
        }
        if self.queued.is_none() && stop_current {
            self.clear_action_request();
            self.select(self.catalog.idle)?;
        }
        Ok(())
    }

    pub(super) fn clip_in_use(&self, clip: usize) -> bool {
        self.displayed
            .as_ref()
            .is_some_and(|(shown, _)| *shown == Some(clip))
            || self.pending.is_some_and(|(_, queued)| queued == Some(clip))
            || self.queued == Some(clip)
            || self
                .actions
                .successor
                .as_ref()
                .is_some_and(|next| next.clip == clip)
            || self
                .actions
                .sleep
                .is_some_and(|clips| clips.contains(&clip))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    use serde_json::{json, Value};

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = env::temp_dir().join(format!(
                "tb-ji-actions-{}-{name}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn load(temp: &Temp, actions: &[Value]) -> Catalog {
        let mut manifest = json!({
            "idle": "idle",
            "fallback": { "path": "idle.png", "canvas": [640, 640], "foot": [320, 616] },
            "actions": [
                {
                    "id": "idle",
                    "label": "待机",
                    "path": "idle.webm",
                    "canvas": [640, 640],
                    "foot": [320, 616],
                    "playback": "loop"
                }
            ]
        });
        manifest["actions"]
            .as_array_mut()
            .unwrap()
            .extend(actions.iter().cloned());
        let path = temp.0.join("actions.json");
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        Catalog::load(&path).unwrap()
    }

    fn action(id: &str, playback: &str, next: Option<&str>) -> Value {
        json!({
            "id": id,
            "label": id,
            "path": format!("{id}.webm"),
            "canvas": [100, 100],
            "foot": [50, 100],
            "playback": playback,
            "hidden": true,
            "next": next
        })
    }

    fn write_sleep_group(directory: &Path, prefix: &str) {
        for (part, trigger, next) in [
            (
                "start",
                "sleep_start",
                Some(format!("imported:{prefix}_loop")),
            ),
            ("loop", "sleep_loop", Some(format!("imported:{prefix}_end"))),
            ("end", "sleep_end", None),
        ] {
            let name = format!("{prefix}_{part}");
            fs::write(directory.join(format!("{name}.webm")), b"").unwrap();
            let options = json!({"trigger": trigger, "next": next});
            fs::write(
                directory.join(format!("{name}.webm.json")),
                serde_json::to_vec(&options).unwrap(),
            )
            .unwrap();
        }
    }

    fn set_sleep_triggers(catalog: &mut Catalog, ids: [&str; 3]) {
        for (id, trigger) in
            ids.into_iter()
                .zip([Trigger::SleepStart, Trigger::SleepLoop, Trigger::SleepEnd])
        {
            let action = catalog
                .actions
                .iter_mut()
                .find(|action| action.id == id)
                .unwrap();
            action.options.trigger = trigger;
        }
    }

    fn picked(catalog: &Catalog) -> Option<Vec<&str>> {
        configured_sleep_clips(catalog, |_| true).map(|clips| {
            clips
                .iter()
                .map(|&index| catalog.actions[index].id.as_str())
                .collect()
        })
    }

    #[test]
    fn import_order_and_startup_reordering_pick_the_smallest_complete_chain() {
        let temp = Temp::new("sleep-order");
        let imports = temp.0.join("actions");
        fs::create_dir_all(&imports).unwrap();
        for prefix in ["a", "b"] {
            write_sleep_group(&imports, prefix);
        }

        let mut imported = load(&temp, &[]);
        for name in ["b_start", "b_loop", "b_end", "a_start", "a_loop", "a_end"] {
            imported.add_imported(imports.join(format!("{name}.webm")));
        }
        let chosen = picked(&imported);
        assert_eq!(
            chosen,
            Some(vec![
                "imported:a_start",
                "imported:a_loop",
                "imported:a_end"
            ])
        );

        let mut restarted = load(&temp, &[]);
        restarted.load_imported(&imports).unwrap();
        assert_eq!(picked(&restarted), chosen);
    }

    #[test]
    fn disabled_chain_is_skipped_before_ranking_and_builtin_fallback() {
        let temp = Temp::new("sleep-disabled");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
        let mut catalog = Catalog::load(&manifest).unwrap();
        for prefix in ["a", "b"] {
            write_sleep_group(&temp.0, prefix);
        }
        catalog.load_imported(&temp.0).unwrap();
        let a_start = catalog.index_by_id("imported:a_start").unwrap();
        let a_end = catalog.index_by_id("imported:a_end").unwrap();
        let b_start = catalog.index_by_id("imported:b_start").unwrap();
        let b_end = catalog.index_by_id("imported:b_end").unwrap();
        let builtin = catalog.bindings.sleep.unwrap();
        catalog.actions[a_end].options.disabled = true;
        assert_eq!(playable_sleep_clips(&catalog).unwrap()[0], b_start);
        assert_eq!(
            configured_sleep_clips(&catalog, |group| group[0] == a_start).unwrap()[2],
            a_end
        );
        catalog.actions[b_end].options.disabled = true;
        assert_eq!(playable_sleep_clips(&catalog), Some(builtin));
        catalog.actions[builtin[0]].options.disabled = true;
        assert_eq!(playable_sleep_clips(&catalog), None);
        catalog.actions[a_end].options.disabled = false;
        assert_eq!(playable_sleep_clips(&catalog).unwrap()[0], a_start);
    }

    #[test]
    fn complete_builtin_chain_precedes_imported_and_larger_builtin_starts() {
        let temp = Temp::new("sleep-builtin");
        let mut catalog = load(
            &temp,
            &[
                action("snore_in", "once", Some("snore_loop")),
                action("snore_loop", "loop", None),
                action("snore_out", "once", None),
                action("sleep_in", "once", Some("sleep_loop")),
                action("sleep_loop", "loop", None),
                action("sleep_out", "once", None),
            ],
        );
        for ids in [
            ["snore_in", "snore_loop", "snore_out"],
            ["sleep_in", "sleep_loop", "sleep_out"],
        ] {
            set_sleep_triggers(&mut catalog, ids);
            // A manifest cannot put `next` on a looping action, so complete the chain here.
            let looping = catalog
                .actions
                .iter_mut()
                .find(|action| action.id == ids[1])
                .unwrap();
            looping.options.next = Some(ids[2].into());
        }

        let imports = temp.0.join("actions");
        fs::create_dir_all(&imports).unwrap();
        write_sleep_group(&imports, "a");
        for name in ["a_end", "a_loop", "a_start"] {
            catalog.add_imported(imports.join(format!("{name}.webm")));
        }

        assert_eq!(
            picked(&catalog),
            Some(vec!["sleep_in", "sleep_loop", "sleep_out"])
        );
    }

    #[test]
    fn single_group_still_pairs_and_complete_chain_beats_ambiguity() {
        let temp = Temp::new("sleep-single");
        let single = [
            action("solo_in", "once", None),
            action("solo_loop", "loop", None),
            action("solo_out", "once", None),
        ];
        let mut catalog = load(&temp, &single);
        set_sleep_triggers(&mut catalog, ["solo_in", "solo_loop", "solo_out"]);
        assert_eq!(
            picked(&catalog),
            Some(vec!["solo_in", "solo_loop", "solo_out"])
        );

        let mut linked = load(
            &temp,
            &[
                action("solo_in", "once", Some("solo_loop")),
                action("solo_loop", "loop", None),
                action("solo_out", "once", None),
                action("extra_in", "once", None),
            ],
        );
        set_sleep_triggers(&mut linked, ["solo_in", "solo_loop", "solo_out"]);
        set_sleep_triggers(&mut linked, ["extra_in", "solo_loop", "solo_out"]);
        let looping = linked
            .actions
            .iter_mut()
            .find(|action| action.id == "solo_loop")
            .unwrap();
        looping.options.next = Some("solo_out".into());
        assert_eq!(
            picked(&linked),
            Some(vec!["solo_in", "solo_loop", "solo_out"])
        );

        let mut ambiguous = load(
            &temp,
            &[
                action("solo_in", "once", None),
                action("solo_loop", "loop", None),
                action("solo_out", "once", None),
                action("extra_in", "once", None),
            ],
        );
        set_sleep_triggers(&mut ambiguous, ["solo_in", "solo_loop", "solo_out"]);
        set_sleep_triggers(&mut ambiguous, ["extra_in", "solo_loop", "solo_out"]);
        assert_eq!(picked(&ambiguous), None);
    }
}
