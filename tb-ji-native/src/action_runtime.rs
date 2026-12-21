use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

use crate::{
    action_ipc::{self, Command},
    config::ClickMode,
    emotion::Mood,
    motion::{Catalog, Category, Trigger},
    play_history::Reason,
    video::{Frame, Request},
    Pet, Result,
};

#[path = "action_sequence.rs"]
mod action_sequence;

const HISTORY: usize = 64;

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
    #[serde(skip)]
    reason: Reason,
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
    playing_reason: Option<Reason>,
    successor_reason: Option<(usize, Reason)>,
    successor: Option<Successor>,
    sleep_attempted: bool,
    /// The most recent automatic click/idle clip. A combined click+idle action
    /// is skipped while another candidate remains, so it cannot repeat across
    /// the two categories back to back.
    last_auto: Option<usize>,
    /// When the last automatic idle action fired. The next one is due
    /// `idle_interval_seconds` later, so saving a new interval re-uses this
    /// trigger time instead of waiting for an already scheduled deadline.
    idle_since: Option<Instant>,
    activity_since: Option<Instant>,
    /// Cached local phase for the routine-scaled autonomous interval so the
    /// wall clock is not read on every frame.
    routine: crate::routine::Clock,
    last_played: Vec<Option<Instant>>,
    ambient: Option<usize>,
    reaction: Option<usize>,
    /// First clip of the active random autonomous chain; stays set until the
    /// chain ends, so the runtime can tell a chain from a manual request.
    pair_start: Option<usize>,
    /// Segments of that chain that have actually started, in order.
    chain: action_sequence::Chain,
    press_on_start: Option<usize>,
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

    let mut best: Option<[usize; 3]> = None;
    visit_sleep_groups(catalog, |group| {
        if accept(group)
            && best.is_none_or(|current| rank(catalog, group[0]) < rank(catalog, current[0]))
        {
            best = Some(group);
        }
    });
    best
}

fn visit_sleep_groups(catalog: &Catalog, mut visit: impl FnMut([usize; 3])) {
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
    let mut linked_group = false;
    for (start, _) in matching(Trigger::SleepStart) {
        let Some(looping) = linked(start, Trigger::SleepLoop) else {
            continue;
        };
        let Some(end) = linked(looping, Trigger::SleepEnd) else {
            continue;
        };
        visit([start, looping, end]);
        linked_group = true;
    }
    if linked_group {
        return;
    }
    let unique = |trigger| {
        let mut clips = matching(trigger);
        let (index, _) = clips.next()?;
        clips.next().is_none().then_some(index)
    };
    if let [Some(start), Some(looping), Some(end)] =
        [Trigger::SleepStart, Trigger::SleepLoop, Trigger::SleepEnd].map(unique)
    {
        visit([start, looping, end]);
    }
}

fn playable_sleep_clips(catalog: &Catalog) -> Option<[usize; 3]> {
    let enabled = |clips: [usize; 3]| clips.iter().all(|&clip| catalog.actions[clip].enabled());
    configured_sleep_clips(catalog, enabled)
        .or_else(|| catalog.bindings.sleep.filter(|&clips| enabled(clips)))
}

fn random_sleep_clips(catalog: &Catalog, roll: f64) -> Option<[usize; 3]> {
    let mut groups = Vec::new();
    let builtin = catalog.bindings.sleep;
    let mut add = |group: [usize; 3]| {
        if group.iter().all(|&i| catalog.actions[i].enabled()) {
            groups.push(group);
        }
    };
    if let Some(group) = builtin {
        add(group);
    }
    visit_sleep_groups(catalog, |group| {
        if Some(group) != builtin {
            add(group)
        }
    });
    let draw = ticket(groups.len() as u64, roll)?;
    Some(groups[draw.0 as usize])
}

impl State {
    fn cooled_down(&self, catalog: &Catalog, clip: usize, now: Instant) -> bool {
        let seconds = catalog.actions[clip].options.cooldown_seconds;
        seconds == 0
            || self
                .last_played
                .get(clip)
                .copied()
                .flatten()
                .is_none_or(|last| {
                    now.saturating_duration_since(last) >= Duration::from_secs(seconds.into())
                })
    }

    // A click or focus deadline can only replace the current background request.
    fn can_replace_ambient(&self, current: Option<usize>, queued: Option<usize>) -> bool {
        self.ambient.is_some() && self.ambient == current && queued.is_none()
    }
}

fn autonomous(action: &crate::motion::Action, weights: &[u16; 6]) -> bool {
    action.editable()
        && action.options.autonomous
        && !action.options.trigger.is_sleep()
        && weights[action.options.category as usize] != 0
}

fn in_schedule(options: &crate::motion::ActionOptions, local: SYSTEMTIME) -> bool {
    options.period.matches(local.wHour) && options.festival.matches(local.wMonth, local.wDay)
}

pub(super) fn local_time() -> SYSTEMTIME {
    let mut local = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut local) };
    local
}

impl State {
    fn paired_clip(
        &self,
        catalog: &Catalog,
        start: usize,
        weights: &[u16; 6],
        now: Instant,
    ) -> Option<usize> {
        let first = &catalog.actions[start];
        // A chain is active while `ambient` still names its current clip and
        // `pair_start` still names its first. The empty-chain arm preserves the
        // historical two-clip state shape used directly by tests.
        let on_chain = if self.chain.is_empty() {
            self.pair_start == Some(start) && self.ambient == Some(start)
        } else {
            self.chain.current() == Some(start)
                && self.pair_start == self.chain.first()
                && self.ambient == Some(start)
        };
        if !on_chain
            || first.imported
            || first.options.next.is_some()
            || !first.enabled()
            || !autonomous(first, weights)
        {
            return None;
        }
        let follow = action_sequence::follower(&first.id)?;
        let index = catalog.index_by_id(follow)?;
        let action = &catalog.actions[index];
        let already_played = if self.chain.is_empty() {
            index == start
        } else {
            self.chain.contains(index)
        };
        (!already_played
            && !action.imported
            && action.enabled()
            && autonomous(action, weights)
            && action.options.weight != 0
            && action.options.next.is_none()
            && self.cooled_down(catalog, index, now)
            && in_schedule(&action.options, local_time())
            && action_sequence::fits(&self.chain, now, index, None))
        .then_some(index)
    }
}

/// A trigger uses per-clip weights. Autonomous playback first draws a nonempty
/// category, so adding more clips to it does not change its overall chance.
fn pick_action(
    catalog: &Catalog,
    trigger: Option<Trigger>,
    state: &State,
    weights: &[u16; 6],
    now: Instant,
    rolls: (f64, f64),
    local: SYSTEMTIME,
    mood: Mood,
) -> Option<usize> {
    let candidates = || {
        catalog
            .actions
            .iter()
            .enumerate()
            .filter(|(index, action)| {
                let options = &action.options;
                if !action.enabled() || options.weight == 0 {
                    return false;
                }
                let eligible = match trigger {
                    Some(kind) => options.trigger.includes(kind),
                    None => autonomous(action, weights),
                };
                eligible
                    && (trigger == Some(Trigger::Click) || in_schedule(options, local))
                    && state.cooled_down(catalog, *index, now)
            })
    };
    let skip = state
        .last_auto
        .filter(|&last| candidates().any(|(i, _)| i != last));
    // Give fresh clips four tickets per unit. A recently played clip remains
    // eligible when the rest are cooling down. Clicks keep their exact weights.
    let available = || {
        candidates()
            .filter(|(i, _)| Some(*i) != skip)
            .map(|(i, action)| {
                let recent = trigger != Some(Trigger::Click)
                    && state
                        .last_played
                        .get(i)
                        .copied()
                        .flatten()
                        .is_some_and(|last| {
                            now.saturating_duration_since(last) < Duration::from_secs(90)
                        });
                let preferred = trigger.is_none()
                    && mood != Mood::Normal
                    && !action.imported
                    && crate::emotion_lines::affinity(mood, &action.id);
                let factor = (if recent { 1u64 } else { 4 }) * (if preferred { 2 } else { 1 });
                (
                    i,
                    action.options.category,
                    u64::from(action.options.weight) * factor,
                    factor,
                )
            })
    };
    let mut totals = [0u64; 6];
    let mut freshness = [0u64; 6];
    for (_, category, weight, factor) in available() {
        let index = category as usize;
        totals[index] += weight;
        freshness[index] = freshness[index].max(factor);
    }
    let category = if trigger.is_none() {
        // Penalize a category only when all its eligible clips are recent.
        let chances = std::array::from_fn::<_, 6, _>(|i| u64::from(weights[i]) * freshness[i]);
        let mut draw = ticket(chances.iter().sum(), rolls.0)?;
        Some(
            Category::ALL
                .into_iter()
                .find(|c| draw.take(chances[*c as usize]))?,
        )
    } else {
        None
    };
    let total = match category {
        Some(c) => totals[c as usize],
        None => totals.iter().sum(),
    };
    let mut draw = ticket(total, rolls.1)?;
    available().find_map(|(i, group, weight, _)| {
        (category.is_none_or(|c| c == group) && draw.take(weight)).then_some(i)
    })
}

fn after_lift(catalog: &Catalog, looping: usize, end: usize, held: bool) -> usize {
    if held && catalog.actions[looping].enabled() {
        looping
    } else if catalog.actions[end].enabled() {
        end
    } else {
        catalog.idle
    }
}

struct Ticket(u64);
fn ticket(total: u64, roll: f64) -> Option<Ticket> {
    (total > 0).then(|| Ticket(((roll * total as f64) as u64).min(total - 1)))
}
impl Ticket {
    fn take(&mut self, weight: u64) -> bool {
        if self.0 < weight {
            return true;
        }
        self.0 -= weight;
        false
    }
}

/// `Random` always tries a click action; `Mixed` splits evenly with the legacy
/// press effect; `Press` and `Off` never select an action.
fn click_action_wins(mode: ClickMode, roll: f64) -> bool {
    match mode {
        ClickMode::Random | ClickMode::Together => true,
        ClickMode::Mixed => roll < 0.5,
        ClickMode::Press | ClickMode::Off => false,
    }
}

/// Whether the last idle action is due again, measured from its trigger time.
/// Reading the interval here means a saved change takes effect on the next
/// tick instead of waiting for the old deadline.
fn idle_action_due(last: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= interval)
}

/// Autonomous activity is the only trigger the routine adjusts: manual play
/// bypasses this, and click, idle and paired playback keep the saved weights.
fn auto_category_weights(
    settings: &crate::config::Settings,
    trigger: Option<Trigger>,
    local: SYSTEMTIME,
) -> [u16; 6] {
    if trigger.is_none() && settings.routine_enabled {
        crate::routine::category_weights(
            settings.category_weights,
            crate::routine::Phase::from_local(local),
        )
    } else {
        settings.category_weights
    }
}

/// Effective wait before the next autonomous attempt. With the routine off it
/// is the saved interval; otherwise it follows the cached local phase.
fn auto_interval(
    settings: &crate::config::Settings,
    clock: &mut crate::routine::Clock,
    now: Instant,
) -> Duration {
    if settings.routine_enabled {
        clock
            .phase(now)
            .effective_interval(settings.autonomy_interval_seconds)
    } else {
        Duration::from_secs(settings.autonomy_interval_seconds.into())
    }
}

impl Pet {
    pub(super) fn can_play_action(&self) -> bool {
        self.visible && !self.media.avatar_showing && self.media.avatar_load.is_none()
    }

    pub(super) fn request_action(&mut self, clip: usize) -> Result<u64> {
        self.request_action_with_reason(clip, Reason::Manual)
    }

    pub(super) fn request_action_with_reason(
        &mut self,
        clip: usize,
        reason: Reason,
    ) -> Result<u64> {
        let action = &self.catalog.actions[clip];
        if !self.can_play_action() {
            return Err("请先显示默认角色再播放动作".into());
        }
        if !action.enabled() {
            return Err("该动作已停用。".into());
        }
        self.feelings.pending_drag = None;
        self.clear_action_request();
        let action = &self.catalog.actions[clip];
        self.actions.next_request += 1;
        let id = self.actions.next_request;
        let row = Receipt {
            request_id: id,
            clip,
            reason,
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
        self.cancel_wander();
        self.actions.successor = None;
        self.actions.held = None;
        self.actions.reaction = None;
        self.actions.ambient = None;
        self.actions.pair_start = None;
        self.actions.chain.clear();
        self.actions.press_on_start = None;
        self.actions.playing_reason = None;
        self.actions.successor_reason = None;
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
        let now = Instant::now();
        if clip != self.catalog.idle {
            if self.actions.last_played.len() <= clip {
                self.actions.last_played.resize(clip + 1, None);
            }
            self.actions.last_played[clip] = Some(now);
        }
        // A chain segment joins only when its first frame is actually shown.
        // The playback clock starts with the first segment's first frame, not
        // with the request or with predecode.
        if self.actions.ambient == Some(clip) {
            if self.actions.chain.is_empty() {
                if self.actions.pair_start == Some(clip) {
                    self.actions.chain.begin(clip);
                    self.actions.chain.mark_started(now);
                }
            } else if self.actions.chain.current() != Some(clip) {
                self.actions.chain.append(clip);
            }
        }
        let requested = self.update_action(clip, Stage::Accepted, Stage::Playing, None);
        let inherited = self
            .actions
            .successor_reason
            .take()
            .filter(|(successor, _)| *successor == clip)
            .map(|(_, reason)| reason);
        self.actions.playing_reason = if clip == self.catalog.idle {
            None
        } else if requested {
            self.actions.receipts.back().map(|row| row.reason)
        } else {
            inherited
        };
        let action = &self.catalog.actions[clip];
        if let Some(reason) = self.actions.playing_reason.filter(|_| action.listed()) {
            self.store.settings.play_history.record(
                &action.id,
                reason,
                crate::focus::now_ms() / 1000,
            );
            self.changed();
        }
        self.record_library_play(clip);
    }

    pub(super) fn action_ended(&mut self, clip: usize) {
        if self.actions.reaction == Some(clip) {
            self.actions.reaction = None;
        }
        self.update_action(clip, Stage::Playing, Stage::Ended, None);
    }

    pub(super) fn action_failed(&mut self, clip: usize, error: &str, opening: bool) {
        if self.actions.reaction == Some(clip) {
            self.actions.reaction = None;
        }
        if self.actions.held == Some(clip) {
            if self.catalog.bindings.drag == Some(clip)
                || self
                    .catalog
                    .bindings
                    .drag_transition
                    .is_some_and(|[start, _]| start == clip)
            {
                if let Some(drag) = &mut self.drag {
                    drag.clip_failed = true;
                }
            }
            self.cancel_wander();
            self.actions.held = None;
        }
        if self.actions.ambient == Some(clip) {
            self.actions.ambient = None;
            self.actions.pair_start = None;
            self.actions.chain.clear();
        }
        if self.actions.press_on_start == Some(clip) {
            self.actions.press_on_start = None;
        }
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
        self.action_response(clip, Reason::Manual)
    }

    fn play_action_event(&mut self, event: &str) -> Value {
        if event != "work_done" {
            return json!({"ok":false,"error":"unknown_event"});
        }
        use crate::interaction_events::{Outcome, Trigger};
        match self.interaction_event(Trigger::WorkDone, Instant::now()) {
            Ok(Outcome::Played(request)) => {
                return json!({"ok":true,"requestId":request,"state":"accepted"})
            }
            Ok(Outcome::Spoken) => return json!({"ok":true,"state":"spoken"}),
            Ok(Outcome::Skipped) => {}
            Err(error) => return json!({"ok":false,"error":error.to_string()}),
        }
        let clip = match self.store.settings.event_actions.get(event) {
            Some(id) => self.bound_clip(id),
            None => self.catalog.bindings.work_done,
        };
        let Some(clip) = clip else {
            return json!({"ok":false,"error":"event_unbound"});
        };
        if !self.catalog.actions[clip].enabled() {
            return json!({"ok":false,"error":"action_disabled"});
        }
        if !self.can_play_action() {
            return json!({"ok":false,"error":"default_character_unavailable"});
        }
        if !self.ready_for_binding(false) {
            return json!({"ok":false,"error":"character_busy"});
        }
        self.action_response(clip, Reason::Event)
    }

    fn bound_clip(&self, id: &str) -> Option<usize> {
        self.catalog.index_by_id(id).filter(|&i| {
            let action = &self.catalog.actions[i];
            action.editable() && !action.options.trigger.is_sleep()
        })
    }

    pub(super) fn ready_for_binding(&self, replace_ambient: bool) -> bool {
        if !self.auto_interaction_allowed()
            || self.rest.sleeping()
            || self.actions.sleep.is_some()
            || self.wander.motion_start().is_some()
        {
            return false;
        }
        let active = self.active.as_ref().and_then(|a| a.clip);
        (self.pending.is_none() && active == Some(self.catalog.idle))
            || (replace_ambient
                && self.actions.can_replace_ambient(
                    self.pending.map_or(active, |(_, clip)| clip),
                    self.queued,
                ))
    }

    pub(super) fn play_bound_event(&mut self, event: &str) -> Result<()> {
        let Some(id) = self.store.settings.event_actions.get(event) else {
            return Ok(());
        };
        if let Some(clip) = self.bound_clip(id) {
            if self.catalog.actions[clip].enabled() && self.ready_for_binding(event == "focus_end")
            {
                self.request_action_with_reason(clip, Reason::Event)?;
            }
        }
        Ok(())
    }

    fn line_clip(&self, id: &str, now: Instant) -> Option<usize> {
        self.bound_clip(id).filter(|&i| {
            self.catalog.actions[i].enabled() && self.actions.cooled_down(&self.catalog, i, now)
        })
    }

    pub(super) fn battery_feedback(
        &mut self,
        event: crate::battery::Event,
        now: Instant,
    ) -> Result<()> {
        use crate::battery::Event::*;
        let (text, action) = match event {
            Plugged => ("接上电源啦！", Some("happy_jump")),
            Unplugged => ("要带我出去吗？", Some("look_around")),
            Low => ("电量不到 20% 啦，记得充电哦。", None),
            Critical => ("电量不到 10% 了，快接上电源吧！", None),
            Full => ("充满啦！", Some("happy_jump")),
        };
        if self.store.settings.speech_enabled {
            let priority = if action.is_none() {
                crate::Priority::Notice
            } else {
                crate::Priority::Ambient
            };
            if event == Low && self.store.settings.richer_lines {
                self.say(
                    format!(
                        "电量不到 20% 啦。{}",
                        crate::scene_lines::low_power(crate::sample().0)
                    ),
                    now,
                    priority,
                )?;
            } else {
                self.say(text, now, priority)?;
            }
        }
        self.play_ambient_clip(action.and_then(|id| self.line_clip(id, now)))
    }

    pub(super) fn tutorial_wave(&mut self) -> Result<()> {
        self.play_ambient_clip(self.line_clip("wave", Instant::now()))
    }

    pub(super) fn play_ambient_line(&mut self, line: &str) -> Result<()> {
        let Some(id) = self.store.settings.ambient_actions.get(line) else {
            return Ok(());
        };
        self.play_ambient_clip(self.line_clip(id, Instant::now()))
    }

    fn play_ambient_clip(&mut self, clip: Option<usize>) -> Result<()> {
        if let Some(clip) = clip {
            if self.ready_for_binding(false) {
                self.request_action_with_reason(clip, Reason::Event)?;
                self.actions.ambient = Some(clip);
            }
        }
        Ok(())
    }

    fn action_response(&mut self, clip: usize, reason: Reason) -> Value {
        match self.request_action_with_reason(clip, reason) {
            Ok(request) => json!({"ok":true,"requestId":request,"state":"accepted"}),
            Err(error) => json!({"ok":false,"error":error.to_string()}),
        }
    }

    fn auto_interaction_allowed(&self) -> bool {
        self.can_play_action()
            && self.drag.is_none()
            && !self.physics.flying()
            && self.press.is_none()
            && !self.store.settings.follow_mouse
            && !self.focus_pending()
            && !self.recycle.pending()
            && self.drop_count == 0
            && !self.desktop.peek.is_hidden()
    }

    fn idle_for_auto(&self) -> bool {
        self.auto_interaction_allowed()
            && self.pending.is_none()
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.clip == Some(self.catalog.idle))
    }

    pub(super) fn hover_allowed(&self) -> bool {
        self.store.settings.proximity_reaction_enabled
            && self.store.settings.proximity_reaction_amplitude > 0.
            && !self.store.settings.click_through
            && self.controls.pressed.is_none()
            && self.ready_for_binding(false)
    }

    pub(super) fn play_impact(&mut self) -> Result<bool> {
        if let Some(clip) = self.catalog.bindings.impact {
            if self.can_play_action()
                && self.catalog.actions[clip].enabled()
                && self.pending.is_none()
                && self.active.as_ref().is_some_and(|a| {
                    a.clip == Some(self.catalog.idle)
                        || (a.clip.is_some()
                            && a.clip == self.actions.held
                            && self.physics.flying())
                })
            {
                self.request_action_with_reason(clip, Reason::Event)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn press_first_frame(&mut self, clip: usize, now: Instant) {
        if self.actions.press_on_start.take() == Some(clip)
            && self.store.settings.click_mode == ClickMode::Together
            && self.drag.is_none()
        {
            self.start_press(now);
        }
    }

    pub(super) fn interrupt_ambient(&mut self) -> Result<()> {
        if self.actions.ambient.is_some() {
            self.clear_action_request();
            self.select(self.catalog.idle)?;
        }
        Ok(())
    }

    fn choose_auto(&self, trigger: Option<Trigger>, now: Instant) -> Option<usize> {
        let (group, action, _) = crate::sample();
        let local = if trigger == Some(Trigger::Click) {
            SYSTEMTIME::default()
        } else {
            local_time()
        };
        let weights = auto_category_weights(&self.store.settings, trigger, local);
        pick_action(
            &self.catalog,
            trigger,
            &self.actions,
            &weights,
            now,
            (group, action),
            local,
            if self.store.settings.emotion_enabled && self.store.settings.emotion_auto {
                self.feelings.state.mood(now)
            } else {
                Mood::Normal
            },
        )
    }

    pub(super) fn reset_autonomy(&mut self) {
        self.actions.activity_since = None;
        self.actions.routine.clear();
    }

    pub(super) fn interrupt_reaction(&mut self) -> Result<()> {
        if self.actions.reaction.is_some() {
            self.clear_action_request();
            self.select(self.catalog.idle)?;
        }
        Ok(())
    }

    pub(super) fn reaction_ready(&self) -> bool {
        self.ready_for_binding(true)
            || (self.actions.reaction.is_some()
                && self.auto_interaction_allowed()
                && !self.rest.sleeping()
                && self.actions.sleep.is_none()
                && self.wander.motion_start().is_none())
    }

    pub(super) fn play_click_action(
        &mut self,
        line: Option<&str>,
        preferred: Option<&str>,
    ) -> Result<bool> {
        let mode = self.store.settings.click_mode;
        // A click may replace a background request directly, even while its
        // first frame is decoding. Never queue an idle frame in between.
        let ready = if preferred.is_some() {
            self.reaction_ready()
        } else {
            self.ready_for_binding(true)
        };
        if !ready || !click_action_wins(mode, crate::sample().1) {
            self.interrupt_ambient()?;
            return Ok(mode == ClickMode::Off);
        }
        let now = Instant::now();
        let bound = line
            .and_then(|line| self.store.settings.click_actions.get(line))
            .and_then(|id| self.line_clip(id, now));
        let choice = preferred
            .and_then(|id| self.line_clip(id, now))
            .filter(|&i| {
                let action = &self.catalog.actions[i];
                !action.imported
                    && action.options.trigger.includes(Trigger::Click)
                    && action.options.weight > 0
            });
        let Some(clip) = bound
            .or(choice)
            .or_else(|| self.choose_auto(Some(Trigger::Click), now))
        else {
            self.interrupt_ambient()?;
            return Ok(false);
        };
        if self.actions.reaction == Some(clip) && bound.is_none() {
            return Ok(true);
        }
        self.actions.last_auto = Some(clip);
        self.request_action_with_reason(clip, Reason::Click)?;
        if preferred.is_some() && bound.is_none() {
            self.actions.reaction = Some(clip);
        }
        if mode == ClickMode::Together {
            self.actions.press_on_start = Some(clip);
        }
        Ok(true)
    }

    pub(super) fn held_clip_active(&self, clip: usize) -> bool {
        self.actions.held == Some(clip)
    }

    pub(super) fn sync_motion_action(&mut self) -> Result<()> {
        let bindings = &self.catalog.bindings;
        let walk = self.desired_wander_clip();
        if bindings.drag.is_none() && walk.is_none() && self.actions.held.is_none() {
            return Ok(());
        }
        let blocked = !self.can_play_action()
            || self.rest.sleeping()
            || self.focus_pending()
            || self.recycle.pending()
            || self.drop_count != 0;
        let transition = bindings.drag_transition;
        let lifting = transition.is_some_and(|[start, _]| self.actions.held == Some(start));
        let dragging = lifting || (bindings.drag.is_some() && self.actions.held == bindings.drag);
        let desired = if blocked {
            None
        } else if let Some(drag) = &self.drag {
            bindings
                .drag
                .filter(|_| !drag.clip_failed && (drag.moved || (drag.caught && dragging)))
        } else if self.physics.flying() {
            bindings.drag.filter(|_| dragging)
        } else {
            self.wander.motion_start().and(walk)
        };
        let desired = desired.filter(|&clip| self.catalog.actions[clip].enabled());
        if self.actions.held == desired {
            return Ok(());
        }
        if lifting && desired == bindings.drag {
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
                if let Some([start, end]) = transition {
                    if self.drag.is_none() && !blocked && !self.physics.flying() {
                        if previous == start {
                            // Release mid-lift: finish the lift before landing.
                            return Ok(());
                        }
                        if self.catalog.bindings.drag == Some(previous)
                            && self.catalog.actions[end].enabled()
                        {
                            return self.select(end);
                        }
                    }
                }
                return self.select(self.catalog.idle);
            }
        }
        if let (Some(looping), Some([start, end])) = (bindings.drag, transition) {
            if desired == Some(looping)
                && self.queued.is_none()
                && self.pending.is_some_and(|(_, clip)| clip == Some(end))
            {
                // Suppress the pending landing frame when the user grabs again.
                let clip = if self.catalog.actions[start].enabled() {
                    start
                } else {
                    looping
                };
                self.actions.held = Some(clip);
                return self.select(clip);
            }
        }
        if let Some(clip) = desired.filter(|_| self.pending.is_none()) {
            let current = self.active.as_ref().and_then(|active| active.clip);
            let clip =
                if let Some([start, end]) = transition.filter(|_| bindings.drag == Some(clip)) {
                    if current == Some(start) {
                        // A second drag caught the lift before it could land.
                        self.actions.held = Some(start);
                        return Ok(());
                    }
                    if current != Some(self.catalog.idle) && current != Some(end) {
                        return Ok(());
                    }
                    if self.catalog.actions[start].enabled() {
                        start
                    } else {
                        clip
                    }
                } else if current == Some(self.catalog.idle) {
                    clip
                } else {
                    return Ok(());
                };
            self.clear_successor();
            self.actions.held = Some(clip);
            self.select(clip)?;
        }
        Ok(())
    }

    pub(super) fn action_tick(&mut self, now: Instant) -> Result<()> {
        self.finish_drag_reaction(now)?;
        let blocked = self.rest.sleeping()
            || self.focus_pending()
            || self.recycle.pending()
            || self.drop_count != 0
            || self.physics.flying()
            || self.store.settings.follow_mouse
            || self.desktop.peek.is_hidden();
        if blocked
            || self.drag.is_some()
            || self.rest.resting()
            || self.rest.action_idle
            || !self.store.settings.autonomy_enabled
            || !self.can_play_action()
        {
            self.reset_autonomy();
        } else {
            let since = *self.actions.activity_since.get_or_insert(now);
            let interval = auto_interval(&self.store.settings, &mut self.actions.routine, now);
            if now.duration_since(since) >= interval
                && self.idle_for_auto()
                && self.wander.motion_start().is_none()
                && self.actions.sleep.is_none()
            {
                self.actions.activity_since = Some(now);
                if let Some(clip) = self.choose_auto(None, now) {
                    self.request_action_with_reason(clip, Reason::Autonomous)?;
                    self.actions.ambient = Some(clip);
                    self.actions.pair_start = self.store.settings.auto_pairs.then_some(clip);
                    self.actions.last_auto = Some(clip);
                }
            }
        }
        // A stationary button-down is still a potential click. Holding or
        // moving hands control to the drag interaction instead.
        if blocked
            || self
                .drag
                .as_ref()
                .is_some_and(|drag| drag.moved || drag.held || drag.caught)
        {
            self.interrupt_ambient()?;
        }
        if self.rest.sleeping() {
            self.actions.idle_since = None;
            if !self.actions.sleep_attempted && self.idle_for_auto() {
                self.actions.sleep_attempted = true;
                let chosen = if self.store.settings.random_sleep {
                    random_sleep_clips(&self.catalog, crate::sample().0)
                } else {
                    playable_sleep_clips(&self.catalog)
                };
                if let Some(clips) = chosen {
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
        } else if self.rest.action_idle && self.store.settings.idle_actions_enabled {
            self.actions.sleep_attempted = false;
            let interval = Duration::from_secs_f64(self.store.settings.idle_interval_seconds);
            if idle_action_due(self.actions.idle_since, now, interval)
                && self.idle_for_auto()
                && self.wander.motion_start().is_none()
            {
                self.actions.idle_since = Some(now);
                if let Some(clip) = self.choose_auto(Some(Trigger::Idle), now) {
                    self.actions.last_auto = Some(clip);
                    self.request_action_with_reason(clip, Reason::Idle)?;
                    self.actions.ambient = Some(clip);
                }
            }
        } else {
            self.actions.sleep_attempted = false;
            self.actions.idle_since = None;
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
        let bindings = &self.catalog.bindings;
        if let (Some(looping), Some([start, end])) = (bindings.drag, bindings.drag_transition) {
            if clip == start {
                return after_lift(
                    &self.catalog,
                    looping,
                    end,
                    self.held_clip_active(start) || self.physics.flying(),
                );
            }
        }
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
        if let Some(next) = self.next_gait_action(clip, self.catalog.idle) {
            return next;
        }
        if self.store.settings.video_walk
            && self.actions.held == Some(clip)
            && self.wander_clip() == Some(clip)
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
        let settings = &self.store.settings;
        if self.auto_chain_may_continue(clip) {
            if let Some(next) = self.actions.paired_clip(
                &self.catalog,
                clip,
                &settings.category_weights,
                Instant::now(),
            ) {
                return next;
            }
        }
        let next = self.catalog.after(clip);
        if self.catalog.actions[next].enabled() {
            next
        } else {
            self.catalog.idle
        }
    }

    /// Whether an automatic random chain may still follow `clip` right now.
    /// Sleep, wander, a pending or queued manual/high-priority request and the
    /// usual interaction exclusions all stop the chain before it can steal
    /// their playback.
    fn auto_chain_may_continue(&self, clip: usize) -> bool {
        let settings = &self.store.settings;
        let current = if self.actions.chain.is_empty() {
            self.actions.pair_start == Some(clip) && self.actions.ambient == Some(clip)
        } else {
            self.actions.chain.current() == Some(clip)
                && self.actions.pair_start == self.actions.chain.first()
                && self.actions.ambient == Some(clip)
        };
        current
            && settings.auto_pairs
            && settings.autonomy_enabled
            && !self.rest.resting()
            && !self.rest.action_idle
            && self.auto_interaction_allowed()
            && self.wander.motion_start().is_none()
            && self.actions.sleep.is_none()
            && self.pending.is_none()
            && self.queued.is_none()
    }

    /// Whether `next` is the built-in directed follower of the current
    /// automatic chain clip. Explicit `next` successors are never auto steps,
    /// so catalog-defined continuations keep priority and budget exemption.
    fn is_auto_chain_step(&self, clip: usize, next: usize) -> bool {
        if next == self.catalog.idle {
            return false;
        }
        let current = if self.actions.chain.is_empty() {
            self.actions.pair_start == Some(clip) && self.actions.ambient == Some(clip)
        } else {
            self.actions.chain.current() == Some(clip)
                && self.actions.pair_start == self.actions.chain.first()
                && self.actions.ambient == Some(clip)
        };
        current
            && self.catalog.actions[clip].options.next.is_none()
            && self.catalog.actions.get(next).is_some_and(|target| {
                action_sequence::follows(&self.catalog.actions[clip].id, &target.id)
            })
    }

    /// Live participation checks for an auto-chain follower. Time-based
    /// eligibility was already frozen with the predecode plan; these checks
    /// react to settings changed while the current last frame plays.
    fn chain_follow_allowed(&self, clip: usize, next: usize) -> bool {
        let weights = &self.store.settings.category_weights;
        autonomous(&self.catalog.actions[clip], weights)
            && self.catalog.actions.get(next).is_some_and(|target| {
                !target.imported
                    && autonomous(target, weights)
                    && target.options.weight != 0
                    && target.options.next.is_none()
            })
    }

    /// Checks whether the predecoded follower still fits the chain's total
    /// playback budget. The container's declared duration, scaled by the
    /// follower's speed, is used when available; otherwise only the playback
    /// clock read bounds the decision.
    fn chain_switch_fits(&self, successor: &Successor, next: usize, now: Instant) -> bool {
        let duration = successor
            .first
            .as_ref()
            .and_then(|first| first.as_ref().ok())
            .and_then(|frame| frame.total)
            .map(|total| {
                crate::motion::playback_duration(
                    total,
                    self.catalog.actions[next].options.speed_percent,
                )
            });
        action_sequence::fits(&self.actions.chain, now, next, duration)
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
        // The chosen clip stays fixed until this plan is used or invalidated,
        // so finish_clip can switch with the exact frame decoded here.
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
        let now = Instant::now();
        let idle = self.catalog.idle;
        let successor = self.actions.successor.take();
        let planned = successor.as_ref().map(|item| item.clip);
        let usable = planned.is_some_and(|next| self.catalog.actions[next].enabled());
        let auto_step = planned.is_some_and(|next| self.is_auto_chain_step(clip, next));
        let chain_go = auto_step
            && self.auto_chain_may_continue(clip)
            && planned.is_some_and(|next| self.chain_follow_allowed(clip, next));
        let fits = auto_step
            && planned.is_some_and(|next| {
                successor
                    .as_ref()
                    .is_some_and(|item| self.chain_switch_fits(item, next, now))
            });
        // Use the successor locked in at predecode time whenever it is still
        // valid. A clock edge between predecode and this switch therefore
        // cannot change the chosen clip; only a real invalidation or the
        // finite chain budget changes the outcome.
        let next = if auto_step {
            match action_sequence::settle(planned, idle, usable, true, chain_go, fits) {
                action_sequence::Decision::Use(next) => next,
                action_sequence::Decision::Recompute => self.next_action(clip),
                action_sequence::Decision::Stop => idle,
            }
        } else {
            // Drag, sleep, gait and explicit successors still consult live state.
            self.next_action(clip)
        };
        let auto_step = self.is_auto_chain_step(clip, next);
        self.actions.successor_reason = self
            .actions
            .playing_reason
            .filter(|_| next != idle && self.queued.is_none())
            .map(|reason| (next, reason));
        if self.catalog.bindings.drag == Some(next)
            && (self.actions.held == Some(clip) || self.physics.flying())
        {
            self.actions.held = Some(next);
        }
        if self.actions.ambient == Some(clip) {
            self.actions.ambient = (next != idle).then_some(next);
            if auto_step && next != idle {
                self.actions.last_auto = Some(next);
                if self.actions.chain.is_empty() {
                    self.actions.pair_start = None;
                }
            } else {
                self.actions.pair_start = None;
                self.actions.chain.clear();
            }
        }
        // Three-phase video gait: advance entry→loop→exit inside the wander
        // state and keep the next clip held while its first frame is prepared.
        let gait_finished = self.next_gait_action(clip, self.catalog.idle).is_some();
        if gait_finished {
            let advanced = self.gait_clip_finished(clip, Instant::now());
            self.actions.held = advanced;
        } else if self.actions.held == Some(clip)
            && self.wander_clip() == Some(clip)
            && self.store.settings.video_walk
        {
            self.end_video_walk(clip);
            self.actions.held = None;
        }
        if let Some(successor) = successor.filter(|item| item.clip == next) {
            if let Some(mut first) = successor.first {
                // Only a ready, natural handoff has a known final frame. Manual
                // requests, avatars and late decodes keep their original path.
                if self.soft_seams && self.queued.is_none() && self.press.is_none() {
                    if let (Some((Some(shown), tail)), Ok(head)) = (&self.displayed, &mut first) {
                        let a = &self.catalog.actions[clip];
                        let b = &self.catalog.actions[next];
                        if *shown == clip
                            && crate::seam::aligned(
                                (&a.source, &a.options),
                                (&b.source, &b.options),
                                self.mirrored(),
                                self.size(),
                            )
                        {
                            crate::seam::soften(tail, head);
                        }
                    }
                }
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

    #[test]
    fn release_during_lift_skips_the_loop_and_respects_disabled_landing() {
        let temp = Temp::new("drag-release");
        let mut catalog = load(
            &temp,
            &[action("hang", "loop", None), action("land", "once", None)],
        );
        let hang = catalog.index_by_id("hang").unwrap();
        let land = catalog.index_by_id("land").unwrap();
        assert_eq!(after_lift(&catalog, hang, land, false), land);
        catalog.actions[land].options.disabled = true;
        assert_eq!(after_lift(&catalog, hang, land, false), catalog.idle);
        assert_eq!(after_lift(&catalog, hang, land, true), hang);
        catalog.actions[hang].options.disabled = true;
        assert_eq!(after_lift(&catalog, hang, land, true), catalog.idle);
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
    fn random_sleep_draws_only_intact_enabled_sets() {
        let temp = Temp::new("random-sleep");
        let mut catalog = Catalog::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json"),
        )
        .unwrap();
        for prefix in ["a", "b"] {
            write_sleep_group(&temp.0, prefix);
        }
        catalog.load_imported(&temp.0).unwrap();
        let group = |prefix: &str| {
            ["start", "loop", "end"].map(|part| {
                catalog
                    .index_by_id(&format!("imported:{prefix}_{part}"))
                    .unwrap()
            })
        };
        let [a, b] = ["a", "b"].map(group);
        let builtin = catalog.bindings.sleep.unwrap();
        let draws = [0., 0.5, 1.].map(|roll| random_sleep_clips(&catalog, roll).unwrap());
        for set in [builtin, a, b] {
            assert!(draws.contains(&set));
        }
        catalog.actions[a[1]].options.disabled = true;
        catalog.actions[builtin[2]].options.disabled = true;
        assert_eq!(random_sleep_clips(&catalog, 0.), Some(b));
        catalog.actions[b[0]].options.disabled = true;
        assert_eq!(random_sleep_clips(&catalog, 1.), None);
    }

    #[test]
    fn schedule_checks_both_conditions_for_background_playback_only() {
        let temp = Temp::new("schedule");
        let mut row = action("test", "once", None);
        row["hidden"] = json!(false);
        let mut catalog = load(&temp, &[row]);
        let i = catalog.index_by_id("test").unwrap();
        let options = &mut catalog.actions[i].options;
        options.trigger = Trigger::ClickIdle;
        options.autonomous = true;
        options.period = crate::motion::Period::ALL[1];
        options.festival = crate::motion::Festival::ALL[1];
        let pick = |trigger, hour, day| {
            pick_action(
                &catalog,
                trigger,
                &State::default(),
                &[1; 6],
                Instant::now(),
                (0., 0.),
                SYSTEMTIME {
                    wHour: hour,
                    wMonth: 1,
                    wDay: day,
                    ..Default::default()
                },
                crate::emotion::Mood::Normal,
            )
        };
        for trigger in [None, Some(Trigger::Idle)] {
            assert_eq!(pick(trigger, 5, 1), Some(i));
            assert_eq!(pick(trigger, 9, 1), None);
            assert_eq!(pick(trigger, 5, 2), None);
        }
        assert_eq!(pick(Some(Trigger::Click), 9, 2), Some(i));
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

    fn set_action(catalog: &mut Catalog, id: &str, trigger: Trigger, weight: u16, disabled: bool) {
        let action = catalog
            .actions
            .iter_mut()
            .find(|action| action.id == id)
            .unwrap();
        action.options.trigger = trigger;
        action.options.weight = weight;
        action.options.disabled = disabled;
    }

    #[test]
    fn focus_end_can_only_replace_the_background_clip_without_a_waiting_request() {
        let mut state = State::default();
        assert!(!state.can_replace_ambient(None, None));
        assert!(!state.can_replace_ambient(Some(2), None));
        state.ambient = Some(2);
        assert!(state.can_replace_ambient(Some(2), None));
        assert!(!state.can_replace_ambient(Some(2), Some(3)));
        assert!(!state.can_replace_ambient(Some(3), None));
    }

    #[test]
    fn cooldown_expires_at_the_boundary_and_is_per_action() {
        let temp = Temp::new("line-cooldown");
        let mut catalog = load(
            &temp,
            &[action("wave", "once", None), action("jump", "once", None)],
        );
        let mut state = State::default();
        let now = Instant::now();
        for action in &mut catalog.actions[1..] {
            action.options.cooldown_seconds = 15;
        }
        state.last_played = vec![None, Some(now)];
        assert!(!state.cooled_down(&catalog, 1, now + Duration::from_millis(14999)));
        assert!(state.cooled_down(&catalog, 2, now));
        assert!(state.cooled_down(&catalog, 1, now + Duration::from_secs(15)));
        catalog.actions[1].options.cooldown_seconds = 0;
        assert!(state.cooled_down(&catalog, 1, now));
    }

    #[test]
    fn click_modes_split_between_the_action_and_the_legacy_press() {
        assert!(click_action_wins(ClickMode::Random, 0.));
        assert!(click_action_wins(ClickMode::Random, 1.));
        assert!(click_action_wins(ClickMode::Together, 1.));
        assert!(!click_action_wins(ClickMode::Press, 0.));
        assert!(click_action_wins(ClickMode::Mixed, 0.499));
        assert!(!click_action_wins(ClickMode::Mixed, 0.5));
        assert!(!click_action_wins(ClickMode::Off, 0.));
    }

    #[test]
    fn idle_interval_is_recomputed_from_the_last_trigger() {
        let now = Instant::now();
        assert!(idle_action_due(None, now, Duration::from_secs(30)));
        assert!(idle_action_due(
            Some(now - Duration::from_secs(30)),
            now,
            Duration::from_secs(30)
        ));
        assert!(!idle_action_due(
            Some(now - Duration::from_secs(29)),
            now,
            Duration::from_secs(30)
        ));
        // A shortened interval applies to the time already elapsed since the
        // last trigger, instead of waiting for the previously scheduled one.
        assert!(idle_action_due(
            Some(now - Duration::from_secs(40)),
            now,
            Duration::from_secs(30)
        ));
        assert!(!idle_action_due(
            Some(now - Duration::from_secs(40)),
            now,
            Duration::from_secs(600)
        ));
    }

    #[test]
    fn routine_weights_and_interval_only_apply_to_autonomous_activity() {
        let mut settings = crate::config::Settings::default();
        let saved = settings.category_weights;
        let morning = SYSTEMTIME {
            wHour: 8,
            ..Default::default()
        };
        let day = SYSTEMTIME {
            wHour: 12,
            ..Default::default()
        };
        let evening = SYSTEMTIME {
            wHour: 20,
            ..Default::default()
        };
        let night = SYSTEMTIME {
            wHour: 2,
            ..Default::default()
        };
        for trigger in [None, Some(Trigger::Click), Some(Trigger::Idle)] {
            assert_eq!(auto_category_weights(&settings, trigger, morning), saved);
        }

        settings.routine_enabled = true;
        assert_eq!(
            auto_category_weights(&settings, None, morning),
            [80, 20, 10, 20, 5, 5]
        );
        assert_eq!(
            auto_category_weights(&settings, None, day),
            [40, 20, 10, 20, 10, 5]
        );
        assert_eq!(
            auto_category_weights(&settings, None, evening),
            [40, 40, 10, 20, 5, 5]
        );
        assert_eq!(
            auto_category_weights(&settings, None, night),
            [80, 20, 10, 20, 5, 5]
        );
        for trigger in [Some(Trigger::Click), Some(Trigger::Idle)] {
            assert_eq!(auto_category_weights(&settings, trigger, morning), saved);
            assert_eq!(auto_category_weights(&settings, trigger, evening), saved);
        }

        // Zeroed categories stay zero even when the phase prefers them.
        settings.category_weights = [0, 20, 10, 20, 0, 5];
        assert_eq!(
            auto_category_weights(&settings, None, morning),
            [0, 20, 10, 20, 0, 5]
        );
        assert_eq!(
            auto_category_weights(&settings, None, day),
            [0, 20, 10, 20, 0, 5]
        );
        assert_eq!(
            auto_category_weights(&settings, None, evening),
            [0, 40, 10, 20, 0, 5]
        );

        // The routine switch gates the interval; when enabled it matches the
        // cached phase for the current local hour.
        let now = Instant::now();
        let mut clock = crate::routine::Clock::default();
        settings.autonomy_interval_seconds = 60;
        settings.routine_enabled = false;
        assert_eq!(
            auto_interval(&settings, &mut clock, now),
            Duration::from_secs(60)
        );
        settings.routine_enabled = true;
        let scaled = auto_interval(&settings, &mut clock, now + Duration::from_secs(1));
        assert!(
            [
                Duration::from_millis(48_000),
                Duration::from_secs(60),
                Duration::from_millis(72_000),
                Duration::from_secs(120),
            ]
            .contains(&scaled),
            "{scaled:?}"
        );
    }

    #[test]
    fn routine_preference_shifts_only_the_autonomous_category_draw() {
        let temp = Temp::new("routine-preference");
        let rows = ["daily", "play"].map(|id| {
            let mut row = action(id, "once", None);
            row["hidden"] = json!(false);
            row
        });
        let mut catalog = load(&temp, &rows);
        let daily = catalog.index_by_id("daily").unwrap();
        let play = catalog.index_by_id("play").unwrap();
        for i in [daily, play] {
            catalog.actions[i].options.autonomous = true;
            catalog.actions[i].options.trigger = Trigger::ClickIdle;
            catalog.actions[i].options.weight = 1;
        }
        catalog.actions[play].options.category = Category::Play;
        let now = Instant::now();
        let state = State::default();
        let evening = SYSTEMTIME {
            wHour: 20,
            ..Default::default()
        };
        let base = [40, 20, 10, 20, 5, 5];
        let preferred = crate::routine::category_weights(base, crate::routine::Phase::Evening);
        {
            let pick = |weights: &[u16; 6], roll: f64| {
                pick_action(
                    &catalog,
                    None,
                    &state,
                    weights,
                    now,
                    (roll, 0.),
                    evening,
                    crate::emotion::Mood::Normal,
                )
            };
            // Saved weights (40:20) land a 0.5 draw in Daily; the evening routine
            // doubles Play to 40, so the same draw lands in Play instead.
            assert_eq!(pick(&base, 0.5), Some(daily));
            assert_eq!(preferred, [40, 40, 10, 20, 5, 5]);
            assert_eq!(pick(&preferred, 0.5), Some(play));

            // A zeroed Play weight stays zero after the evening preference, so
            // Play never wins and its clip never becomes eligible.
            let no_play = crate::routine::category_weights(
                [40, 0, 10, 20, 5, 5],
                crate::routine::Phase::Evening,
            );
            assert_eq!(no_play, [40, 0, 10, 20, 5, 5]);
            for roll in [0., 0.5, 0.99, 1.] {
                assert_eq!(pick(&no_play, roll), Some(daily));
            }
        }

        // Doubling cannot revive a disabled clip either.
        catalog.actions[play].options.disabled = true;
        let pick = |weights: &[u16; 6], roll: f64| {
            pick_action(
                &catalog,
                None,
                &state,
                weights,
                now,
                (roll, 0.),
                evening,
                crate::emotion::Mood::Normal,
            )
        };
        for roll in [0., 0.5, 0.99] {
            assert_eq!(pick(&preferred, roll), Some(daily));
        }
    }

    #[test]
    fn picks_dual_actions_for_both_categories_and_skips_immediate_repeats() {
        let temp = Temp::new("pick-triggers");
        let mut catalog = load(
            &temp,
            &[
                action("click", "once", None),
                action("dual", "once", None),
                action("idle_only", "once", None),
            ],
        );
        set_action(&mut catalog, "click", Trigger::Click, 1, false);
        set_action(&mut catalog, "dual", Trigger::ClickIdle, 3, false);
        set_action(&mut catalog, "idle_only", Trigger::Idle, 1, false);
        let click = catalog.index_by_id("click").unwrap();
        let dual = catalog.index_by_id("dual").unwrap();
        let idle = catalog.index_by_id("idle_only").unwrap();
        let pick_action = |catalog: &Catalog, trigger, previous, roll| {
            super::pick_action(
                catalog,
                Some(trigger),
                &State {
                    last_auto: previous,
                    ..Default::default()
                },
                &[1; 6],
                Instant::now(),
                (0., roll),
                SYSTEMTIME::default(),
                crate::emotion::Mood::Normal,
            )
        };

        // Each click/idle category includes its own actions and dual actions.
        assert_eq!(pick_action(&catalog, Trigger::Click, None, 0.), Some(click));
        assert_eq!(pick_action(&catalog, Trigger::Idle, None, 0.), Some(dual));
        assert_eq!(
            pick_action(&catalog, Trigger::Click, None, 0.749),
            Some(dual)
        );
        assert_eq!(pick_action(&catalog, Trigger::Idle, None, 1.), Some(idle));

        // The previous auto clip is skipped while another candidate remains,
        // which also stops a dual action repeating across the two categories.
        assert_eq!(
            pick_action(&catalog, Trigger::Click, Some(dual), 0.),
            Some(click)
        );
        assert_eq!(
            pick_action(&catalog, Trigger::Idle, Some(dual), 0.),
            Some(idle)
        );

        // A disabled action never enters the pool.
        set_action(&mut catalog, "click", Trigger::Click, 1, true);
        assert_eq!(pick_action(&catalog, Trigger::Click, None, 0.), Some(dual));

        // A single remaining candidate may repeat instead of selecting nothing.
        set_action(&mut catalog, "click", Trigger::Click, 1, false);
        set_action(&mut catalog, "dual", Trigger::ClickIdle, 1, true);
        assert_eq!(
            pick_action(&catalog, Trigger::Click, Some(click), 0.),
            Some(click)
        );
    }

    #[test]
    fn automatic_pair_yields_to_explicit_chains_weights_and_cooldown() {
        let temp = Temp::new("pair");
        let mut catalog = load(
            &temp,
            &["nap", "stretch", "march"].map(|id| action(id, "once", None)),
        );
        let [a, b, c] = ["nap", "stretch", "march"].map(|id| catalog.index_by_id(id).unwrap());
        for index in [a, b, c] {
            catalog.actions[index].hidden = false;
            catalog.actions[index].options.autonomous = true;
        }
        let now = Instant::now();
        let mut state = State {
            pair_start: Some(a),
            ambient: Some(a),
            ..Default::default()
        };
        let pick = |s: &State, catalog: &Catalog| s.paired_clip(catalog, a, &[1; 6], now);
        assert_eq!(pick(&state, &catalog), Some(b));
        assert_eq!(state.paired_clip(&catalog, b, &[1; 6], now), None);
        assert_eq!(state.paired_clip(&catalog, a, &[0; 6], now), None);
        catalog.actions[a].options.next = Some("march".into());
        assert_eq!(pick(&state, &catalog), None);
        catalog.actions[a].options.next = None;
        catalog.actions[b].options.disabled = true;
        assert_eq!(pick(&state, &catalog), None);
        catalog.actions[b].options.disabled = false;
        catalog.actions[b].options.cooldown_seconds = 10;
        state.last_played.resize(catalog.actions.len(), None);
        state.last_played[b] = Some(now);
        assert_eq!(pick(&state, &catalog), None);
        assert_eq!(
            state.paired_clip(&catalog, a, &[1; 6], now + Duration::from_secs(10)),
            Some(b)
        );
    }

    #[test]
    fn automatic_chain_runs_three_directed_segments_without_replay_or_over_budget() {
        let temp = Temp::new("triple-chain");
        let mut catalog = load(
            &temp,
            &["nap", "stretch", "march"].map(|id| action(id, "once", None)),
        );
        let [a, b, c] = ["nap", "stretch", "march"].map(|id| catalog.index_by_id(id).unwrap());
        for index in [a, b, c] {
            catalog.actions[index].hidden = false;
            catalog.actions[index].options.autonomous = true;
        }
        let now = Instant::now();
        let mut state = State::default();
        state.pair_start = Some(a);
        state.ambient = Some(a);
        state.chain.begin(a);
        state.chain.mark_started(now);
        assert_eq!(state.paired_clip(&catalog, a, &[1; 6], now), Some(b));

        // The second segment follows to the third only after it really starts.
        assert_eq!(state.paired_clip(&catalog, b, &[1; 6], now), None);
        state.ambient = Some(b);
        assert!(state.chain.append(b));
        assert_eq!(state.paired_clip(&catalog, b, &[1; 6], now), Some(c));

        // Three segments fill the chain; the next switch returns to idle.
        state.ambient = Some(c);
        assert!(state.chain.append(c));
        assert_eq!(state.paired_clip(&catalog, c, &[1; 6], now), None);
        assert!(!state.chain.append(a));

        // A follower that already played in this chain is never replayed.
        let mut looped = State::default();
        looped.pair_start = Some(c);
        looped.ambient = Some(b);
        looped.chain.begin(c);
        assert!(looped.chain.append(b));
        assert_eq!(looped.paired_clip(&catalog, b, &[1; 6], now), None);

        // An explicit successor on a middle segment wins over the auto pair.
        let mut explicit = State::default();
        explicit.pair_start = Some(a);
        explicit.ambient = Some(b);
        explicit.chain.begin(a);
        assert!(explicit.chain.append(b));
        catalog.actions[b].options.next = Some("march".into());
        assert_eq!(explicit.paired_clip(&catalog, b, &[1; 6], now), None);
        catalog.actions[b].options.next = None;

        // The playback clock alone bounds the chain even before the next
        // clip's declared duration is known.
        let mut paced = State::default();
        paced.pair_start = Some(a);
        paced.ambient = Some(a);
        paced.chain.begin(a);
        paced.chain.mark_started(now);
        assert_eq!(
            paced.paired_clip(
                &catalog,
                a,
                &[1; 6],
                now + action_sequence::MAX_PLAYBACK - Duration::from_millis(1),
            ),
            Some(b)
        );
        assert_eq!(
            paced.paired_clip(&catalog, a, &[1; 6], now + action_sequence::MAX_PLAYBACK),
            None
        );
    }

    #[test]
    fn settled_predecode_choice_is_stable_across_a_clock_boundary() {
        use super::action_sequence::{settle, Decision};
        let idle = 0;
        // The plan captured at predecode is reused at the switch even if the
        // clock crossed an eligibility edge in between.
        assert_eq!(
            settle(Some(3), idle, true, true, true, true),
            Decision::Use(3)
        );
        assert_eq!(
            settle(Some(3), idle, true, false, false, false),
            Decision::Use(3)
        );
        // Real invalidations still take effect before the switch.
        assert_eq!(
            settle(Some(3), idle, false, false, true, true),
            Decision::Recompute
        );
        assert_eq!(
            settle(Some(3), idle, true, true, false, true),
            Decision::Recompute
        );
        assert_eq!(
            settle(Some(3), idle, true, true, true, false),
            Decision::Stop
        );
        assert_eq!(
            settle(None, idle, false, false, false, false),
            Decision::Recompute
        );
    }

    #[test]
    fn recent_playback_bias_expires_and_never_overrides_click_weights() {
        let temp = Temp::new("recent-selection");
        let mut catalog = load(
            &temp,
            &[action("first", "once", None), action("other", "once", None)],
        );
        let [a, b] = ["first", "other"].map(|id| catalog.index_by_id(id).unwrap());
        for i in [a, b] {
            let clip = &mut catalog.actions[i];
            clip.hidden = false;
            clip.options.trigger = Trigger::ClickIdle;
            clip.options.autonomous = true;
            clip.options.weight = 1;
        }
        let now = Instant::now();
        let mut state = State::default();
        state.last_played.resize(catalog.actions.len(), None);
        state.last_played[a] = Some(now);
        let pick = |catalog: &Catalog, trigger, secs| {
            pick_action(
                catalog,
                trigger,
                &state,
                &[1; 6],
                now + Duration::from_secs(secs),
                (0.3, 0.3),
                SYSTEMTIME::default(),
                crate::emotion::Mood::Normal,
            )
        };
        assert_eq!(pick(&catalog, Some(Trigger::Idle), 89), Some(b));
        assert_eq!(pick(&catalog, Some(Trigger::Click), 1), Some(a));
        assert_eq!(pick(&catalog, None, 89), Some(b));
        catalog.actions[b].options.category = Category::Play;
        assert_eq!(pick(&catalog, None, 89), Some(b));
        assert_eq!(pick(&catalog, None, 90), Some(a));
        catalog.actions[b].options.disabled = true;
        assert_eq!(pick(&catalog, None, 1), Some(a));
    }

    #[test]
    fn happy_bias_only_affects_eligible_autonomous_clips() {
        use crate::emotion::Mood;
        let temp = Temp::new("mood");
        let mut catalog = load(
            &temp,
            &[action("march", "once", None), action("other", "once", None)],
        );
        let [march, other] = ["march", "other"].map(|id| catalog.index_by_id(id).unwrap());
        for i in [march, other] {
            let clip = &mut catalog.actions[i];
            clip.hidden = false;
            clip.options.trigger = Trigger::ClickIdle;
            clip.options.autonomous = true;
            clip.options.weight = 1;
        }
        let pick = |catalog: &Catalog, trigger, mood| {
            pick_action(
                catalog,
                trigger,
                &State::default(),
                &[1; 6],
                Instant::now(),
                (0., 0.55),
                SYSTEMTIME::default(),
                mood,
            )
        };
        assert_eq!(pick(&catalog, None, Mood::Normal), Some(other));
        assert_eq!(pick(&catalog, None, Mood::Happy), Some(march));
        assert_eq!(
            pick(&catalog, Some(Trigger::Idle), Mood::Happy),
            Some(other)
        );
        assert_eq!(
            pick(&catalog, Some(Trigger::Click), Mood::Happy),
            Some(other)
        );
        catalog.actions[march].options.disabled = true;
        assert_eq!(pick(&catalog, None, Mood::Happy), Some(other));
    }

    #[test]
    fn autonomous_categories_skip_disabled_empty_and_cooling_clips() {
        let temp = Temp::new("activity");
        let clips = ["a", "b", "c"].map(|id| {
            let mut row = action(id, "once", None);
            row["hidden"] = json!(false);
            row
        });
        let mut catalog = load(&temp, &clips);
        let now = Instant::now();
        let mut state = State::default();
        let [a, b, c] = ["a", "b", "c"].map(|id| catalog.index_by_id(id).unwrap());
        for i in [a, b, c] {
            let o = &mut catalog.actions[i].options;
            o.autonomous = true;
            o.trigger = Trigger::ClickIdle;
            o.cooldown_seconds = 30;
        }
        catalog.actions[c].options.category = Category::Play;
        let pick = |catalog: &Catalog, state: &State, roll| {
            pick_action(
                catalog,
                None,
                state,
                &[1, 1, 100, 0, 0, 0],
                now,
                (roll, 0.),
                SYSTEMTIME::default(),
                crate::emotion::Mood::Normal,
            )
        };
        assert_eq!(pick(&catalog, &state, 0.49), Some(a));
        assert_eq!(pick(&catalog, &state, 0.5), Some(c));
        assert_eq!(
            pick_action(
                &catalog,
                None,
                &state,
                &[0; 6],
                now,
                (0., 0.),
                SYSTEMTIME::default(),
                crate::emotion::Mood::Normal
            ),
            None
        );
        state.last_played = vec![Some(now); catalog.actions.len()];
        for trigger in [None, Some(Trigger::Click), Some(Trigger::Idle)] {
            assert_eq!(
                pick_action(
                    &catalog,
                    trigger,
                    &state,
                    &[1; 6],
                    now,
                    (0., 0.),
                    SYSTEMTIME::default(),
                    crate::emotion::Mood::Normal
                ),
                None
            );
            assert_eq!(
                pick_action(
                    &catalog,
                    trigger,
                    &state,
                    &[1; 6],
                    now + Duration::from_secs(30),
                    (0., 0.),
                    SYSTEMTIME::default(),
                    crate::emotion::Mood::Normal
                ),
                Some(a)
            );
        }
        state.last_played[c] = None;
        assert_eq!(pick(&catalog, &state, 0.), Some(c));
        catalog.actions[c].options.disabled = true;
        assert_eq!(pick(&catalog, &state, 0.), None);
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
