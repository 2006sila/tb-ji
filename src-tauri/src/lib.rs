use std::{
  fs,
  io::{Read, Write},
  collections::VecDeque,
  net::{TcpStream, ToSocketAddrs},
  sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Mutex},
  thread,
  time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};
use tauri::{
  menu::{CheckMenuItem, ContextMenu, Menu, MenuItem, PredefinedMenuItem},
  tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
  AppHandle, Emitter, Manager, State, Window, WindowEvent, DragDropEvent, WebviewUrl, WebviewWindowBuilder,
};

const DEFAULT_SETTINGS_JSON: &str = r##"{
  "scale": 0.72,
  "petSizeLocked": false,
  "squashStrength": 45,
  "pressEffectMode": "squash",
  "pressSquashEnabled": true,
  "pressSquashCount": 1,
  "pressSquashSpeed": 1,
  "pressSquashHold": false,
  "pressWobbleEnabled": false,
  "pressWobbleCount": 1,
  "pressWobbleSpeed": 1,
  "pressComboSpeed": 1,
  "pressRandomEnabled": false,
  "pressRandomCountEnabled": false,
  "speechBackground": "#2c1f3b",
  "speechTextColor": "#ffffff",
  "speechFontFamily": "Microsoft YaHei UI",
  "speechFontPath": null,
  "speechFontName": "",
  "speechOpacity": 0.93,
  "speechBackgroundImage": null,
  "speechFollowPet": true,
  "speechTextX": 0,
  "speechTextY": 0,
  "speechPositionLocked": false,
  "speechSizeLocked": false,
  "speechWidth": 300,
  "speechHeight": 150,
  "speechX": 8,
  "speechY": 80,
  "avatarPath": null,
  "avatarImportMode": "transparent",
  "x": null,
  "y": null,
  "bottomPinned": true,
  "followMouse": false,
  "followMouseIntervalMs": 16,
  "clickThrough": false,
  "settingsButtonHidden": false,
  "mirrorOnMove": false,
  "autoPeekEnabled": false,
  "peekVisiblePixels": 72,
  "peekTriggerDistance": 48,
  "proximityReactionEnabled": true,
  "proximityReactionDistance": 180,
  "proximityReactionAmplitude": 100,
  "proximityReactionMode": "look",
  "edgeSnapEnabled": false,
  "edgeSnapDistance": 24,
  "dragReturnToEdgeEnabled": false,
  "idleStateEnabled": false,
  "idleDelaySeconds": 120,
  "sleepDelaySeconds": 600,
  "idleSnapEnabled": false,
  "idleWakeOnInput": true,
  "focusTimerEnabled": true,
  "focusDurationMinutes": 25,
  "breakDurationMinutes": 5,
  "focusNotifyWindows": true,
  "focusSession": { "state": "idle", "endAt": null, "remainingSeconds": 0 },
  "wanderEnabled": false,
  "wanderMode": "occasional",
  "wanderMinDelaySeconds": 120,
  "wanderMaxDelaySeconds": 360,
  "wanderDistancePx": 190,
  "wanderEdgeMode": "free",
  "wanderContinuousEnabled": false,
  "wanderContinuousDurationSeconds": 10,
  "wanderMoveDurationSeconds": 1,
  "wanderPauseSeconds": 0,
  "wanderCustomProfiles": {
    "custom1": { "minDelaySeconds": 120, "maxDelaySeconds": 360, "distancePx": 190, "edgeMode": "free", "continuousEnabled": false, "continuousDurationSeconds": 10, "moveDurationSeconds": 1, "pauseSeconds": 0 },
    "custom2": { "minDelaySeconds": 120, "maxDelaySeconds": 360, "distancePx": 190, "edgeMode": "free", "continuousEnabled": false, "continuousDurationSeconds": 10, "moveDurationSeconds": 1, "pauseSeconds": 0 },
    "custom3": { "minDelaySeconds": 120, "maxDelaySeconds": 360, "distancePx": 190, "edgeMode": "free", "continuousEnabled": false, "continuousDurationSeconds": 10, "moveDurationSeconds": 1, "pauseSeconds": 0 }
  },
  "speechEnabled": true,
  "speechAlwaysVisible": false,
  "speechIntervalMinutes": 8,
  "settingsWindowX": null,
  "settingsWindowY": null,
  "settingsWindowWidth": 620,
  "settingsWindowHeight": 760,
  "recycleDropEnabled": true,
  "recycleDropSkipConfirmation": false,
  "customLines": [],
  "pressSquashLines": [],
  "launchAtLogin": false,
  "toolkitEnabled": true,
  "toolkitPort": 2975
}"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeHideEdge { Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug)]
struct PxRect { x: i32, y: i32, width: u32, height: u32 }

#[derive(Clone, Copy, Debug)]
struct HiddenSession {
  edge: EdgeHideEdge,
  restore: PxRect,
  hidden: PxRect,
  work_area: PxRect,
}

#[derive(Debug)]
struct EdgePeekController {
  session: Option<HiddenSession>,
  suppress_until: Instant,
  revision: u64,
}

impl EdgePeekController {
  fn new() -> Self { Self { session: None, suppress_until: Instant::now(), revision: 0 } }
  fn hidden(&self) -> bool { self.session.is_some() }
  fn suppress(&mut self, duration: Duration) {
    self.suppress_until = Instant::now() + duration;
    self.revision = self.revision.wrapping_add(1);
  }
  fn enter(&mut self, session: HiddenSession) {
    self.session = Some(session);
    self.revision = self.revision.wrapping_add(1);
  }
  fn finish_restore(&mut self, suppress: Duration) {
    self.session = None;
    self.suppress(suppress);
  }
  fn disarm(&mut self, suppress: Duration) {
    self.session = None;
    self.suppress(suppress);
  }
}

const EDGE_HIDE_TICK: Duration = Duration::from_millis(80);
const EDGE_HIDE_SETTLE: Duration = Duration::from_millis(250);
// Windows can report the invisible non-client/shadow frame in outer_position().
const EDGE_HIDE_TOLERANCE: i32 = 16;
const EDGE_HIDE_MOVE_VERIFY_TOLERANCE: i32 = 24;

struct AppState {
  settings: Mutex<Value>,
  settings_ready: AtomicBool,
  focus: Mutex<Value>,
  edge_hide: Mutex<EdgePeekController>,
  pointer_region: Mutex<Vec<Value>>,
  overlay_shape: Mutex<Value>,
  proximity: Mutex<Value>,
  idle: Mutex<Value>,
  drag_origin_edge: Mutex<Option<String>>,
  drag_active: Mutex<bool>,
  follow_direction: Mutex<i64>,
  follow_save_at: AtomicU64,
  drag_started_at: AtomicU64,
  wander: Mutex<Value>,
  speech_ready: Mutex<bool>,
  pending_speech: Mutex<Option<Value>>,
  speech_follow_offset: Mutex<Option<(i32, i32)>>,
  main_renderer_ready: Mutex<bool>,
  wander_generation: AtomicU64,
  settings_revision: AtomicU64,
  avatar_generation: AtomicU64,
}

fn default_settings() -> Value {
  serde_json::from_str(DEFAULT_SETTINGS_JSON).expect("default settings JSON must be valid")
}

fn settings_path(app: &AppHandle) -> Option<std::path::PathBuf> {
  app.path().app_data_dir().ok().map(|dir| dir.join("settings.json"))
}

fn finite_number(value: Option<&Value>, fallback: f64, min: f64, max: f64) -> Value {
  let number = value.and_then(Value::as_f64).unwrap_or(fallback);
  Value::from(number.clamp(min, max))
}

fn local_asset_path(value: &str) -> String {
  let raw = value.strip_prefix("file:///").unwrap_or(value);
  let mut decoded = Vec::with_capacity(raw.len());
  let bytes = raw.as_bytes();
  let mut index = 0;
  while index < bytes.len() {
    if bytes[index] == b'%' && index + 2 < bytes.len() {
      let hex = |byte: u8| -> Option<u8> {
        match byte {
          b'0'..=b'9' => Some(byte - b'0'),
          b'a'..=b'f' => Some(byte - b'a' + 10),
          b'A'..=b'F' => Some(byte - b'A' + 10),
          _ => None,
        }
      };
      if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
        decoded.push(high * 16 + low);
        index += 3;
        continue;
      }
    }
    decoded.push(bytes[index]);
    index += 1;
  }
  String::from_utf8_lossy(&decoded).replace('/', "\\")
}

fn normalize_asset_setting(value: Option<&Value>) -> Value {
  value
    .and_then(Value::as_str)
    .filter(|path| !path.trim().is_empty())
    .map(|path| Value::String(local_asset_path(path)))
    .unwrap_or(Value::Null)
}

fn sanitize_settings(input: Value) -> Value {
  let mut base = default_settings();
  let Some(update) = input.as_object() else { return base };
  let Some(target) = base.as_object_mut() else { return base };
  for (key, value) in update {
    target.insert(key.clone(), value.clone());
  }
  for (key, fallback, min, max) in [
    ("scale", 0.72, 0.15, 1.4),
    ("squashStrength", 45.0, 0.0, 100.0),
    ("speechOpacity", 0.93, 0.35, 1.0),
    ("peekVisiblePixels", 72.0, 24.0, 180.0),
    ("peekTriggerDistance", 48.0, 8.0, 240.0),
    ("proximityReactionDistance", 180.0, 60.0, 480.0),
    ("proximityReactionAmplitude", 100.0, 0.0, 500.0),
    ("edgeSnapDistance", 24.0, 0.0, 160.0),
    ("idleDelaySeconds", 120.0, 30.0, 1800.0),
    ("sleepDelaySeconds", 600.0, 60.0, 3600.0),
    ("focusDurationMinutes", 25.0, 5.0, 180.0),
    ("breakDurationMinutes", 5.0, 1.0, 60.0),
    ("speechIntervalMinutes", 8.0, 1.0, 120.0),
    ("followMouseIntervalMs", 16.0, 1.0, 100.0),
    ("wanderMinDelaySeconds", 120.0, 30.0, 3600.0),
    ("wanderMaxDelaySeconds", 360.0, 60.0, 7200.0),
    ("wanderDistancePx", 190.0, 40.0, 500.0),
    ("wanderContinuousDurationSeconds", 10.0, 0.0, 60.0),
    ("wanderMoveDurationSeconds", 1.0, 1.0, 30.0),
    ("wanderPauseSeconds", 0.0, 0.0, 10.0),
    ("speechWidth", 300.0, 40.0, 414.0),
    ("speechHeight", 150.0, 28.0, 594.0),
    ("speechTextX", 0.0, -80.0, 160.0),
    ("speechTextY", 0.0, -50.0, 200.0),
    ("toolkitPort", 2975.0, 1.0, 65535.0),
    ("pressSquashCount", 1.0, 1.0, 20.0),
    ("pressWobbleCount", 1.0, 1.0, 20.0),
    ("pressSquashSpeed", 1.0, 0.1, 5.0),
    ("pressWobbleSpeed", 1.0, 0.1, 5.0),
    ("pressComboSpeed", 1.0, 0.1, 5.0),
  ] {
    target.insert(key.into(), finite_number(update.get(key), fallback, min, max));
  }
  if target.get("wanderMaxDelaySeconds").and_then(Value::as_f64).unwrap_or(360.0)
    < target.get("wanderMinDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0) {
    let min = target.get("wanderMinDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0);
    target["wanderMaxDelaySeconds"] = Value::from(min);
  }
  if !matches!(target.get("pressEffectMode").and_then(Value::as_str), Some("squash") | Some("wobble") | Some("combo")) {
    target["pressEffectMode"] = Value::String("squash".into());
  }
  if !matches!(target.get("avatarImportMode").and_then(Value::as_str), Some("transparent") | Some("direct")) {
    target["avatarImportMode"] = Value::String("transparent".into());
  }
  if !matches!(target.get("proximityReactionMode").and_then(Value::as_str), Some("look") | Some("avoid") | Some("move")) {
    target["proximityReactionMode"] = Value::String("look".into());
  }
  if !matches!(target.get("speechTextColor").and_then(Value::as_str), Some(value) if value.starts_with('#') && value.len() == 7 && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())) {
    target["speechTextColor"] = Value::String("#ffffff".into());
  }
  if !matches!(target.get("wanderMode").and_then(Value::as_str), Some("quiet") | Some("occasional") | Some("active") | Some("custom") | Some("custom1") | Some("custom2") | Some("custom3")) {
    target["wanderMode"] = Value::String("occasional".into());
  }
  if !matches!(target.get("wanderEdgeMode").and_then(Value::as_str), Some("free") | Some("stay-on-edge")) {
    target["wanderEdgeMode"] = Value::String("free".into());
  }
  for key in [
    "petSizeLocked", "pressSquashEnabled", "pressSquashHold", "pressWobbleEnabled",
    "pressRandomEnabled", "pressRandomCountEnabled", "speechFollowPet", "bottomPinned",
    "followMouse", "clickThrough", "settingsButtonHidden", "mirrorOnMove", "autoPeekEnabled",
    "proximityReactionEnabled", "edgeSnapEnabled", "dragReturnToEdgeEnabled", "idleStateEnabled",
    "idleSnapEnabled", "idleWakeOnInput", "focusTimerEnabled", "focusNotifyWindows", "wanderEnabled",
    "speechEnabled", "speechAlwaysVisible", "speechPositionLocked", "speechSizeLocked", "recycleDropEnabled", "recycleDropSkipConfirmation", "launchAtLogin", "toolkitEnabled",
  ] {
    if !target.get(key).map(Value::is_boolean).unwrap_or(false) {
      let fallback = default_settings().get(key).cloned().unwrap_or(Value::Bool(false));
      target.insert(key.into(), fallback);
    }
  }
  if !target.get("customLines").map(Value::is_array).unwrap_or(false) { target.insert("customLines".into(), Value::Array(Vec::new())); }
  if !target.get("pressSquashLines").map(Value::is_array).unwrap_or(false) { target.insert("pressSquashLines".into(), Value::Array(Vec::new())); }
  for key in ["x", "y", "speechX", "speechY", "settingsWindowX", "settingsWindowY"] {
    let value = target.get(key).and_then(Value::as_f64).filter(|value| value.is_finite() && value.abs() <= 100_000.0).map(|value| Value::from(value.round() as i64)).unwrap_or(Value::Null);
    target.insert(key.into(), value);
  }
  for key in ["avatarPath", "speechFontPath", "speechBackgroundImage"] {
    let value = normalize_asset_setting(target.get(key));
    target.insert(key.into(), value);
  }
  for (key, fallback, min, max) in [("settingsWindowWidth", 620.0, 500.0, 1400.0), ("settingsWindowHeight", 760.0, 560.0, 1200.0)] {
    let value = target.get(key).and_then(Value::as_f64).unwrap_or(fallback).clamp(min, max).round();
    target.insert(key.into(), Value::from(value));
  }
  let focus = target.get("focusSession").and_then(Value::as_object);
  let focus_state = focus.and_then(|value| value.get("state")).and_then(Value::as_str).filter(|value| matches!(*value, "idle" | "focusing" | "paused" | "decision" | "breaking")).unwrap_or("idle");
  let remaining = focus.and_then(|value| value.get("remainingSeconds")).and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 10_800.0).round() as i64;
  let end_at = focus.and_then(|value| value.get("endAt")).and_then(Value::as_f64).filter(|value| value.is_finite() && *value > 0.0).map(|value| {
    let rounded = value.round() as i64;
    if rounded < 100_000_000_000 { rounded.saturating_mul(1000) } else { rounded }
  });
  let normalized_focus = match focus_state {
    "focusing" | "breaking" if end_at.is_some() => serde_json::json!({ "state": focus_state, "endAt": end_at, "remainingSeconds": remaining }),
    "paused" => serde_json::json!({ "state": "paused", "endAt": null, "remainingSeconds": remaining }),
    "decision" => serde_json::json!({ "state": "decision", "endAt": null, "remainingSeconds": 0 }),
    _ => serde_json::json!({ "state": "idle", "endAt": null, "remainingSeconds": 0 }),
  };
  target.insert("focusSession".into(), normalized_focus);
  if let Some(profiles) = target.get_mut("wanderCustomProfiles").and_then(Value::as_object_mut) {
    for id in ["custom1", "custom2", "custom3"] {
      let profile = profiles.entry(id.to_string()).or_insert_with(|| serde_json::json!({}));
      if let Some(object) = profile.as_object_mut() {
        let min = object.get("minDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0).clamp(30.0, 3600.0).round();
        object.insert("minDelaySeconds".into(), Value::from(min));
        let max = object.get("maxDelaySeconds").and_then(Value::as_f64).unwrap_or(360.0).clamp(min, 7200.0).round();
        object.insert("maxDelaySeconds".into(), Value::from(max));
        let distance = object.get("distancePx").and_then(Value::as_f64).unwrap_or(190.0).clamp(40.0, 500.0).round();
        object.insert("distancePx".into(), Value::from(distance));
        if !matches!(object.get("edgeMode").and_then(Value::as_str), Some("free") | Some("stay-on-edge")) { object.insert("edgeMode".into(), Value::String("free".into())); }
        if !object.get("continuousEnabled").map(Value::is_boolean).unwrap_or(false) { object.insert("continuousEnabled".into(), Value::Bool(false)); }
        let duration = object.get("continuousDurationSeconds").and_then(Value::as_f64).unwrap_or(10.0).round();
        let duration = if [0.0, 5.0, 10.0, 30.0, 60.0].contains(&duration) { duration } else { 10.0 };
        object.insert("continuousDurationSeconds".into(), Value::from(duration));
        let move_duration = object.get("moveDurationSeconds").and_then(Value::as_f64).unwrap_or(1.0).clamp(1.0, 30.0).round();
        object.insert("moveDurationSeconds".into(), Value::from(move_duration));
        let pause = object.get("pauseSeconds").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 10.0).round();
        object.insert("pauseSeconds".into(), Value::from(pause));
      }
    }
  }
  base
}

fn normalize_runtime_settings(mut settings: Value) -> Value {
  if settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false) {
    settings["clickThrough"] = Value::Bool(false);
    settings["bottomPinned"] = Value::Bool(false);
  }
  settings
}

fn load_settings(app: &AppHandle) -> Value {
  let Some(path) = settings_path(app) else { return default_settings() };
  let read_json = |candidate: &std::path::Path| {
    fs::read_to_string(candidate)
      .ok()
      .and_then(|text| serde_json::from_str::<Value>(&text).ok())
  };
  read_json(&path)
    .or_else(|| read_json(&path.with_extension("json.bak")))
    .map(sanitize_settings)
    .map(normalize_runtime_settings)
    .unwrap_or_else(default_settings)
}

fn save_settings(app: &AppHandle, settings: &Value) -> Result<(), String> {
  let Some(path) = settings_path(app) else { return Err("无法确定设置目录".into()) };
  let parent = path.parent().ok_or_else(|| "无法确定设置目录".to_string())?;
  fs::create_dir_all(parent).map_err(|error| error.to_string())?;
  let temp = path.with_extension("json.tmp");
  let backup = path.with_extension("json.bak");
  let text = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
  fs::write(&temp, text).map_err(|error| error.to_string())?;
  if path.exists() {
    fs::copy(&path, &backup).map_err(|error| error.to_string())?;
    fs::remove_file(&path).map_err(|error| error.to_string())?;
  }
  fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn emit_settings(app: &AppHandle, settings: &Value) {
  let _ = app.emit("settings:changed", settings.clone());
}

fn publish_initial_settings(state: &AppState) {
  state.settings_ready.store(true, Ordering::Release);
}

#[cfg(target_os = "windows")]
fn sync_launch_at_login(enabled: bool) -> Result<(), String> {
  use std::{os::windows::process::CommandExt, process::Command};
  const CREATE_NO_WINDOW: u32 = 0x08000000;
  let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
  if enabled {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let value = format!(r#""{}" --autostart"#, exe.display());
    Command::new("reg.exe")
      .creation_flags(CREATE_NO_WINDOW)
      .args(["ADD", key, "/v", "TBJiPet", "/t", "REG_SZ", "/d", &value, "/f"])
      .status()
      .map_err(|error| error.to_string())
      .and_then(|status| if status.success() { Ok(()) } else { Err("无法写入开机启动项".into()) })
  } else {
    let status = Command::new("reg.exe")
      .creation_flags(CREATE_NO_WINDOW)
      .args(["DELETE", key, "/v", "TBJiPet", "/f"])
      .status()
      .map_err(|error| error.to_string())?;
    if status.success() || status.code() == Some(1) { Ok(()) } else { Err("无法删除开机启动项".into()) }
  }
}

#[cfg(not(target_os = "windows"))]
fn sync_launch_at_login(_enabled: bool) -> Result<(), String> { Ok(()) }

fn cursor_screen_position(window: &tauri::WebviewWindow<tauri::Wry>) -> Option<(f64, f64)> {
  #[cfg(target_os = "windows")]
  {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos;
    let mut point = POINT::default();
    if unsafe { GetPhysicalCursorPos(&mut point) }.is_ok() {
      return Some((point.x as f64, point.y as f64));
    }
  }
  window.cursor_position().ok().map(|point| {
    if let Ok(origin) = window.outer_position() { (point.x + origin.x as f64, point.y + origin.y as f64) } else { (point.x, point.y) }
  })
}

fn idle_seconds() -> u64 {
  #[cfg(target_os = "windows")]
  {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    unsafe {
      let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
      if GetLastInputInfo(&mut info).as_bool() {
        return (GetTickCount64().saturating_sub(info.dwTime as u64)) / 1000;
      }
    }
  }
  0
}

fn reset_idle_state(app: &AppHandle, state: &AppState) {
  let Some(window) = app.get_webview_window("main") else { return };
  let restore = {
    let mut idle = match state.idle.lock() { Ok(value) => value, Err(_) => return };
    let restore = idle.get("snapRestore").cloned().filter(|value| !value.is_null());
    let was_awake = idle.get("state").and_then(Value::as_str) == Some("awake");
    *idle = serde_json::json!({"state":"awake", "snapApplied":false, "snapRestore":null});
    if !was_awake { let _ = app.emit("pet:idle-state", serde_json::json!({"state":"awake"})); }
    restore
  };
  if let Some(bounds) = restore {
    let follow = state.settings.lock().ok().and_then(|value| value.get("followMouse").and_then(Value::as_bool)).unwrap_or(false);
    if !follow {
      if let (Some(x), Some(y)) = (bounds.get("x").and_then(Value::as_i64), bounds.get("y").and_then(Value::as_i64)) {
        let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x as i32, y as i32)));
      }
      if let (Some(width), Some(height)) = (bounds.get("width").and_then(Value::as_u64), bounds.get("height").and_then(Value::as_u64)) {
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width as u32, height as u32)));
      }
      if let Ok(mut settings) = state.settings.lock() {
        if let (Ok(position),) = (window.outer_position(),) {
          settings["x"] = Value::from(position.x);
          settings["y"] = Value::from(position.y);
        }
        settings["bottomPinned"] = Value::Bool(false);
        schedule_save(app, state);
      }
      let _ = position_speech(app, state);
    }
  }
}

fn apply_idle_snap(app: &AppHandle, state: &AppState) {
  let Some(window) = app.get_webview_window("main") else { return };
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  if !settings.get("idleSnapEnabled").and_then(Value::as_bool).unwrap_or(false)
    || settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    || settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false)
    || !window.is_visible().unwrap_or(false) { return; }
  let mut idle = match state.idle.lock() { Ok(value) => value, Err(_) => return };
  if idle.get("snapApplied").and_then(Value::as_bool).unwrap_or(false) { return; }
  let position = match window.outer_position() { Ok(value) => value, Err(_) => return };
  let size = match window.outer_size() { Ok(value) => value, Err(_) => return };
  let monitor = match window.current_monitor() { Ok(Some(value)) => value, _ => return };
  let area = monitor.work_area();
  let work = (area.position.x, area.position.y, area.size.width, area.size.height);
  let edge = nearest_edge(position.x, position.y, size.width, size.height, work);
  let (x, y) = match edge.as_str() {
    "left" => (work.0, position.y.clamp(work.1, work.1 + work.3 as i32 - size.height as i32)),
    "right" => (work.0 + work.2 as i32 - size.width as i32, position.y.clamp(work.1, work.1 + work.3 as i32 - size.height as i32)),
    "top" => (position.x.clamp(work.0, work.0 + work.2 as i32 - size.width as i32), work.1),
    _ => (position.x.clamp(work.0, work.0 + work.2 as i32 - size.width as i32), work.1 + work.3 as i32 - size.height as i32),
  };
  *idle = serde_json::json!({"state":"sleeping", "snapApplied":true, "snapRestore":{"x":position.x,"y":position.y,"width":size.width,"height":size.height}});
  drop(idle);
  let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y)));
  if let Ok(mut current) = state.settings.lock() {
    current["x"] = Value::from(x);
    current["y"] = Value::from(y);
    current["bottomPinned"] = Value::Bool(false);
    schedule_save(app, state);
  }
  let _ = position_speech(app, state);
}

fn interaction_tick(app: &AppHandle) {
  let Some(window) = app.get_webview_window("main") else { return };
  let state = app.state::<AppState>();
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  let position = match window.outer_position() { Ok(value) => value, Err(_) => return };
  let size = match window.outer_size() { Ok(value) => value, Err(_) => return };
  let (cursor_x, cursor_y) = match cursor_screen_position(&window) { Some(value) => value, None => return };
  let radius = settings.get("proximityReactionDistance").and_then(Value::as_f64).unwrap_or(180.0);
  let enabled = settings.get("proximityReactionEnabled").and_then(Value::as_bool).unwrap_or(true)
    && !settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    && !settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false);
  let left = position.x as f64;
  let top = position.y as f64;
  let right = left + size.width as f64;
  let bottom = top + size.height as f64;
  let dx = (left - cursor_x).max(0.0).max(cursor_x - right);
  let dy = (top - cursor_y).max(0.0).max(cursor_y - bottom);
  let distance = (dx * dx + dy * dy).sqrt();
  let near = enabled && distance <= radius;
  let direction = if near { if cursor_x < left + size.width as f64 / 2.0 { -1 } else { 1 } } else { 0 };
  let intensity = if near { (1.0 - distance / radius).clamp(0.0, 1.0) } else { 0.0 };
  let proximity_change = state.proximity.lock().ok().and_then(|mut previous| {
    let old_near = previous.get("near").and_then(Value::as_bool).unwrap_or(false);
    let old_direction = previous.get("direction").and_then(Value::as_i64).unwrap_or(0);
    let old_intensity = previous.get("intensity").and_then(Value::as_f64).unwrap_or(0.0);
    if old_near == near && old_direction == direction && (old_intensity - intensity).abs() < 0.08 {
      return None;
    }
    let payload = serde_json::json!({"near": near, "direction": direction, "intensity": intensity});
    *previous = payload.clone();
    Some(payload)
  });
  if let Some(payload) = proximity_change {
    let _ = app.emit("pet:proximity", payload);
  }
  if !settings.get("idleStateEnabled").and_then(Value::as_bool).unwrap_or(false) || !window.is_visible().unwrap_or(false) {
    reset_idle_state(app, &state);
    return;
  }
  let seconds = idle_seconds();
  let idle_limit = settings.get("idleDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0) as u64;
  let sleep_limit = settings.get("sleepDelaySeconds").and_then(Value::as_f64).unwrap_or(600.0).max(idle_limit as f64) as u64;
  let derived = if seconds >= sleep_limit { "sleeping" } else if seconds >= idle_limit { "idle" } else { "awake" };
  let wake_on_input = settings.get("idleWakeOnInput").and_then(Value::as_bool).unwrap_or(true);
  let current = state.idle.lock().ok().and_then(|value| value.get("state").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| "awake".into());
  let next = if derived == "awake" && !wake_on_input && current != "awake" { current.as_str() } else { derived };
  if next == "awake" {
    if current != "awake" { reset_idle_state(app, &state); }
    return;
  }
  if current != next {
    if let Ok(mut wander) = state.wander.lock() { wander["nextAt"] = Value::from(now_seconds() + 3600); }
    if let Ok(mut idle) = state.idle.lock() {
      let snap_restore = idle.get("snapRestore").cloned().unwrap_or(Value::Null);
      let snap_applied = idle.get("snapApplied").and_then(Value::as_bool).unwrap_or(false);
      *idle = serde_json::json!({"state": next, "snapApplied": snap_applied, "snapRestore": snap_restore});
      let _ = app.emit("pet:idle-state", serde_json::json!({"state": next}));
    }
  }
  if next == "sleeping" { apply_idle_snap(app, &state); }
}

fn edge_hide_bounds_intersect(bounds: PxRect, work: PxRect) -> bool {
  let left = i64::from(bounds.x);
  let top = i64::from(bounds.y);
  let right = left + i64::from(bounds.width);
  let bottom = top + i64::from(bounds.height);
  let work_left = i64::from(work.x);
  let work_top = i64::from(work.y);
  let work_right = work_left + i64::from(work.width);
  let work_bottom = work_top + i64::from(work.height);
  left < work_right && right > work_left && top < work_bottom && bottom > work_top
}

fn edge_hide_edge_for_bounds(bounds: PxRect, work: PxRect) -> Option<EdgeHideEdge> {
  if !edge_hide_bounds_intersect(bounds, work) { return None; }
  let left = i64::from(bounds.x);
  let top = i64::from(bounds.y);
  let right = left + i64::from(bounds.width);
  let bottom = top + i64::from(bounds.height);
  let work_left = i64::from(work.x);
  let work_top = i64::from(work.y);
  let work_right = work_left + i64::from(work.width);
  let work_bottom = work_top + i64::from(work.height);
  let tolerance = i64::from(EDGE_HIDE_TOLERANCE);
  let candidates = [
    (EdgeHideEdge::Left, left - work_left, left <= work_left + tolerance),
    (EdgeHideEdge::Right, right - work_right, right >= work_right - tolerance),
    (EdgeHideEdge::Top, top - work_top, top <= work_top + tolerance),
    (EdgeHideEdge::Bottom, bottom - work_bottom, bottom >= work_bottom - tolerance),
  ];
  candidates.into_iter()
    .filter(|(_, _, reaches_edge)| *reaches_edge)
    .min_by_key(|(_, gap, _)| gap.abs())
    .map(|(edge, _, _)| edge)
}

fn edge_hide_normalize_restore(bounds: PxRect, work: PxRect, edge: EdgeHideEdge) -> PxRect {
  let right = i64::from(work.x) + i64::from(work.width);
  let bottom = i64::from(work.y) + i64::from(work.height);
  let max_x = (right - i64::from(bounds.width)).max(i64::from(work.x));
  let max_y = (bottom - i64::from(bounds.height)).max(i64::from(work.y));
  let mut restore = bounds;
  restore.x = i64::from(bounds.x).clamp(i64::from(work.x), max_x) as i32;
  restore.y = i64::from(bounds.y).clamp(i64::from(work.y), max_y) as i32;
  match edge {
    EdgeHideEdge::Left => restore.x = work.x,
    EdgeHideEdge::Right => restore.x = max_x as i32,
    EdgeHideEdge::Top => restore.y = work.y,
    EdgeHideEdge::Bottom => restore.y = max_y as i32,
  }
  restore
}

fn edge_hide_hidden_bounds(restore: PxRect, work: PxRect, edge: EdgeHideEdge, visible: i32) -> PxRect {
  let right = work.x + work.width as i32;
  let bottom = work.y + work.height as i32;
  let mut hidden = restore;
  match edge {
    EdgeHideEdge::Left => hidden.x = work.x - restore.width as i32 + visible.min(restore.width as i32),
    EdgeHideEdge::Right => hidden.x = right - visible.min(restore.width as i32),
    EdgeHideEdge::Top => hidden.y = work.y - restore.height as i32 + visible.min(restore.height as i32),
    EdgeHideEdge::Bottom => hidden.y = bottom - visible.min(restore.height as i32),
  }
  hidden
}

fn edge_hide_wake(cursor: (f64, f64), work: PxRect, edge: EdgeHideEdge, trigger: i32) -> bool {
  match edge {
    EdgeHideEdge::Left => cursor.0 <= (work.x + trigger) as f64,
    EdgeHideEdge::Right => cursor.0 >= (work.x + work.width as i32 - trigger) as f64,
    EdgeHideEdge::Top => cursor.1 <= (work.y + trigger) as f64,
    EdgeHideEdge::Bottom => cursor.1 >= (work.y + work.height as i32 - trigger) as f64,
  }
}

fn edge_hide_rect(window: &tauri::WebviewWindow<tauri::Wry>) -> Result<PxRect, String> {
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let size = window.outer_size().map_err(|error| error.to_string())?;
  Ok(PxRect { x: position.x, y: position.y, width: size.width, height: size.height })
}

fn edge_hide_work_area(window: &tauri::WebviewWindow<tauri::Wry>) -> Result<PxRect, String> {
  let monitor = window.current_monitor().map_err(|error| error.to_string())?
    .ok_or_else(|| "无法确定桌宠所在显示器".to_string())?;
  let area = monitor.work_area();
  Ok(PxRect { x: area.position.x, y: area.position.y, width: area.size.width, height: area.size.height })
}

fn edge_hide_move_verified(window: &tauri::WebviewWindow<tauri::Wry>, target: PxRect) -> Result<(), String> {
  window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(target.x, target.y)))
    .map_err(|error| error.to_string())?;
  let actual = edge_hide_rect(window)?;
  if (actual.x - target.x).abs() > EDGE_HIDE_MOVE_VERIFY_TOLERANCE
    || (actual.y - target.y).abs() > EDGE_HIDE_MOVE_VERIFY_TOLERANCE {
    return Err(format!("窗口位置未确认：请求 ({}, {})，实际 ({}, {})", target.x, target.y, actual.x, actual.y));
  }
  Ok(())
}

fn effective_click_through(settings: &Value, full_overlay: bool) -> bool {
  settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false)
    && !settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    && !full_overlay
}

fn edge_hide_restore(app: &AppHandle, state: &AppState, suppress: Duration) -> bool {
  let Some(window) = app.get_webview_window("main") else { return false };
  let session = state.edge_hide.lock().ok().and_then(|hide| hide.session);
  let Some(session) = session else {
    if let Ok(mut controller) = state.edge_hide.lock() { controller.suppress(suppress); }
    return true;
  };
  if edge_hide_move_verified(&window, session.restore).is_err() { return false; }
  let settings = state.settings.lock().ok().map(|value| value.clone()).unwrap_or_else(default_settings);
  let full_overlay = state.overlay_shape.lock().ok().and_then(|value| value.as_str().map(|shape| shape == "full")).unwrap_or(false);
  let _ = window.set_ignore_cursor_events(effective_click_through(&settings, full_overlay));
  if let Ok(mut controller) = state.edge_hide.lock() { controller.finish_restore(suppress); }
  if let Ok(mut current) = state.settings.lock() {
    current["x"] = Value::from(session.restore.x);
    current["y"] = Value::from(session.restore.y);
  }
  let _ = position_speech(app, state);
  true
}

fn edge_hide_enter(app: &AppHandle, state: &AppState, edge: EdgeHideEdge, restore: PxRect, work: PxRect, visible: i32) -> bool {
  let Some(window) = app.get_webview_window("main") else { return false };
  let restore = edge_hide_normalize_restore(restore, work, edge);
  let hidden = edge_hide_hidden_bounds(restore, work, edge, visible);
  if edge_hide_move_verified(&window, hidden).is_err() { return false; }
  if window.set_ignore_cursor_events(false).is_err() {
    let _ = edge_hide_move_verified(&window, restore);
    return false;
  }
  if let Ok(mut controller) = state.edge_hide.lock() {
    controller.enter(HiddenSession { edge, restore, hidden, work_area: work });
  }
  true
}

fn edge_hide_tick(app: &AppHandle) {
  let Some(window) = app.get_webview_window("main") else { return };
  let state = app.state::<AppState>();
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  let speech_visible = app.get_webview_window("speech").and_then(|window| window.is_visible().ok()).unwrap_or(false);
  let blocked = !settings.get("autoPeekEnabled").and_then(Value::as_bool).unwrap_or(false)
    || settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    || settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false)
    || speech_visible
    || state.drag_active.lock().ok().map(|value| *value).unwrap_or(false)
    || state.overlay_shape.lock().ok().and_then(|value| value.as_str().map(|v| v == "full")).unwrap_or(false);
  if blocked { let _ = edge_hide_restore(app, &state, EDGE_HIDE_SETTLE); return; }
  let cursor = match cursor_screen_position(&window) { Some(value) => value, None => return };
  let trigger = settings.get("peekTriggerDistance").and_then(Value::as_f64).unwrap_or(48.0).round().max(1.0) as i32;
  let session = state.edge_hide.lock().ok().and_then(|controller| controller.session);
  if let Some(session) = session {
    let current = edge_hide_rect(&window).ok();
    let still_hidden = current.map(|bounds| {
      (bounds.x - session.hidden.x).abs() <= EDGE_HIDE_MOVE_VERIFY_TOLERANCE
        && (bounds.y - session.hidden.y).abs() <= EDGE_HIDE_MOVE_VERIFY_TOLERANCE
    }).unwrap_or(false);
    if !still_hidden {
      if let Ok(mut controller) = state.edge_hide.lock() { controller.disarm(EDGE_HIDE_SETTLE); }
      return;
    }
    if edge_hide_wake(cursor, session.work_area, session.edge, trigger) { let _ = edge_hide_restore(app, &state, EDGE_HIDE_SETTLE); }
    return;
  }
  if state.edge_hide.lock().ok().map(|controller| Instant::now() < controller.suppress_until).unwrap_or(true) { return; }
  let bounds = match edge_hide_rect(&window) { Ok(bounds) => bounds, Err(_) => return };
  let work = match edge_hide_work_area(&window) { Ok(work) => work, Err(_) => return };
  let Some(edge) = edge_hide_edge_for_bounds(bounds, work) else { return };
  if edge_hide_wake(cursor, work, edge, trigger) { return; }
  let visible = settings.get("peekVisiblePixels").and_then(Value::as_f64).unwrap_or(72.0).round().max(1.0) as i32;
  let _ = edge_hide_enter(app, &state, edge, bounds, work, visible);
}

fn clear_peek_state(app: &AppHandle, state: &AppState) { let _ = edge_hide_restore(app, state, EDGE_HIDE_SETTLE); }

fn schedule_save(app: &AppHandle, state: &AppState) {
  let revision = state.settings_revision.fetch_add(1, Ordering::SeqCst) + 1;
  let app = app.clone();
  thread::spawn(move || {
    thread::sleep(Duration::from_millis(350));
    let state = app.state::<AppState>();
    if state.settings_revision.load(Ordering::SeqCst) != revision { return; }
    let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
    let _ = save_settings(&app, &settings);
  });
}

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> Value {
  state.settings.lock().map(|value| value.clone()).unwrap_or_else(|_| default_settings())
}

#[tauri::command]
fn settings_initial_ready(state: State<'_, AppState>) -> bool {
  state.settings_ready.load(Ordering::Acquire)
}

#[tauri::command]
fn settings_update(app: AppHandle, state: State<'_, AppState>, patch: Value) -> Result<Value, String> {
  let current = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let mut merged = match (current.as_object(), patch.as_object()) {
    (Some(base), Some(update)) => {
      let mut object = Map::new();
      object.extend(base.clone());
      object.extend(update.clone());
      Value::Object(object)
    }
    _ => current.clone(),
  };
  merged = normalize_runtime_settings(sanitize_settings(merged));
  if merged == current { return Ok(current); }
  let avatar_mode_changed = current.get("avatarImportMode") != merged.get("avatarImportMode");
  if avatar_mode_changed && merged.get("avatarImportMode").and_then(Value::as_str) == Some("transparent") {
    if let Some(source) = current.get("avatarPath").and_then(Value::as_str).map(local_asset_path) {
      let source = std::path::PathBuf::from(source);
      if source.is_file() {
        let app_data = app.path().app_data_dir().map_err(|error| error.to_string())?;
        let destination = app_data.join("avatar.png");
        if source != destination {
          import_avatar(&source, &destination)?;
          merged["avatarPath"] = Value::String(destination.to_string_lossy().into_owned());
        }
      }
    }
  }
  let previous_scale = current.get("scale").and_then(Value::as_f64).unwrap_or(0.72);
  if current.get("petSizeLocked").and_then(Value::as_bool).unwrap_or(false) {
    merged["scale"] = Value::from(previous_scale);
  }
  let launch_changed = current.get("launchAtLogin") != merged.get("launchAtLogin");
  let scale_changed = (merged.get("scale").and_then(Value::as_f64).unwrap_or(previous_scale) - previous_scale).abs() > f64::EPSILON;
  let bottom_pin_changed = merged.get("bottomPinned").and_then(Value::as_bool).unwrap_or(false)
    && current.get("bottomPinned").and_then(Value::as_bool) != Some(true);
  let speech_follow_changed = current.get("speechFollowPet") != merged.get("speechFollowPet");
  let speech_size_changed = current.get("speechWidth") != merged.get("speechWidth") || current.get("speechHeight") != merged.get("speechHeight");
  let wander_changed = [
    "wanderEnabled", "wanderMode", "wanderMinDelaySeconds", "wanderMaxDelaySeconds", "wanderDistancePx",
    "wanderEdgeMode", "wanderContinuousEnabled", "wanderContinuousDurationSeconds", "wanderMoveDurationSeconds",
    "wanderPauseSeconds", "wanderCustomProfiles", "followMouse", "clickThrough",
  ].iter().any(|key| current.get(*key) != merged.get(*key));
  if wander_changed {
    state.wander_generation.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut wander) = state.wander.lock() { wander["nextAt"] = Value::from(if merged.get("wanderEnabled").and_then(Value::as_bool).unwrap_or(false) { now_seconds() + 3 } else { now_seconds() + 3600 }); }
  }
  let peek_settings_changed = current.get("autoPeekEnabled") != merged.get("autoPeekEnabled")
    || current.get("peekVisiblePixels") != merged.get("peekVisiblePixels")
    || current.get("peekTriggerDistance") != merged.get("peekTriggerDistance")
    || current.get("followMouse") != merged.get("followMouse")
    || current.get("clickThrough") != merged.get("clickThrough");
  let idle_settings_changed = current.get("idleStateEnabled") != merged.get("idleStateEnabled")
    || current.get("idleSnapEnabled") != merged.get("idleSnapEnabled")
    || current.get("idleWakeOnInput") != merged.get("idleWakeOnInput")
    || current.get("idleDelaySeconds") != merged.get("idleDelaySeconds")
    || current.get("sleepDelaySeconds") != merged.get("sleepDelaySeconds");
  if idle_settings_changed { reset_idle_state(&app, &state); }
  if speech_follow_changed {
    if merged.get("speechFollowPet").and_then(Value::as_bool).unwrap_or(true) {
      if let (Some(pet), Some(speech)) = (app.get_webview_window("main"), app.get_webview_window("speech")) {
        if let (Ok(p), Ok(s)) = (pet.outer_position(), speech.outer_position()) {
          if let Ok(mut offset) = state.speech_follow_offset.lock() { *offset = Some((s.x - p.x, s.y - p.y)); }
        }
      }
    } else if let Ok(mut offset) = state.speech_follow_offset.lock() { *offset = None; }
  }
  if let Some(window) = app.get_webview_window("main") {
    if scale_changed {
      let scale = merged.get("scale").and_then(Value::as_f64).unwrap_or(previous_scale);
      let width = (610.0 * scale).round().max(180.0) as u32;
      let height = (610.0 * scale).round().max(180.0) as u32;
      let monitor = window.current_monitor().map_err(|error| error.to_string())?
        .ok_or_else(|| "无法确定显示器".to_string())?;
      let area = monitor.work_area();
      let position = window.outer_position().map_err(|error| error.to_string())?;
      let x = position.x.clamp(area.position.x, (area.position.x + area.size.width as i32 - width as i32).max(area.position.x));
      let y = position.y.clamp(area.position.y, (area.position.y + area.size.height as i32 - height as i32).max(area.position.y));
      window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width, height))).map_err(|error| error.to_string())?;
      window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y))).map_err(|error| error.to_string())?;
      merged["x"] = Value::from(x);
      merged["y"] = Value::from(y);
    }
    if merged.get("bottomPinned").and_then(Value::as_bool).unwrap_or(false) && (bottom_pin_changed || scale_changed) {
      let (_, _, x, y) = main_window_geometry(&window, &merged)?;
      window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y))).map_err(|error| error.to_string())?;
      merged["x"] = Value::from(x);
      merged["y"] = Value::from(y);
    }
    let full_overlay = state.overlay_shape.lock().ok().and_then(|value| value.as_str().map(|shape| shape == "full")).unwrap_or(false);
    window.set_ignore_cursor_events(effective_click_through(&merged, full_overlay)).map_err(|error| error.to_string())?;
  }
  if speech_size_changed || speech_follow_changed {
    let _ = position_speech(&app, &state);
  }
  if launch_changed {
    let enabled = merged.get("launchAtLogin").and_then(Value::as_bool).unwrap_or(false);
    sync_launch_at_login(enabled)?;
  }
  {
    let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    *settings = merged.clone();
  }
  schedule_save(&app, &state);
  emit_settings(&app, &merged);
  if peek_settings_changed {
    edge_hide_restore(&app, &state, EDGE_HIDE_SETTLE);
  }
  refresh_tray_menu(&app);
  Ok(merged)
}

fn ensure_speech_window(app: &AppHandle) -> Result<tauri::WebviewWindow<tauri::Wry>, String> {
  if let Some(window) = app.get_webview_window("speech") {
    return Ok(window);
  }
  WebviewWindowBuilder::new(app, "speech", WebviewUrl::App("speech/index.html".into()))
    .title("TB 姬对话框")
    .inner_size(300.0, 150.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .build()
    .map_err(|error| error.to_string())
}

fn show_speech_window(window: &tauri::WebviewWindow<tauri::Wry>) -> Result<(), String> {
  window.show().map_err(|error| error.to_string())?;
  #[cfg(target_os = "windows")]
  {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_NOACTIVATE, SWP_SHOWWINDOW};
    if let Ok(hwnd) = window.hwnd() {
      unsafe { SetWindowPos(HWND(hwnd.0), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) }.map_err(|error| error.to_string())?;
    }
  }
  Ok(())
}

const TOOLKIT_FIELDS: [&str; 7] = ["cpuTemperatureC", "cpuPowerW", "gpuTemperatureC", "gpuPowerW", "fan1Rpm", "fan2Rpm", "performanceMode"];

fn toolkit_snapshot(connected: bool, disabled: bool, error: Value, source: Option<&Value>) -> Value {
  let mut snapshot = Map::new();
  snapshot.insert("connected".into(), Value::Bool(connected));
  snapshot.insert("disabled".into(), Value::Bool(disabled));
  snapshot.insert("error".into(), error);
  for field in TOOLKIT_FIELDS {
    snapshot.insert(field.into(), source.and_then(|value| value.get(field)).cloned().unwrap_or(Value::Null));
  }
  Value::Object(snapshot)
}

fn parse_toolkit_http_response(response: &[u8]) -> Result<Value, String> {
  let header_end = response.windows(4).position(|window| window == b"\r\n\r\n").ok_or_else(|| "HTTP 响应缺少头部结束标记".to_string())?;
  let headers = std::str::from_utf8(&response[..header_end]).map_err(|_| "HTTP 响应头不是 UTF-8 文本".to_string())?;
  let status_line = headers.split("\r\n").next().ok_or_else(|| "HTTP 响应缺少状态行".to_string())?;
  let status = status_line.split_ascii_whitespace().nth(1).ok_or_else(|| format!("HTTP 状态行无效：{status_line}"))?.parse::<u16>().map_err(|_| format!("HTTP 状态行无效：{status_line}"))?;
  if !(200..300).contains(&status) { return Err(format!("ThinkBookToolkit 返回 HTTP {status}")); }
  let source = serde_json::from_slice::<Value>(&response[header_end + 4..]).map_err(|error| format!("JSON 响应无效：{error}"))?;
  if !source.is_object() { return Err("ThinkBookToolkit 响应不是 JSON 对象".into()); }
  Ok(toolkit_snapshot(true, false, Value::Null, Some(&source)))
}

fn toolkit_status_value(port: u16, enabled: bool) -> Value {
  if !enabled { return toolkit_snapshot(false, true, Value::String("已禁用".into()), None); }
  let result = (|| -> Result<Value, String> {
    let address = ("127.0.0.1", port).to_socket_addrs().map_err(|error| error.to_string())?.next().ok_or_else(|| "无法解析本地地址".to_string())?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(700)).map_err(|error| error.to_string())?;
    stream.set_read_timeout(Some(Duration::from_millis(900))).map_err(|error| error.to_string())?;
    stream.set_write_timeout(Some(Duration::from_millis(500))).map_err(|error| error.to_string())?;
    let request = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).map_err(|error| error.to_string())?;
    parse_toolkit_http_response(&response)
  })();
  result.unwrap_or_else(|error| toolkit_snapshot(false, false, Value::String(format!("连接失败：{error}")), None))
}


fn wander_profile(settings: &Value) -> (f64, f64, f64, String, bool, f64, f64, f64) {
  let mode = settings.get("wanderMode").and_then(Value::as_str).unwrap_or("occasional");
  let preset = match mode {
    "quiet" => (300.0, 720.0, 110.0),
    "active" => (45.0, 150.0, 280.0),
    "custom" => (
      settings.get("wanderMinDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0),
      settings.get("wanderMaxDelaySeconds").and_then(Value::as_f64).unwrap_or(360.0),
      settings.get("wanderDistancePx").and_then(Value::as_f64).unwrap_or(190.0),
    ),
    _ => (120.0, 360.0, 190.0),
  };
  let custom = if mode == "custom1" || mode == "custom2" || mode == "custom3" { settings.get("wanderCustomProfiles").and_then(|v| v.get(mode)) } else { None };
  let get = |key: &str, fallback: f64| custom.and_then(|v| v.get(key)).and_then(Value::as_f64).unwrap_or(fallback);
  let min_delay = get("minDelaySeconds", if custom.is_some() { settings.get("wanderMinDelaySeconds").and_then(Value::as_f64).unwrap_or(120.0) } else { preset.0 }).clamp(30.0, 3600.0);
  let max_delay = get("maxDelaySeconds", if custom.is_some() { settings.get("wanderMaxDelaySeconds").and_then(Value::as_f64).unwrap_or(360.0) } else { preset.1 }).clamp(min_delay, 7200.0);
  let distance = get("distancePx", if custom.is_some() { settings.get("wanderDistancePx").and_then(Value::as_f64).unwrap_or(190.0) } else { preset.2 }).clamp(40.0, 500.0);
  let edge = custom.and_then(|v| v.get("edgeMode")).and_then(Value::as_str).unwrap_or_else(|| settings.get("wanderEdgeMode").and_then(Value::as_str).unwrap_or("free")).to_string();
  let continuous = custom.and_then(|v| v.get("continuousEnabled")).and_then(Value::as_bool).unwrap_or_else(|| settings.get("wanderContinuousEnabled").and_then(Value::as_bool).unwrap_or(false));
  let duration = get("continuousDurationSeconds", settings.get("wanderContinuousDurationSeconds").and_then(Value::as_f64).unwrap_or(10.0)).clamp(0.0, 60.0);
  let move_duration = get("moveDurationSeconds", settings.get("wanderMoveDurationSeconds").and_then(Value::as_f64).unwrap_or(1.0)).clamp(0.1, 30.0);
  let pause = get("pauseSeconds", settings.get("wanderPauseSeconds").and_then(Value::as_f64).unwrap_or(0.0)).clamp(0.0, 10.0);
  (min_delay, max_delay, distance, edge, continuous, duration, move_duration, pause)
}

fn follow_mouse_tick(app: &AppHandle) {
  let Some(window) = app.get_webview_window("main") else { return };
  let state = app.state::<AppState>();
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  if !settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    || !window.is_visible().unwrap_or(false) { return; }
  let Some((cursor_x, cursor_y)) = cursor_screen_position(&window) else { return };
  let position = match window.outer_position() { Ok(value) => value, Err(_) => return };
  let size = match window.outer_size() { Ok(value) => value, Err(_) => return };
  let monitor = match window.current_monitor() { Ok(Some(value)) => value, _ => return };
  let area = monitor.work_area();
  let max_x = (area.position.x + area.size.width as i32 - size.width as i32).max(area.position.x);
  let max_y = (area.position.y + area.size.height as i32 - size.height as i32).max(area.position.y);
  let target = (
    (cursor_x.round() as i32 - (size.width as f64 * 0.18).round() as i32).clamp(area.position.x, max_x),
    (cursor_y.round() as i32 - (size.height as f64 * 0.20).round() as i32).clamp(area.position.y, max_y),
  );
  let next = (
    position.x + ((target.0 - position.x) as f64 * 0.28).round() as i32,
    position.y + ((target.1 - position.y) as f64 * 0.28).round() as i32,
  );
  if next == (position.x, position.y) { return; }
  let direction = if target.0 < position.x { -1 } else if target.0 > position.x { 1 } else { 0 };
  let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(next.0, next.1)));
  if let Ok(mut current) = state.settings.lock() {
    current["x"] = Value::from(next.0);
    current["y"] = Value::from(next.1);
  }
  let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_millis() as u64).unwrap_or(0);
  let last_save = state.follow_save_at.load(Ordering::Relaxed);
  if now_ms.saturating_sub(last_save) >= 350 {
    state.follow_save_at.store(now_ms, Ordering::Relaxed);
    schedule_save(app, &state);
  }
  if let Ok(mut last) = state.follow_direction.lock() {
    if *last != direction {
      *last = direction;
      let _ = app.emit("pet:move-direction", serde_json::json!({"direction": direction}));
    }
  }
  let _ = position_speech(app, &state);
}

fn wander_tick(app: &AppHandle) {
  let Some(window) = app.get_webview_window("main") else { return };
  let state = app.state::<AppState>();
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  let idle_state = state.idle.lock().ok().and_then(|value| value.get("state").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| "awake".into());
  let blocked = !settings.get("wanderEnabled").and_then(Value::as_bool).unwrap_or(false)
    || !window.is_visible().unwrap_or(false)
    || settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false)
    || settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false)
    || idle_state != "awake"
    || state.drag_origin_edge.lock().ok().and_then(|value| value.clone()).is_some()
    || state.focus.lock().ok().and_then(|value| value.get("state").and_then(Value::as_str).map(|v| v == "decision")).unwrap_or(false)
    || state.overlay_shape.lock().ok().and_then(|value| value.as_str().map(|v| v == "full")).unwrap_or(false);
  if blocked { state.wander_generation.fetch_add(1, Ordering::SeqCst); return; }
  let now = now_seconds();
  let (min_delay, max_delay, distance, edge_mode, continuous, continuous_duration, move_duration, pause) = wander_profile(&settings);
  let generation = state.wander_generation.load(Ordering::SeqCst);
  let next_at = state.wander.lock().ok().and_then(|v| v.get("nextAt").and_then(Value::as_i64)).unwrap_or(0);
  if now < next_at { return; }
  let position = match window.outer_position() { Ok(value) => value, Err(_) => return };
  let size = match window.outer_size() { Ok(value) => value, Err(_) => return };
  let monitor = match window.current_monitor() { Ok(Some(value)) => value, _ => return };
  let work = monitor.work_area();
  let (ax, ay, aw, ah) = (work.position.x, work.position.y, work.size.width, work.size.height);
  let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|v| v.as_nanos() as u64).unwrap_or(1);
  let random = |salt: u64| ((seed.wrapping_mul(salt) % 10000) as f64) / 10000.0;
  let max_x = (ax + aw as i32 - size.width as i32).max(ax);
  let max_y = (ay + ah as i32 - size.height as i32).max(ay);
  let edge = if edge_mode == "stay-on-edge" { nearest_edge(position.x, position.y, size.width, size.height, (ax, ay, aw, ah)) } else { String::new() };
  let mut target = if edge_mode == "stay-on-edge" {
    match edge.as_str() {
      "left" => (ax, (position.y as f64 + (random(7) - 0.5) * distance * 2.0).round() as i32),
      "right" => (max_x, (position.y as f64 + (random(11) - 0.5) * distance * 2.0).round() as i32),
      "top" => ((position.x as f64 + (random(13) - 0.5) * distance * 2.0).round() as i32, ay),
      _ => ((position.x as f64 + (random(17) - 0.5) * distance * 2.0).round() as i32, max_y),
    }
  } else {
    ((position.x as f64 + (random(19) - 0.5) * distance * 2.0).round() as i32, (position.y as f64 + (random(23) - 0.5) * distance * 2.0).round() as i32)
  };
  target.0 = target.0.clamp(ax, max_x); target.1 = target.1.clamp(ay, max_y);
  if target == (position.x, position.y) { target = ((position.x + size.width as i32 / 2).clamp(ax, max_x), (position.y + size.height as i32 / 2).clamp(ay, max_y)); }
  if let Ok(mut wander) = state.wander.lock() { let delay = min_delay + (max_delay - min_delay) * random(29); wander["nextAt"] = Value::from(now + delay.round() as i64); }
  if let Ok(mut settings_now) = state.settings.lock() { settings_now["bottomPinned"] = Value::Bool(false); }
  let direction = if target.0 < position.x { -1 } else if target.0 > position.x { 1 } else { 0 };
  let _ = app.emit("pet:wander-state", serde_json::json!({"active": true, "direction": direction}));
  let _ = app.emit("pet:move-direction", serde_json::json!({"direction": direction}));
  let app_thread = app.clone();
  thread::spawn(move || {
    let started = std::time::Instant::now();
    let run_until = if continuous && continuous_duration > 0.0 {
      Some(Duration::from_secs_f64(continuous_duration))
    } else { None };
    let mut current = (position.x, position.y);
    let mut next_target = target;
    let mut salt = 31u64;
    loop {
      if app_thread.state::<AppState>().wander_generation.load(Ordering::SeqCst) != generation { return; }
      let segment_start = std::time::Instant::now();
      let duration = Duration::from_secs_f64(move_duration);
      loop {
        if app_thread.state::<AppState>().wander_generation.load(Ordering::SeqCst) != generation { return; }
        let ratio = (segment_start.elapsed().as_secs_f64() / duration.as_secs_f64()).min(1.0);
        let eased = 1.0 - (1.0 - ratio).powi(3);
        let x = current.0 as f64 + (next_target.0 - current.0) as f64 * eased;
        let y = current.1 as f64 + (next_target.1 - current.1) as f64 * eased;
        if let Some(window) = app_thread.get_webview_window("main") { let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32))); }
        let _ = position_speech(&app_thread, &app_thread.state::<AppState>());
        if ratio >= 1.0 { break; }
        thread::sleep(Duration::from_millis(30));
      }
      current = next_target;
      if !continuous || run_until.map(|limit| started.elapsed() >= limit).unwrap_or(false) { break; }
      if pause > 0.0 { thread::sleep(Duration::from_secs_f64(pause)); }
      let random = |value: u64| ((value.wrapping_mul(salt) % 10000) as f64) / 10000.0;
      next_target = if edge_mode == "stay-on-edge" {
        match nearest_edge(current.0, current.1, size.width, size.height, (ax, ay, aw, ah)).as_str() {
          "left" => (ax, (current.1 as f64 + (random(7) - 0.5) * distance * 2.0).round() as i32),
          "right" => (max_x, (current.1 as f64 + (random(11) - 0.5) * distance * 2.0).round() as i32),
          "top" => ((current.0 as f64 + (random(13) - 0.5) * distance * 2.0).round() as i32, ay),
          _ => ((current.0 as f64 + (random(17) - 0.5) * distance * 2.0).round() as i32, max_y),
        }
      } else {
        (
          (current.0 as f64 + (random(19) - 0.5) * distance * 2.0).round() as i32,
          (current.1 as f64 + (random(23) - 0.5) * distance * 2.0).round() as i32,
        )
      };
      salt = salt.wrapping_add(17);
      if let Some(window) = app_thread.get_webview_window("main") {
        if let (Ok(Some(monitor)), Ok(size)) = (window.current_monitor(), window.outer_size()) {
          let area = monitor.work_area();
          let max_x = (area.position.x + area.size.width as i32 - size.width as i32).max(area.position.x);
          let max_y = (area.position.y + area.size.height as i32 - size.height as i32).max(area.position.y);
          next_target.0 = next_target.0.clamp(area.position.x, max_x);
          next_target.1 = next_target.1.clamp(area.position.y, max_y);
        }
      }
    }
    if let Ok(mut settings) = app_thread.state::<AppState>().settings.lock() {
      settings["x"] = Value::from(current.0);
      settings["y"] = Value::from(current.1);
      schedule_save(&app_thread, &app_thread.state::<AppState>());
    }
    let _ = app_thread.emit("pet:wander-state", serde_json::json!({"active": false, "direction": direction}));
  });
}

fn toolkit_tick(app: &AppHandle) {
  let state = app.state::<AppState>();
  let settings = match state.settings.lock() { Ok(value) => value.clone(), Err(_) => return };
  let enabled = settings.get("toolkitEnabled").and_then(Value::as_bool).unwrap_or(true);
  let port = settings.get("toolkitPort").and_then(Value::as_f64).unwrap_or(2975.0).round().clamp(1.0, 65535.0) as u16;
  let _ = app.emit("toolkit:status", toolkit_status_value(port, enabled));
}

#[tauri::command]
fn toolkit_status(state: State<'_, AppState>) -> Value {
  let settings = state.settings.lock().map(|value| value.clone()).unwrap_or_else(|_| default_settings());
  let enabled = settings.get("toolkitEnabled").and_then(Value::as_bool).unwrap_or(true);
  let port = settings.get("toolkitPort").and_then(Value::as_f64).unwrap_or(2975.0).round().clamp(1.0, 65535.0) as u16;
  toolkit_status_value(port, enabled)
}

#[tauri::command]
fn avatar_url(state: State<'_, AppState>) -> String {
  state.settings.lock().ok()
    .and_then(|settings| settings.get("avatarPath").and_then(Value::as_str).map(|path| local_asset_path(path)))
    .filter(|path| std::path::Path::new(path).is_file())
    .unwrap_or_else(|| "../assets/tb-ji.png".to_string())
}

fn visible_settings_window(app: &AppHandle) -> Option<tauri::WebviewWindow<tauri::Wry>> {
  app.get_webview_window("settings").filter(|window| window.is_visible().unwrap_or(false))
}

fn remove_edge_connected_background(image: &mut image::RgbaImage) {
  const BACKGROUND_TOLERANCE: i32 = 42;
  let (width, height) = image.dimensions();
  if width == 0 || height == 0 { return; }

  let corner_samples = [
    image.get_pixel(0, 0).0,
    image.get_pixel(width - 1, 0).0,
    image.get_pixel(0, height - 1).0,
    image.get_pixel(width - 1, height - 1).0,
  ];
  let background = [
    corner_samples.iter().map(|pixel| pixel[0] as i32).sum::<i32>() / corner_samples.len() as i32,
    corner_samples.iter().map(|pixel| pixel[1] as i32).sum::<i32>() / corner_samples.len() as i32,
    corner_samples.iter().map(|pixel| pixel[2] as i32).sum::<i32>() / corner_samples.len() as i32,
  ];
  let is_background = |x: u32, y: u32, image: &image::RgbaImage| {
    let pixel = image.get_pixel(x, y).0;
    let distance_squared = (pixel[0] as i32 - background[0]).pow(2)
      + (pixel[1] as i32 - background[1]).pow(2)
      + (pixel[2] as i32 - background[2]).pow(2);
    distance_squared < BACKGROUND_TOLERANCE.pow(2)
  };
  let mut visited = vec![false; (width * height) as usize];
  let mut queue = VecDeque::new();
  let enqueue = |x: u32, y: u32, visited: &mut Vec<bool>, queue: &mut VecDeque<(u32, u32)>, image: &image::RgbaImage| {
    let index = (y * width + x) as usize;
    if !visited[index] && is_background(x, y, image) {
      visited[index] = true;
      queue.push_back((x, y));
    }
  };

  for x in 0..width {
    enqueue(x, 0, &mut visited, &mut queue, image);
    enqueue(x, height - 1, &mut visited, &mut queue, image);
  }
  for y in 1..height.saturating_sub(1) {
    enqueue(0, y, &mut visited, &mut queue, image);
    enqueue(width - 1, y, &mut visited, &mut queue, image);
  }
  while let Some((x, y)) = queue.pop_front() {
    image.get_pixel_mut(x, y).0[3] = 0;
    if x > 0 { enqueue(x - 1, y, &mut visited, &mut queue, image); }
    if x + 1 < width { enqueue(x + 1, y, &mut visited, &mut queue, image); }
    if y > 0 { enqueue(x, y - 1, &mut visited, &mut queue, image); }
    if y + 1 < height { enqueue(x, y + 1, &mut visited, &mut queue, image); }
  }
}

fn valid_avatar_dimensions(width: u32, height: u32) -> bool {
  const MIN_SIDE: u32 = 64;
  const MAX_SIDE: u32 = 8192;
  let shortest = width.min(height);
  let longest = width.max(height);
  shortest >= MIN_SIDE && longest <= MAX_SIDE && longest <= shortest.saturating_mul(4)
}

fn has_usable_avatar_transparency(image: &image::RgbaImage) -> bool {
  let transparent_pixels = image.pixels().filter(|pixel| pixel.0[3] == 0).count();
  transparent_pixels.saturating_mul(100) >= image.width() as usize * image.height() as usize
}

fn import_avatar(source: &std::path::Path, destination: &std::path::Path) -> Result<(), String> {
  let decoded = image::open(source)
    .map_err(|error| format!("头像图片无法读取：{error}"))?;
  if !valid_avatar_dimensions(decoded.width(), decoded.height()) {
    return Err("头像请使用 JPG、PNG、WebP 或 GIF 图片文件；支持短边至少 64 像素、比例不超过 4:1。RAR 压缩包请先解压后再选择其中的图片。".into());
  }
  let mut image = decoded.into_rgba8();
  remove_edge_connected_background(&mut image);
  if !has_usable_avatar_transparency(&image) {
    return Err("这张图片没有可识别的透明背景，像是完整截图或照片。请选择透明 PNG/WebP 角色图，或使用纯色背景角色图后重试。".into());
  }
  image.save_with_format(destination, image::ImageFormat::Png)
    .map_err(|error| format!("头像图片无法保存：{error}"))
}

fn migrate_imported_avatar(app: &AppHandle, settings: &mut Value) {
  let Some(source) = settings.get("avatarPath").and_then(Value::as_str).map(local_asset_path) else { return };
  let source = std::path::PathBuf::from(source);
  if !source.exists() {
    settings["avatarPath"] = Value::Null;
    return;
  }
  if settings.get("avatarImportMode").and_then(Value::as_str) == Some("direct") {
    return;
  }
  let Ok(app_data) = app.path().app_data_dir() else { return };
  let destination = app_data.join("avatar.png");
  if import_avatar(&source, &destination).is_err() {
    settings["avatarPath"] = Value::Null;
    return;
  }
  if source != destination && source.starts_with(&app_data) {
    let _ = fs::remove_file(source);
  }
  settings["avatarPath"] = Value::String(destination.to_string_lossy().into_owned());
}

async fn choose_asset(app: &AppHandle, state: &State<'_, AppState>, kind: &str, extensions: &[&str]) -> Result<Value, String> {
  let title = match kind {
    "头像" => "选择桌宠图片",
    "背景图片" => "选择对话框背景图片",
    "字体文件" => "导入对话框字体",
    _ => "选择文件",
  };
  let parent = visible_settings_window(app);
  if let Some(window) = parent.as_ref() {
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())?;
  }
  let pet = app.get_webview_window("main");
  if let Some(window) = pet.as_ref() {
    let _ = window.set_always_on_top(false);
  }
  let mut dialog = rfd::AsyncFileDialog::new().set_title(title).add_filter(kind, extensions);
  if let Some(parent) = parent.as_ref() {
    dialog = dialog.set_parent(parent);
  }
  let file = dialog.pick_file().await;
  if let Some(window) = pet.as_ref() {
    let _ = window.set_always_on_top(true);
  }
  let Some(file) = file else { return Ok(serde_json::json!({ "canceled": true })) };
  let source = file.path().to_path_buf();
  let extension = source.extension().and_then(|value| value.to_str()).unwrap_or("bin").to_ascii_lowercase();
  let dir = app.path().app_data_dir().map_err(|error| error.to_string())?;
  let prefix = match kind { "头像" => "avatar", "字体文件" => "speech-font", _ => "speech-background" };
  let avatar_direct = prefix == "avatar" && state.settings.lock()
    .ok()
    .and_then(|settings| settings.get("avatarImportMode").and_then(Value::as_str).map(|mode| mode == "direct"))
    .unwrap_or(false);
  let generation = if prefix == "avatar" { Some(state.avatar_generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1)) } else { None };
  let destination = if prefix == "avatar" && avatar_direct {
    dir.join(format!("avatar-direct-{}.{}", generation.unwrap_or(0), extension))
  } else if prefix == "avatar" {
    dir.join("avatar.png")
  } else {
    dir.join(format!("{prefix}.{extension}"))
  };
  let final_destination = destination.clone();
  let previous_settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let old_path = match prefix {
    "avatar" => previous_settings.get("avatarPath").and_then(Value::as_str).map(local_asset_path),
    "speech-font" => previous_settings.get("speechFontPath").and_then(Value::as_str).map(local_asset_path),
    _ => previous_settings.get("speechBackgroundImage").and_then(Value::as_str).map(local_asset_path),
  };
  let source_for_copy = source.clone();
  let destination_for_copy = destination.clone();
  let final_destination_for_copy = final_destination.clone();
  tauri::async_runtime::spawn_blocking(move || {
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    if source_for_copy == destination_for_copy {
      let metadata = fs::metadata(&source_for_copy).map_err(|error| error.to_string())?;
      if !metadata.is_file() || metadata.len() == 0 { return Err("头像文件为空".into()); }
    } else if prefix == "avatar" && !avatar_direct {
      import_avatar(&source_for_copy, &destination_for_copy)?;
    } else {
      fs::copy(&source_for_copy, &destination_for_copy).map_err(|error| error.to_string())?;
    }
    let metadata = fs::metadata(&destination_for_copy).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() == 0 { return Err("头像文件复制后为空".into()); }
    if destination_for_copy != final_destination_for_copy {
      if final_destination_for_copy.exists() { let _ = fs::remove_file(&final_destination_for_copy); }
      fs::rename(&destination_for_copy, &final_destination_for_copy).map_err(|error| error.to_string())?;
    }
    Ok::<(), String>(())
  }).await.map_err(|error| error.to_string())??;
  if let Some(expected) = generation {
    if expected != state.avatar_generation.load(Ordering::Acquire) {
      let _ = fs::remove_file(&final_destination);
      return Err("头像选择已被更新操作取代".into());
    }
  }
  let snapshot = {
    let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    if prefix == "avatar" { settings["avatarPath"] = Value::String(final_destination.to_string_lossy().into_owned()); }
    else if prefix == "speech-font" { settings["speechFontPath"] = Value::String(final_destination.to_string_lossy().into_owned()); settings["speechFontName"] = Value::String(source.file_name().unwrap_or_default().to_string_lossy().into_owned()); settings["speechFontFamily"] = Value::String("TBImportedFont".into()); }
    else { settings["speechBackgroundImage"] = Value::String(final_destination.to_string_lossy().into_owned()); }
    settings.clone()
  };
  if let Err(error) = save_settings(app, &snapshot) {
    if let Ok(mut settings) = state.settings.lock() { *settings = previous_settings; }
    let _ = fs::remove_file(&final_destination);
    return Err(format!("设置保存失败，已保留原头像：{error}"));
  }
  state.settings_revision.fetch_add(1, Ordering::SeqCst);
  emit_settings(app, &snapshot);
  if prefix == "avatar" {
    if let Some(path) = old_path.map(std::path::PathBuf::from) {
      if path != final_destination { let _ = fs::remove_file(path); }
    }
  }
  let url = if prefix == "avatar" { avatar_url(state.clone()) } else { String::new() };
  Ok(serde_json::json!({ "canceled": false, "name": source.file_name().unwrap_or_default().to_string_lossy(), "url": url }))
}

fn hide_settings_window(app: &AppHandle) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("settings") {
    window.hide().map_err(|error| error.to_string())?;
    let _ = window.emit("settings:close", ());
  }
  Ok(())
}

#[tauri::command]
fn open_settings(app: AppHandle, _state: State<'_, AppState>) -> Result<(), String> {
  let window = app.get_webview_window("settings")
    .ok_or_else(|| "设置窗口尚未初始化".to_string())?;
  window.show().map_err(|error| error.to_string())?;
  window.set_focus().map_err(|error| error.to_string())?;
  window.emit("settings:open", ()).map_err(|error| error.to_string())
}

#[tauri::command]
fn close_settings(app: AppHandle) -> Result<(), String> {
  hide_settings_window(&app)
}

fn speech_size(settings: &Value) -> (u32, u32) {
  (
    settings.get("speechWidth").and_then(Value::as_f64).unwrap_or(300.0).clamp(40.0, 414.0).round() as u32,
    settings.get("speechHeight").and_then(Value::as_f64).unwrap_or(150.0).clamp(28.0, 594.0).round() as u32,
  )
}

fn position_speech(app: &AppHandle, state: &AppState) -> Result<(), String> {
  let Some(pet) = app.get_webview_window("main") else { return Ok(()) };
  let Some(speech) = app.get_webview_window("speech") else { return Ok(()) };
  let settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let (width, height) = speech_size(&settings);
  speech.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width, height))).map_err(|error| error.to_string())?;
  let monitor = pet.current_monitor().map_err(|error| error.to_string())?.ok_or_else(|| "无法确定显示器".to_string())?;
  let work = monitor.work_area();
  let area = (work.position.x, work.position.y, work.size.width, work.size.height);
  let max_x = (area.0 + area.2 as i32 - width as i32).max(area.0);
  let max_y = (area.1 + area.3 as i32 - height as i32).max(area.1);
  let pet_pos = pet.outer_position().map_err(|error| error.to_string())?;
  let pet_size = pet.outer_size().map_err(|error| error.to_string())?;
  let follow = settings.get("speechFollowPet").and_then(Value::as_bool).unwrap_or(true);
  let (mut x, mut y) = if follow {
    let mut offset = state.speech_follow_offset.lock().map_err(|_| "对话框状态不可用".to_string())?;
    let current = speech.outer_position().map_err(|error| error.to_string())?;
    let pair = offset.get_or_insert((current.x - pet_pos.x, current.y - pet_pos.y));
    (pet_pos.x + pair.0, pet_pos.y + pair.1)
  } else {
    (
      settings.get("speechX").and_then(Value::as_i64).unwrap_or(pet_pos.x as i64) as i32,
      settings.get("speechY").and_then(Value::as_i64).unwrap_or((pet_pos.y + pet_size.height as i32 / 2) as i64) as i32,
    )
  };
  x = x.clamp(area.0, max_x);
  y = y.clamp(area.1, max_y);
  speech.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y))).map_err(|error| error.to_string())?;
  if follow {
    let mut current = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    current["speechX"] = Value::from(x);
    current["speechY"] = Value::from(y);
  }
  Ok(())
}

#[tauri::command]
fn speech_ready(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
  let pending = {
    let mut ready = state.speech_ready.lock().map_err(|_| "对话框状态不可用".to_string())?;
    *ready = true;
    drop(ready);
    state.pending_speech.lock().map_err(|_| "对话框状态不可用".to_string())?.take()
  };
  if let Some(payload) = pending {
    let window = ensure_speech_window(&app)?;
    position_speech(&app, &state)?;
    window.emit("speech:content", payload.clone()).map_err(|error| error.to_string())?;
    if payload.get("visible").and_then(Value::as_bool) == Some(false) { let _ = window.hide(); } else { show_speech_window(&window)?; }
  }
  Ok(())
}

#[tauri::command]
fn show_speech(app: AppHandle, state: State<'_, AppState>, payload: Value) -> Result<(), String> {
  let visible = payload.get("visible").and_then(Value::as_bool).unwrap_or(true);
  if visible { edge_hide_restore(&app, &state, EDGE_HIDE_SETTLE); }
  let ready = *state.speech_ready.lock().map_err(|_| "对话框状态不可用".to_string())?;
  if !ready {
    *state.pending_speech.lock().map_err(|_| "对话框状态不可用".to_string())? = Some(payload);
    return Ok(());
  }
  let window = ensure_speech_window(&app)?;
  position_speech(&app, &state)?;
  window.emit("speech:content", payload).map_err(|error| error.to_string())?;
  if visible { show_speech_window(&window)?; } else { window.hide().map_err(|error| error.to_string())?; }
  Ok(())
}

#[tauri::command]
fn pet_renderer_ready(state: State<'_, AppState>) -> Result<(), String> {
  let mut ready = state.main_renderer_ready.lock().map_err(|_| "主窗口状态不可用".to_string())?;
  if !*ready {
    *ready = true;
    if let Ok(mut controller) = state.edge_hide.lock() { controller.suppress(Duration::from_secs(1)); }
  }
  Ok(())
}

fn begin_pet_drag(app: &AppHandle, state: &AppState, window: &Window) -> Result<(), String> {
  let _ = edge_hide_restore(app, state, Duration::from_secs(1));
  state.wander_generation.fetch_add(1, Ordering::SeqCst);
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let size = window.outer_size().map_err(|error| error.to_string())?;
  let area = window_work_area(window)?;
  if let Ok(mut edge) = state.drag_origin_edge.lock() {
    *edge = Some(nearest_edge(position.x, position.y, size.width, size.height, area));
  }
  if let Ok(mut active) = state.drag_active.lock() {
    if !*active {
      let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_millis() as u64).unwrap_or(0);
      state.drag_started_at.store(now, Ordering::Relaxed);
    }
    *active = true;
  }
  Ok(())
}

#[tauri::command]
fn pet_drag_start(app: AppHandle, state: State<'_, AppState>, window: Window) -> Result<(), String> {
  begin_pet_drag(&app, &state, &window)
}

#[tauri::command]
fn pet_move_by(app: AppHandle, state: State<'_, AppState>, window: Window, delta: Value) -> Result<Value, String> {
  let x_value = delta.get("x").and_then(Value::as_f64).ok_or_else(|| "无效的拖动增量".to_string())?;
  let y_value = delta.get("y").and_then(Value::as_f64).ok_or_else(|| "无效的拖动增量".to_string())?;
  if !x_value.is_finite() || !y_value.is_finite() || x_value.abs() > 2000.0 || y_value.abs() > 2000.0 {
    return Err("无效的拖动增量".into());
  }
  if !state.drag_active.lock().ok().map(|active| *active).unwrap_or(false) {
    begin_pet_drag(&app, &state, &window)?;
  }
  let x = x_value.round() as i32;
  let y = y_value.round() as i32;
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let next = tauri::PhysicalPosition::new(position.x + x, position.y + y);
  window.set_position(tauri::Position::Physical(next)).map_err(|error| error.to_string())?;
  {
    let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    settings["x"] = Value::from(next.x);
    settings["y"] = Value::from(next.y);
  }
  schedule_save(&app, &state);
  let _ = position_speech(&app, &state);
  Ok(serde_json::json!({ "x": next.x, "y": next.y }))
}

#[tauri::command]
fn speech_move_by(app: AppHandle, state: State<'_, AppState>, delta: Value) -> Result<(), String> {
  let x_value = delta.get("x").and_then(Value::as_f64).ok_or_else(|| "无效的对话框拖动增量".to_string())?;
  let y_value = delta.get("y").and_then(Value::as_f64).ok_or_else(|| "无效的对话框拖动增量".to_string())?;
  if !x_value.is_finite() || !y_value.is_finite() || x_value.abs() > 2000.0 || y_value.abs() > 2000.0 { return Err("无效的对话框拖动增量".into()); }
  let settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  if settings.get("speechFollowPet").and_then(Value::as_bool).unwrap_or(true)
    || settings.get("speechPositionLocked").and_then(Value::as_bool).unwrap_or(false) { return Ok(()); }
  let window = app.get_webview_window("speech").ok_or_else(|| "对话窗口尚未初始化".to_string())?;
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let monitor = window.current_monitor().map_err(|error| error.to_string())?.ok_or_else(|| "无法确定显示器".to_string())?;
  let work = monitor.work_area();
  let area = (work.position.x, work.position.y, work.size.width, work.size.height);
  let (width, height) = speech_size(&settings);
  let max_x = (area.0 + area.2 as i32 - width as i32).max(area.0);
  let max_y = (area.1 + area.3 as i32 - height as i32).max(area.1);
  let next = tauri::PhysicalPosition::new(
    (position.x + x_value.round() as i32).clamp(area.0, max_x),
    (position.y + y_value.round() as i32).clamp(area.1, max_y),
  );
  window.set_position(tauri::Position::Physical(next)).map_err(|error| error.to_string())?;
  if let Ok(mut current) = state.settings.lock() {
    current["speechX"] = Value::from(next.x);
    current["speechY"] = Value::from(next.y);
  }
  if let Ok(mut offset) = state.speech_follow_offset.lock() { *offset = None; }
  schedule_save(&app, &state);
  Ok(())
}

fn now_seconds() -> i64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.as_secs() as i64).unwrap_or(0)
}

fn now_millis() -> i64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.as_millis() as i64).unwrap_or(0)
}

fn focus_snapshot(focus: &Value) -> Value {
  let mut result = focus.clone();
  if let Some(end_at) = focus.get("endAt").and_then(Value::as_i64) {
    result["remainingSeconds"] = Value::from(((end_at - now_millis()).max(0) + 999) / 1000);
  }
  result
}

fn emit_focus(app: &AppHandle, state: &Value) {
  let payload = focus_snapshot(state);
  let _ = app.emit("pet:focus-state", payload.clone());
  let _ = app.emit("focus:state", payload);
}

fn notify_windows(app: &AppHandle, title: &str, body: &str) {
  use tauri_plugin_notification::NotificationExt;
  let _ = app.notification().builder().title(title).body(body).show();
}

fn persist_focus_state(app: &AppHandle, state: &AppState, next: Value) {
  if let Ok(mut focus) = state.focus.lock() { *focus = next.clone(); }
  let snapshot = focus_snapshot(&next);
  let settings_snapshot = state.settings.lock().ok().map(|mut settings| {
    settings["focusSession"] = snapshot.clone();
    settings.clone()
  });
  if let Some(settings) = settings_snapshot {
    schedule_save(app, state);
    emit_settings(app, &settings);
  }
  emit_focus(app, &snapshot);
  refresh_tray_menu(app);
}

fn tick_focus(app: &AppHandle) {
  let state = app.state::<AppState>();
  let current = match state.focus.lock() { Ok(value) => focus_snapshot(&value), Err(_) => return };
  let remaining = current.get("remainingSeconds").and_then(Value::as_i64).unwrap_or(0);
  let phase = current.get("state").and_then(Value::as_str).unwrap_or("idle");
  if remaining > 0 || !matches!(phase, "focusing" | "breaking") { return; }
  let next = if phase == "focusing" {
    serde_json::json!({ "state": "decision", "endAt": null, "remainingSeconds": 0 })
  } else {
    serde_json::json!({ "state": "idle", "endAt": null, "remainingSeconds": 0 })
  };
  let notify = state.settings.lock().ok().and_then(|settings| settings.get("focusNotifyWindows").and_then(Value::as_bool)).unwrap_or(true);
  persist_focus_state(app, &state, next);
  if notify && phase == "focusing" { notify_windows(app, "TB 姬专注提醒", "专注时间结束，休息一下吧。"); }
  if notify && phase == "breaking" { notify_windows(app, "TB 姬休息结束", "休息结束，可以开始下一轮专注了。"); }
}

#[tauri::command]
fn focus_get(state: State<'_, AppState>) -> Value {
  let focus = state.focus.lock().expect("focus mutex poisoned");
  focus_snapshot(&focus)
}

#[tauri::command]
fn focus_action(app: AppHandle, state: State<'_, AppState>, action: String) -> Result<Value, String> {
  let settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let mut focus = state.focus.lock().map_err(|_| "专注状态不可用".to_string())?;
  let current = focus_snapshot(&focus);
  let current_state = current.get("state").and_then(Value::as_str).unwrap_or("idle");
  let next = match action.as_str() {
    "start" if settings.get("focusTimerEnabled").and_then(Value::as_bool).unwrap_or(true) => {
      let minutes = settings.get("focusDurationMinutes").and_then(Value::as_f64).unwrap_or(25.0).round() as i64;
      serde_json::json!({ "state": "focusing", "endAt": now_millis() + minutes * 60_000, "remainingSeconds": minutes * 60 })
    }
    "pause" if current_state == "focusing" => serde_json::json!({ "state": "paused", "endAt": null, "remainingSeconds": current["remainingSeconds"] }),
    "resume" if current_state == "paused" => serde_json::json!({ "state": "focusing", "endAt": now_millis() + current["remainingSeconds"].as_i64().unwrap_or(0) * 1000, "remainingSeconds": current["remainingSeconds"] }),
    "break" if current_state == "decision" => {
      let minutes = settings.get("breakDurationMinutes").and_then(Value::as_f64).unwrap_or(5.0).round() as i64;
      serde_json::json!({ "state": "breaking", "endAt": now_millis() + minutes * 60_000, "remainingSeconds": minutes * 60 })
    }
    "snooze" if current_state == "decision" => serde_json::json!({ "state": "focusing", "endAt": now_millis() + 300_000, "remainingSeconds": 300 }),
    "skip" | "stop" => serde_json::json!({ "state": "idle", "endAt": null, "remainingSeconds": 0 }),
    _ => current,
  };
  *focus = next.clone();
  let result = focus_snapshot(&next);
  drop(focus);
  if let Ok(mut settings) = state.settings.lock() {
    settings["focusSession"] = result.clone();
    schedule_save(&app, &state);
    emit_settings(&app, &settings);
  }
  emit_focus(&app, &result);
  Ok(result)
}

#[tauri::command]
fn recycle_paths(app: AppHandle, state: State<'_, AppState>, paths: Vec<String>) -> Vec<Value> {
  if !state.settings.lock().ok().and_then(|settings| settings.get("recycleDropEnabled").and_then(Value::as_bool)).unwrap_or(true) {
    return Vec::new();
  }
  let mut seen = std::collections::HashSet::new();
  let results: Vec<Value> = paths.into_iter().filter(|path| seen.insert(path.to_ascii_lowercase())).take(30).map(|path| {
    let candidate = std::path::Path::new(&path);
    let is_unc = path.starts_with(r"\\") || path.starts_with("//");
    if is_unc || !candidate.is_absolute() || !candidate.exists() {
      return serde_json::json!({ "path": path, "ok": false, "error": if is_unc { "不支持网络共享路径" } else { "文件不存在或路径无效" } });
    }
    match trash::delete(candidate) {
      Ok(()) => serde_json::json!({ "path": path, "ok": true }),
      Err(error) => serde_json::json!({ "path": path, "ok": false, "error": error.to_string() }),
    }
  }).collect();
  let succeeded = results.iter().filter(|result| result.get("ok").and_then(Value::as_bool) == Some(true)).count();
  if !results.is_empty() {
    let body = if succeeded == results.len() { format!("{} 个项目已送入回收站。", succeeded) } else { format!("{} 个项目已回收，{} 个未能处理。", succeeded, results.len() - succeeded) };
    notify_windows(&app, "TB 姬文件回收", &body);
  }
  results
}

fn build_tray_menu(app: &AppHandle) -> Result<Menu<tauri::Wry>, String> {
  let current = app.state::<AppState>().settings.lock().map(|value| value.clone()).unwrap_or_else(|_| default_settings());
  let mark = |enabled: bool| if enabled { "[勾选] " } else { "[未选] " };
  let show = MenuItem::with_id(app, "context-toggle", "显示/隐藏 TB 姬", true, None::<&str>).map_err(|error| error.to_string())?;
  let settings = MenuItem::with_id(app, "context-settings", "打开设置", true, None::<&str>).map_err(|error| error.to_string())?;
  let pin = CheckMenuItem::with_id(app, "context-pin", format!("{}贴底", mark(current["bottomPinned"].as_bool().unwrap_or(false))), true, current["bottomPinned"].as_bool().unwrap_or(false), None::<&str>).map_err(|error| error.to_string())?;
  let follow = current["followMouse"].as_bool().unwrap_or(false);
  let follow_mouse = CheckMenuItem::with_id(app, "context-follow-mouse", format!("{}逗猫棒模式：追随鼠标", mark(follow)), true, follow, None::<&str>).map_err(|error| error.to_string())?;
  let click = current["clickThrough"].as_bool().unwrap_or(false) && !follow;
  let click_through = CheckMenuItem::with_id(app, "context-click-through", format!("{}点击穿透", mark(click)), !follow, click, None::<&str>).map_err(|error| error.to_string())?;
  let edge_snap = CheckMenuItem::with_id(app, "context-edge-snap", format!("{}松手吸附", mark(current["edgeSnapEnabled"].as_bool().unwrap_or(false))), true, current["edgeSnapEnabled"].as_bool().unwrap_or(false), None::<&str>).map_err(|error| error.to_string())?;
  let auto_peek = CheckMenuItem::with_id(app, "context-auto-peek", format!("{}自动半隐藏", mark(current["autoPeekEnabled"].as_bool().unwrap_or(false))), true, current["autoPeekEnabled"].as_bool().unwrap_or(false), None::<&str>).map_err(|error| error.to_string())?;
  let proximity = CheckMenuItem::with_id(app, "context-proximity", format!("{}靠近反应", mark(current["proximityReactionEnabled"].as_bool().unwrap_or(false))), true, current["proximityReactionEnabled"].as_bool().unwrap_or(false), None::<&str>).map_err(|error| error.to_string())?;
  let speech = CheckMenuItem::with_id(app, "context-speech", format!("{}对话气泡", mark(current["speechEnabled"].as_bool().unwrap_or(true))), true, current["speechEnabled"].as_bool().unwrap_or(true), None::<&str>).map_err(|error| error.to_string())?;
  let focus = app.state::<AppState>().focus.lock().ok().map(|value| focus_snapshot(&value)).unwrap_or_else(|| serde_json::json!({ "state": "idle" }));
  let focus_state = focus.get("state").and_then(Value::as_str).unwrap_or("idle");
  let focus_enabled = current["focusTimerEnabled"].as_bool().unwrap_or(true);
  let focus_start = MenuItem::with_id(app, "context-focus-start", if focus_state == "paused" { "继续专注" } else { "开始专注" }, focus_enabled && matches!(focus_state, "idle" | "paused"), None::<&str>).map_err(|error| error.to_string())?;
  let focus_pause = MenuItem::with_id(app, "context-focus-pause", if focus_state == "paused" { "继续专注" } else { "暂停专注" }, matches!(focus_state, "focusing" | "paused"), None::<&str>).map_err(|error| error.to_string())?;
  let focus_stop = MenuItem::with_id(app, "context-focus-stop", "结束本轮", focus_state != "idle", None::<&str>).map_err(|error| error.to_string())?;
  let focus_separator = PredefinedMenuItem::separator(app).map_err(|error| error.to_string())?;
  let separator = PredefinedMenuItem::separator(app).map_err(|error| error.to_string())?;
  let quit = MenuItem::with_id(app, "context-quit", "退出", true, None::<&str>).map_err(|error| error.to_string())?;
  Menu::with_items(app, &[&show, &settings, &pin, &follow_mouse, &click_through, &edge_snap, &auto_peek, &proximity, &speech, &focus_separator, &focus_start, &focus_pause, &focus_stop, &separator, &quit]).map_err(|error| error.to_string())
}

fn refresh_tray_menu(app: &AppHandle) {
  let Ok(menu) = build_tray_menu(app) else { return };
  if let Some(tray) = app.tray_by_id("tb-pet-tray") { let _ = tray.set_menu(Some(menu)); }
}

fn handle_context_menu_event(app: &AppHandle, event: &tauri::menu::MenuEvent) {
  let id = event.id().as_ref();
  let Some(window) = app.get_webview_window("main") else { return };
  match id {
    "context-toggle" => {
      let visible = window.is_visible().unwrap_or(false);
      let _ = if visible { window.hide() } else { window.show() };
    }
    "context-settings" => { let _ = open_settings(app.clone(), app.state::<AppState>()); }
    "context-pin" => {
      let state = app.state::<AppState>();
      let enabled = state.settings.lock().ok().and_then(|settings| settings.get("bottomPinned").and_then(Value::as_bool)).unwrap_or(false);
      if enabled {
        let snapshot = state.settings.lock().ok().map(|mut settings| { settings["bottomPinned"] = Value::Bool(false); settings.clone() });
        if let Some(snapshot) = snapshot { schedule_save(app, &state); emit_settings(app, &snapshot); }
      } else if let Ok(position) = window.outer_position() {
        let (Ok(size), Ok(Some(monitor))) = (window.outer_size(), window.current_monitor()) else { return };
        let area = monitor.work_area();
        let (x, y) = bottom_pinned_position(position.x, size, (area.position.x, area.position.y, area.size.width, area.size.height));
        let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y)));
        let snapshot = {
          let mut settings = match state.settings.lock() { Ok(value) => value, Err(_) => return };
          settings["x"] = Value::from(x); settings["y"] = Value::from(y); settings["bottomPinned"] = Value::Bool(true);
          settings.clone()
        };
        schedule_save(app, &state);
        emit_settings(app, &snapshot);
      }
    }
    "context-click-through" => {
      let state = app.state::<AppState>();
      let changed = state.settings.lock().ok().map(|mut settings| {
        let enabled = !settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false);
        settings["clickThrough"] = Value::Bool(enabled && !settings.get("followMouse").and_then(Value::as_bool).unwrap_or(false));
        let enabled = settings.get("clickThrough").and_then(Value::as_bool).unwrap_or(false);
        (enabled, settings.clone())
      });
      if let Some((enabled, snapshot)) = changed {
        if enabled { clear_peek_state(app, &state); }
        let _ = window.set_ignore_cursor_events(enabled);
        schedule_save(app, &state);
        emit_settings(app, &snapshot);
      }
    }
    "context-follow-mouse" | "context-edge-snap" | "context-auto-peek" | "context-proximity" | "context-speech" => {
      let key = match id {
        "context-follow-mouse" => "followMouse",
        "context-edge-snap" => "edgeSnapEnabled",
        "context-auto-peek" => "autoPeekEnabled",
        "context-speech" => "speechEnabled",
        _ => "proximityReactionEnabled",
      };
      let state = app.state::<AppState>();
      let snapshot = {
        let mut settings = match state.settings.lock() { Ok(value) => value, Err(_) => return };
        let enabled = !settings.get(key).and_then(Value::as_bool).unwrap_or(false);
        settings[key] = Value::Bool(enabled);
        if key == "followMouse" && enabled {
          settings["bottomPinned"] = Value::Bool(false);
          settings["clickThrough"] = Value::Bool(false);
        }
        settings.clone()
      };
      if key == "followMouse" {
        state.wander_generation.fetch_add(1, Ordering::SeqCst);
        clear_peek_state(app, &state);
        let _ = window.set_ignore_cursor_events(false);
      } else if key == "autoPeekEnabled" && !snapshot.get("autoPeekEnabled").and_then(Value::as_bool).unwrap_or(false) {
        clear_peek_state(app, &state);
      }
      schedule_save(app, &state);
      emit_settings(app, &snapshot);
    }
    "context-focus-start" => { let _ = focus_action(app.clone(), app.state::<AppState>(), "start".into()); }
    "context-focus-pause" => {
      let phase = app.state::<AppState>().focus.lock().ok().map(|focus| focus_snapshot(&focus).get("state").and_then(Value::as_str).unwrap_or("idle").to_string()).unwrap_or_else(|| "idle".into());
      let action = if phase == "paused" { "resume" } else { "pause" };
      let _ = focus_action(app.clone(), app.state::<AppState>(), action.into());
    }
    "context-focus-stop" => { let _ = focus_action(app.clone(), app.state::<AppState>(), "stop".into()); }
    "context-quit" => app.exit(0),
    _ => {}
  }
  refresh_tray_menu(app);
}

#[tauri::command]
fn show_menu(app: AppHandle, window: Window) -> Result<(), String> {
  let settings_state = app.state::<AppState>();
  let settings_value = settings_state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let checked = |key: &str| settings_value.get(key).and_then(Value::as_bool).unwrap_or(false);
  let toggle = MenuItem::with_id(&app, "context-toggle", "显示/隐藏 TB 姬", true, None::<&str>).map_err(|error| error.to_string())?;
  let settings = MenuItem::with_id(&app, "context-settings", "打开设置", true, None::<&str>).map_err(|error| error.to_string())?;
  let mark = |enabled: bool| if enabled { "[勾选] " } else { "[未选] " };
  let pin_enabled = checked("bottomPinned");
  let follow_enabled = checked("followMouse");
  let click_enabled = checked("clickThrough") && !follow_enabled;
  let edge_enabled = checked("edgeSnapEnabled");
  let peek_enabled = checked("autoPeekEnabled");
  let proximity_enabled = checked("proximityReactionEnabled");
  let pin = CheckMenuItem::with_id(&app, "context-pin", format!("{}贴底", mark(pin_enabled)), true, pin_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let follow_mouse = CheckMenuItem::with_id(&app, "context-follow-mouse", format!("{}逗猫棒模式：追随鼠标", mark(follow_enabled)), true, follow_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let click_through = CheckMenuItem::with_id(&app, "context-click-through", format!("{}点击穿透", mark(click_enabled)), !follow_enabled, click_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let edge_snap = CheckMenuItem::with_id(&app, "context-edge-snap", format!("{}松手吸附", mark(edge_enabled)), true, edge_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let auto_peek = CheckMenuItem::with_id(&app, "context-auto-peek", format!("{}自动半隐藏", mark(peek_enabled)), true, peek_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let proximity = CheckMenuItem::with_id(&app, "context-proximity", format!("{}靠近反应", mark(proximity_enabled)), true, proximity_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let speech_enabled = checked("speechEnabled");
  let speech = CheckMenuItem::with_id(&app, "context-speech", format!("{}对话气泡", mark(speech_enabled)), true, speech_enabled, None::<&str>).map_err(|error| error.to_string())?;
  let focus = app.state::<AppState>().focus.lock().ok().map(|value| focus_snapshot(&value)).unwrap_or_else(|| serde_json::json!({ "state": "idle" }));
  let focus_state = focus.get("state").and_then(Value::as_str).unwrap_or("idle");
  let focus_enabled = settings_value.get("focusTimerEnabled").and_then(Value::as_bool).unwrap_or(true);
  let focus_start = MenuItem::with_id(&app, "context-focus-start", if focus_state == "paused" { "继续专注" } else { "开始专注" }, focus_enabled && matches!(focus_state, "idle" | "paused"), None::<&str>).map_err(|error| error.to_string())?;
  let focus_pause = MenuItem::with_id(&app, "context-focus-pause", if focus_state == "paused" { "继续专注" } else { "暂停专注" }, matches!(focus_state, "focusing" | "paused"), None::<&str>).map_err(|error| error.to_string())?;
  let focus_stop = MenuItem::with_id(&app, "context-focus-stop", "结束本轮", focus_state != "idle", None::<&str>).map_err(|error| error.to_string())?;
  let quit = MenuItem::with_id(&app, "context-quit", "退出", true, None::<&str>).map_err(|error| error.to_string())?;
  let separator = PredefinedMenuItem::separator(&app).map_err(|error| error.to_string())?;
  let focus_separator = PredefinedMenuItem::separator(&app).map_err(|error| error.to_string())?;
  let menu = Menu::with_items(&app, &[&toggle, &settings, &pin, &follow_mouse, &click_through, &edge_snap, &auto_peek, &proximity, &speech, &focus_separator, &focus_start, &focus_pause, &focus_stop, &separator, &quit]).map_err(|error| error.to_string())?;
  menu.popup(window).map_err(|error| error.to_string())
}

#[tauri::command]
fn pet_activity(app: AppHandle, state: State<'_, AppState>, window: Window) -> Result<(), String> {
  edge_hide_restore(&app, &state, EDGE_HIDE_SETTLE);
  state.wander_generation.fetch_add(1, Ordering::SeqCst);
  if let (Ok(position), Ok(size), Ok(area)) = (window.outer_position(), window.outer_size(), window_work_area(&window)) {
    if let Ok(mut edge) = state.drag_origin_edge.lock() {
      *edge = Some(nearest_edge(position.x, position.y, size.width, size.height, area));
    }
  }
  let needs_reset = state.idle.lock().ok().and_then(|idle| idle.get("state").and_then(Value::as_str).map(|value| value != "awake")).unwrap_or(false);
  if needs_reset { reset_idle_state(&app, &state); }
  Ok(())
}

fn nearest_edge(x: i32, y: i32, width: u32, height: u32, area: (i32, i32, u32, u32)) -> String {
  let (ax, ay, aw, ah) = area;
  let right = ax + aw as i32 - width as i32;
  let bottom = ay + ah as i32 - height as i32;
  [
    ("left", (x - ax).abs()),
    ("right", (x - right).abs()),
    ("top", (y - ay).abs()),
    ("bottom", (y - bottom).abs()),
  ].into_iter().min_by_key(|item| item.1).map(|item| item.0.to_string()).unwrap_or_else(|| "left".into())
}

fn window_work_area(window: &Window) -> Result<(i32, i32, u32, u32), String> {
  let monitor = window.current_monitor().map_err(|error| error.to_string())?
    .ok_or_else(|| "无法确定显示器".to_string())?;
  let area = monitor.work_area();
  Ok((area.position.x, area.position.y, area.size.width, area.size.height))
}

fn main_window_geometry(window: &tauri::WebviewWindow<tauri::Wry>, settings: &Value) -> Result<(u32, u32, i32, i32), String> {
  let scale = settings.get("scale").and_then(Value::as_f64).unwrap_or(0.72).clamp(0.15, 1.4);
  let width = (610.0 * scale).round().max(180.0) as u32;
  let height = (610.0 * scale).round().max(180.0) as u32;
  let monitor = window.current_monitor().map_err(|error| error.to_string())?.ok_or_else(|| "无法确定显示器".to_string())?;
  let area = monitor.work_area();
  let max_x = (area.position.x + area.size.width as i32 - width as i32).max(area.position.x);
  let max_y = (area.position.y + area.size.height as i32 - height as i32).max(area.position.y);
  let pinned = settings.get("bottomPinned").and_then(Value::as_bool).unwrap_or(false);
  let x = (settings.get("x").and_then(Value::as_i64).unwrap_or(area.position.x as i64) as i32)
    .clamp(area.position.x, max_x);
  let y = if pinned {
    area.position.y + (area.size.height as i32 - height as i32).max(0)
  } else {
    settings.get("y").and_then(Value::as_i64).unwrap_or(area.position.y as i64) as i32
  }.clamp(area.position.y, max_y);
  Ok((width, height, x, y))
}

fn bottom_pinned_position(preferred_x: i32, size: tauri::PhysicalSize<u32>, area: (i32, i32, u32, u32)) -> (i32, i32) {
  let (ax, ay, aw, ah) = area;
  let max_x = (ax + aw as i32 - size.width as i32).max(ax);
  let y = (ay + ah as i32 - size.height as i32).max(ay);
  (preferred_x.clamp(ax, max_x), y)
}

fn snap_position(x: i32, y: i32, width: u32, height: u32, area: (i32, i32, u32, u32), distance: i32) -> (i32, i32) {
  let (ax, ay, aw, ah) = area;
  let max_x = (ax + aw as i32 - width as i32).max(ax);
  let max_y = (ay + ah as i32 - height as i32).max(ay);
  let cx = x.clamp(ax, max_x);
  let cy = y.clamp(ay, max_y);
  let candidates = [(ax, cy, (cx - ax).abs()), (max_x, cy, (cx - max_x).abs()), (cx, ay, (cy - ay).abs()), (cx, max_y, (cy - max_y).abs())];
  let best = candidates.into_iter().min_by_key(|item| item.2).unwrap();
  if best.2 <= distance.max(0) { (best.0, best.1) } else { (cx, cy) }
}

#[tauri::command]
fn pet_drag_end(app: AppHandle, state: State<'_, AppState>, window: Window) -> Result<Value, String> {
  if let Ok(mut active) = state.drag_active.lock() { *active = false; }
  state.drag_started_at.store(0, Ordering::Relaxed);
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let size = window.outer_size().map_err(|error| error.to_string())?;
  let settings_snapshot = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let area = window_work_area(&window)?;
  let return_edge = settings_snapshot.get("dragReturnToEdgeEnabled").and_then(Value::as_bool).unwrap_or(false);
  let origin_edge = state.drag_origin_edge.lock().ok().and_then(|mut value| value.take());
  let should_snap = settings_snapshot.get("edgeSnapEnabled").and_then(Value::as_bool).unwrap_or(false);
  let distance = settings_snapshot.get("edgeSnapDistance").and_then(Value::as_f64).unwrap_or(24.0).round() as i32;
  let (x, y) = if return_edge { 
    match origin_edge.as_deref() {
      Some("left") => (area.0, position.y.clamp(area.1, area.1 + area.3 as i32 - size.height as i32)),
      Some("right") => (area.0 + area.2 as i32 - size.width as i32, position.y.clamp(area.1, area.1 + area.3 as i32 - size.height as i32)),
      Some("top") => (position.x.clamp(area.0, area.0 + area.2 as i32 - size.width as i32), area.1),
      Some("bottom") => (position.x.clamp(area.0, area.0 + area.2 as i32 - size.width as i32), area.1 + area.3 as i32 - size.height as i32),
      _ => (position.x, position.y),
    }
  } else if should_snap { snap_position(position.x, position.y, size.width, size.height, area, distance) } else { (position.x, position.y) };
  if x != position.x || y != position.y {
    window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y))).map_err(|error| error.to_string())?;
  }
  let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
  settings["x"] = Value::from(x);
  settings["y"] = Value::from(y);
  settings["bottomPinned"] = Value::Bool(false);
  let snapshot = settings.clone();
  drop(settings);
  schedule_save(&app, &state);
  let _ = position_speech(&app, &state);
  if let Ok(mut edge) = state.drag_origin_edge.lock() { *edge = None; }
  Ok(snapshot)
}

#[tauri::command]
fn pet_drag_cancel(app: AppHandle, state: State<'_, AppState>, window: Window) -> Result<Value, String> {
  if let Ok(mut active) = state.drag_active.lock() { *active = false; }
  state.drag_started_at.store(0, Ordering::Relaxed);
  if let Ok(mut edge) = state.drag_origin_edge.lock() { *edge = None; }
  let _ = edge_hide_restore(&app, &state, EDGE_HIDE_SETTLE);
  let position = window.outer_position().map_err(|error| error.to_string())?;
  Ok(serde_json::json!({ "x": position.x, "y": position.y }))
}

#[tauri::command]
fn pet_bottom_pin(app: AppHandle, state: State<'_, AppState>, window: Window) -> Result<Value, String> {
  let position = window.outer_position().map_err(|error| error.to_string())?;
  let size = window.outer_size().map_err(|error| error.to_string())?;
  let area = window_work_area(&window)?;
  let (x, y) = bottom_pinned_position(position.x, size, area);
  window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y))).map_err(|error| error.to_string())?;
  let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
  settings["x"] = Value::from(x);
  settings["y"] = Value::from(y);
  settings["bottomPinned"] = Value::Bool(true);
  save_settings(&app, &settings)?;
  drop(settings);
  let _ = position_speech(&app, &state);
  Ok(state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone())
}

#[tauri::command]
fn validate_rects(rects: &[Value], limit: usize) -> Result<(), String> {
  if rects.len() > limit { return Err("点击区域数量过多".into()); }
  for rect in rects {
    let object = rect.as_object().ok_or_else(|| "无效的点击区域".to_string())?;
    for key in ["x", "y", "width", "height"] {
      let value = object.get(key).and_then(Value::as_f64).ok_or_else(|| "无效的点击区域".to_string())?;
      if !value.is_finite() || value.abs() > 4096.0 || (key == "width" || key == "height") && value <= 0.0 { return Err("无效的点击区域".into()); }
    }
  }
  Ok(())
}


#[cfg(target_os = "windows")]
fn clear_native_region(window: &Window) -> Result<(), String> {
  use windows::Win32::Graphics::Gdi::SetWindowRgn;
  let hwnd = window.hwnd().map_err(|error| error.to_string())?;
  if unsafe { SetWindowRgn(hwnd, None, true) } == 0 { return Err("无法恢复窗口区域".into()); }
  Ok(())
}

#[cfg(not(target_os = "windows"))]
fn clear_native_region(_window: &Window) -> Result<(), String> { Ok(()) }

fn reconcile_cursor_events(state: &AppState, window: &Window) -> Result<(), String> {
  let settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let full_overlay = state.overlay_shape.lock().map_err(|_| "覆盖区域状态不可用".to_string())?.as_str() == Some("full");
  window.set_ignore_cursor_events(effective_click_through(&settings, full_overlay)).map_err(|error| error.to_string())
}

#[cfg(test)]
fn logical_to_physical(value: f64, scale: f64) -> i32 {
  (value.max(0.0) * scale.max(0.1)).round() as i32
}

fn apply_direct_native_region(_state: &AppState, window: &Window) -> Result<(), String> {
  // Keep SetWindowRgn out of the rendering path: it clips the whole transparent
  // WebView, so stale hit-test rectangles can expose the desktop at specific positions.
  clear_native_region(window)
}

#[tauri::command]
fn set_pointer_region(state: State<'_, AppState>, window: Window, rects: Vec<Value>) -> Result<(), String> {
  validate_rects(&rects, 512)?;
  *state.pointer_region.lock().map_err(|_| "点击区域状态不可用".to_string())? = rects;
  reconcile_cursor_events(&state, &window)?;
  apply_direct_native_region(&state, &window)
}

#[tauri::command]
fn set_overlay_shape(state: State<'_, AppState>, window: Window, shape: Value) -> Result<(), String> {
  if shape.as_str() == Some("full") || shape.get("mode").and_then(Value::as_str) == Some("rects") {
    edge_hide_restore(&window.app_handle(), &state, EDGE_HIDE_SETTLE);
  }
  if shape.as_str() == Some("full") || shape.as_str() == Some("none") { 
    *state.overlay_shape.lock().map_err(|_| "覆盖区域状态不可用".to_string())? = shape.clone();
    reconcile_cursor_events(&state, &window)?;
    return apply_direct_native_region(&state, &window);
  }
  let object = shape.as_object().ok_or_else(|| "无效的覆盖区域".to_string())?;
  if object.get("mode").and_then(Value::as_str) != Some("rects") { return Err("无效的覆盖区域".into()); }
  let rects = object.get("rects").and_then(Value::as_array).ok_or_else(|| "无效的覆盖区域".to_string())?;
  validate_rects(rects, 64)?;
  *state.overlay_shape.lock().map_err(|_| "覆盖区域状态不可用".to_string())? = shape;
  reconcile_cursor_events(&state, &window)?;
  apply_direct_native_region(&state, &window)
}

#[tauri::command]
async fn choose_avatar(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  choose_asset(&app, &state, "头像", &["png", "jpg", "jpeg", "webp", "gif"]).await
}

#[tauri::command]
fn reset_avatar(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  state.avatar_generation.fetch_add(1, Ordering::AcqRel);
  let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  let app_data = app.path().app_data_dir().map_err(|error| error.to_string())?;
  if let Some(path) = settings.get("avatarPath").and_then(Value::as_str) {
    let candidate = std::path::PathBuf::from(local_asset_path(path));
    if candidate.starts_with(&app_data) {
      let _ = fs::remove_file(candidate);
    }
  }
  settings["avatarPath"] = Value::Null;
  settings = sanitize_settings(settings);
  {
    let mut current = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    *current = settings.clone();
  }
  schedule_save(&app, &state);
  emit_settings(&app, &settings);
  Ok(settings)
}

#[tauri::command]
async fn choose_speech_background(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  choose_asset(&app, &state, "背景图片", &["png", "jpg", "jpeg", "webp", "gif"]).await
}

#[tauri::command]
fn clear_speech_background(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  if let Some(path) = settings.get("speechBackgroundImage").and_then(Value::as_str) {
    let _ = fs::remove_file(std::path::PathBuf::from(local_asset_path(path)));
  }
  settings["speechBackgroundImage"] = Value::Null;
  settings = sanitize_settings(settings);
  {
    let mut current = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    *current = settings.clone();
    schedule_save(&app, &state);
  }
  emit_settings(&app, &settings);
  Ok(settings)
}

#[tauri::command]
async fn choose_speech_font(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  choose_asset(&app, &state, "字体文件", &["ttf", "otf", "woff", "woff2"]).await
}

#[tauri::command]
fn clear_speech_font(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
  let mut settings = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?.clone();
  if let Some(path) = settings.get("speechFontPath").and_then(Value::as_str) {
    let _ = fs::remove_file(std::path::PathBuf::from(local_asset_path(path)));
  }
  settings["speechFontPath"] = Value::Null;
  settings["speechFontName"] = Value::String(String::new());
  settings["speechFontFamily"] = Value::String("Microsoft YaHei UI".into());
  settings = sanitize_settings(settings);
  {
    let mut current = state.settings.lock().map_err(|_| "设置状态不可用".to_string())?;
    *current = settings.clone();
    schedule_save(&app, &state);
  }
  emit_settings(&app, &settings);
  Ok(settings)
}

#[cfg(test)]
mod toolkit_tests {
  use super::*;

  #[test]
  fn parses_crlf_json_response() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"cpuTemperatureC\":55,\"cpuPowerW\":19.5,\"gpuTemperatureC\":43,\"gpuPowerW\":11.5,\"fan1Rpm\":2521,\"fan2Rpm\":2007,\"performanceMode\":\"Performance\",\"extra\":true}";
    let snapshot = parse_toolkit_http_response(response).expect("response should parse");
    assert_eq!(snapshot["connected"], Value::Bool(true));
    assert_eq!(snapshot["cpuTemperatureC"], Value::from(55));
    assert_eq!(snapshot["fan2Rpm"], Value::from(2007));
    assert_eq!(snapshot["performanceMode"], Value::String("Performance".into()));
    assert!(snapshot.get("extra").is_none());
  }

  #[test]
  fn rejects_non_success_status() {
    let error = parse_toolkit_http_response(b"HTTP/1.1 503 Service Unavailable\r\n\r\n{}").unwrap_err();
    assert!(error.contains("HTTP 503"));
  }

  #[test]
  fn rejects_literal_backslash_delimiter() {
    let error = parse_toolkit_http_response(b"HTTP/1.1 200 OK\\r\\n\\r\\n{}").unwrap_err();
    assert!(error.contains("头部结束标记"));
  }

  #[test]
  fn missing_telemetry_is_null() {
    let snapshot = parse_toolkit_http_response(b"HTTP/1.1 200 OK\r\n\r\n{\"performanceMode\":\"Balanced\"}").expect("response should parse");
    assert!(snapshot["cpuTemperatureC"].is_null());
    assert!(snapshot["fan1Rpm"].is_null());
    assert_eq!(snapshot["performanceMode"], Value::String("Balanced".into()));
  }

  #[test]
  fn auto_peek_accepts_windowsill_outer_frame_and_small_drag_overlap() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    let outer_frame = PxRect { x: -16, y: 300, width: 400, height: 400 };
    assert_eq!(edge_hide_edge_for_bounds(outer_frame, work), Some(EdgeHideEdge::Left));

    let overlap = PxRect { x: 1, y: 300, width: 400, height: 400 };
    assert_eq!(edge_hide_edge_for_bounds(overlap, work), Some(EdgeHideEdge::Left));
  }

  #[test]
  fn auto_peek_accepts_all_edges_and_negative_monitor_origins() {
    let work = PxRect { x: -1920, y: -100, width: 1920, height: 1080 };
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -1936, y: 20, width: 400, height: 400 }, work), Some(EdgeHideEdge::Left));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -400, y: 20, width: 400, height: 400 }, work), Some(EdgeHideEdge::Right));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -1200, y: -116, width: 400, height: 400 }, work), Some(EdgeHideEdge::Top));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -1200, y: 580, width: 400, height: 400 }, work), Some(EdgeHideEdge::Bottom));
  }

  #[test]
  fn auto_peek_accepts_windows_dragged_beyond_each_edge() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -160, y: 100, width: 400, height: 400 }, work), Some(EdgeHideEdge::Left));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 1680, y: 100, width: 400, height: 400 }, work), Some(EdgeHideEdge::Right));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 100, y: -160, width: 400, height: 400 }, work), Some(EdgeHideEdge::Top));
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 100, y: 840, width: 400, height: 400 }, work), Some(EdgeHideEdge::Bottom));
  }

  #[test]
  fn auto_peek_rejects_windows_without_work_area_intersection() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: -400, y: 100, width: 400, height: 400 }, work), None);
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 1920, y: 100, width: 400, height: 400 }, work), None);
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 100, y: -400, width: 400, height: 400 }, work), None);
    assert_eq!(edge_hide_edge_for_bounds(PxRect { x: 100, y: 1080, width: 400, height: 400 }, work), None);
  }

  #[test]
  fn auto_peek_normalizes_restore_to_the_selected_edge() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    assert_eq!(edge_hide_normalize_restore(PxRect { x: -16, y: 900, width: 400, height: 400 }, work, EdgeHideEdge::Left).x, 0);
    assert_eq!(edge_hide_normalize_restore(PxRect { x: 1700, y: 900, width: 400, height: 400 }, work, EdgeHideEdge::Right).x, 1520);
    assert_eq!(edge_hide_normalize_restore(PxRect { x: 1800, y: -16, width: 400, height: 400 }, work, EdgeHideEdge::Top).y, 0);
    assert_eq!(edge_hide_normalize_restore(PxRect { x: 1800, y: 840, width: 400, height: 400 }, work, EdgeHideEdge::Bottom).y, 680);
  }

  #[test]
  fn auto_peek_prefers_the_nearest_edge_at_corners() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    let left_closer = PxRect { x: -2, y: -15, width: 400, height: 400 };
    assert_eq!(edge_hide_edge_for_bounds(left_closer, work), Some(EdgeHideEdge::Left));

    let top_closer = PxRect { x: -14, y: -1, width: 400, height: 400 };
    assert_eq!(edge_hide_edge_for_bounds(top_closer, work), Some(EdgeHideEdge::Top));
  }

  #[test]
  fn edge_peek_controller_keeps_restore_session_until_it_completes() {
    let work = PxRect { x: 0, y: 0, width: 1920, height: 1080 };
    let restore = PxRect { x: 0, y: 300, width: 400, height: 400 };
    let hidden = edge_hide_hidden_bounds(restore, work, EdgeHideEdge::Left, 72);
    let mut controller = EdgePeekController::new();
    controller.enter(HiddenSession { edge: EdgeHideEdge::Left, restore, hidden, work_area: work });
    assert!(controller.hidden());
    let revision = controller.revision;

    controller.finish_restore(EDGE_HIDE_SETTLE);
    assert!(!controller.hidden());
    assert!(controller.revision > revision);
    assert!(Instant::now() < controller.suppress_until);
  }

  #[test]
  fn auto_peek_hidden_bounds_preserve_visible_sliver_on_negative_monitor() {
    let work = PxRect { x: -1920, y: -100, width: 1920, height: 1080 };
    let restore = PxRect { x: -1920, y: 20, width: 400, height: 400 };
    let hidden = edge_hide_hidden_bounds(restore, work, EdgeHideEdge::Left, 72);
    assert_eq!(hidden.x, -2248);
    assert_eq!(hidden.y, restore.y);

    let oversized = edge_hide_hidden_bounds(restore, work, EdgeHideEdge::Left, 800);
    assert_eq!(oversized.x, -1920);
  }

  #[test]
  fn avatar_import_mode_defaults_to_transparent() {
    let direct = sanitize_settings(serde_json::json!({ "avatarImportMode": "direct" }));
    let invalid = sanitize_settings(serde_json::json!({ "avatarImportMode": "invalid" }));
    assert_eq!(direct["avatarImportMode"], Value::String("direct".into()));
    assert_eq!(invalid["avatarImportMode"], Value::String("transparent".into()));
  }

  #[test]
  fn rejects_opaque_ui_screenshot_like_avatar() {
    let image = image::RgbaImage::from_pixel(400, 300, image::Rgba([220, 220, 220, 255]));
    assert!(!has_usable_avatar_transparency(&image));
  }

  #[test]
  fn accepts_character_like_avatar_with_transparent_canvas() {
    let mut image = image::RgbaImage::from_pixel(400, 400, image::Rgba([0, 0, 0, 0]));
    for y in 100..350 {
      for x in 125..275 {
        image.put_pixel(x, y, image::Rgba([80, 50, 120, 255]));
      }
    }
    assert!(has_usable_avatar_transparency(&image));
  }

  #[test]
  fn accepts_small_wide_and_tall_character_dimensions() {
    assert!(valid_avatar_dimensions(64, 64));
    assert!(valid_avatar_dimensions(64, 256));
    assert!(valid_avatar_dimensions(256, 64));
    assert!(valid_avatar_dimensions(2048, 8192));
    assert!(valid_avatar_dimensions(8192, 2048));
  }

  #[test]
  fn rejects_extreme_or_unsafe_avatar_dimensions() {
    assert!(!valid_avatar_dimensions(1016, 191));
    assert!(!valid_avatar_dimensions(191, 1016));
    assert!(!valid_avatar_dimensions(63, 256));
    assert!(!valid_avatar_dimensions(8193, 4096));
  }

  #[test]
  fn removes_only_edge_connected_avatar_background() {
    let mut image = image::RgbaImage::from_pixel(7, 7, image::Rgba([255, 255, 255, 255]));
    for y in 1..6 {
      for x in 1..6 {
        image.put_pixel(x, y, image::Rgba([24, 18, 36, 255]));
      }
    }
    image.put_pixel(3, 3, image::Rgba([255, 255, 255, 255]));

    remove_edge_connected_background(&mut image);

    assert_eq!(image.get_pixel(0, 0).0[3], 0);
    assert_eq!(image.get_pixel(6, 6).0[3], 0);
    assert_eq!(image.get_pixel(1, 1).0[3], 255);
    assert_eq!(image.get_pixel(3, 3).0[3], 255);
  }

  #[test]
  fn migrates_legacy_file_urls_to_windows_paths() {
    assert_eq!(local_asset_path("file:///C:/Users/TB Ji/AppData/Roaming/TB/avatar.png"), "C:\\Users\\TB Ji\\AppData\\Roaming\\TB\\avatar.png");
    assert_eq!(local_asset_path(r"C:\Users\TB Ji\AppData\Roaming\TB\avatar.png"), r"C:\Users\TB Ji\AppData\Roaming\TB\avatar.png");
    assert_eq!(local_asset_path("file:///C:/Users/TB%20Ji/avatar.png"), r"C:\Users\TB Ji\avatar.png");
  }

  #[test]
  fn logical_region_coordinates_scale_to_physical_pixels() {
    assert_eq!(logical_to_physical(12.5, 1.5), 19);
    assert_eq!(logical_to_physical(100.0, 1.25), 125);
    assert_eq!(logical_to_physical(-2.0, 1.5), 0);
  }

  #[test]
  fn settings_keep_imported_local_asset_paths() {
    let settings = sanitize_settings(serde_json::json!({
      "avatarPath": "file:///C:/Users/TB%20Ji/AppData/Roaming/TB/avatar.png",
      "speechFontPath": r"C:\Users\TB Ji\AppData\Roaming\TB\speech-font.ttf",
      "speechBackgroundImage": "file:///C:/Users/TB Ji/AppData/Roaming/TB/speech-background.png"
    }));
    assert_eq!(settings["avatarPath"], Value::String(r"C:\Users\TB Ji\AppData\Roaming\TB\avatar.png".into()));
    assert_eq!(settings["speechFontPath"], Value::String(r"C:\Users\TB Ji\AppData\Roaming\TB\speech-font.ttf".into()));
    assert_eq!(settings["speechBackgroundImage"], Value::String(r"C:\Users\TB Ji\AppData\Roaming\TB\speech-background.png".into()));
  }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() { 
  tauri::Builder::default()
    .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
      if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
      }
      if let Some(window) = app.get_webview_window("settings") {
        if window.is_visible().unwrap_or(false) {
          let _ = window.show();
          let _ = window.set_focus();
        }
      }
    }))
    .plugin(tauri_plugin_notification::init())
    .manage(AppState {
      settings: Mutex::new(default_settings()),
      settings_ready: AtomicBool::new(false),
      focus: Mutex::new(serde_json::json!({ "state": "idle", "endAt": null, "remainingSeconds": 0 })),
      edge_hide: Mutex::new(EdgePeekController::new()),
      pointer_region: Mutex::new(Vec::new()),
      overlay_shape: Mutex::new(Value::String("none".into())),
      proximity: Mutex::new(serde_json::json!({ "near": false, "direction": 0, "intensity": 0.0 })),
      idle: Mutex::new(serde_json::json!({ "state": "awake", "snapApplied": false, "snapRestore": null })),
      drag_origin_edge: Mutex::new(None),
      drag_active: Mutex::new(false),
      follow_direction: Mutex::new(0),
      follow_save_at: AtomicU64::new(0),
      drag_started_at: AtomicU64::new(0),
      wander: Mutex::new(serde_json::json!({ "nextAt": 0 })),
      speech_ready: Mutex::new(false),
      pending_speech: Mutex::new(None),
      speech_follow_offset: Mutex::new(None),
      main_renderer_ready: Mutex::new(false),
      wander_generation: AtomicU64::new(0),
      settings_revision: AtomicU64::new(0),
      avatar_generation: AtomicU64::new(0),
    })
    .setup(|app| {
      let state = app.state::<AppState>();
      let mut settings = normalize_runtime_settings(load_settings(&app.handle()));
      let avatar_before_migration = settings.get("avatarPath").cloned();
      migrate_imported_avatar(&app.handle(), &mut settings);
      if settings.get("avatarPath") != avatar_before_migration.as_ref() {
        let _ = save_settings(&app.handle(), &settings);
      }
      *state.settings.lock().expect("settings mutex poisoned") = settings.clone();
      let launch_at_login = settings.get("launchAtLogin").and_then(Value::as_bool).unwrap_or(false);
      thread::spawn(move || {
        if let Err(error) = sync_launch_at_login(launch_at_login) {
          log::warn!("无法同步开机启动项：{error}");
        }
      });
      if let Some(session) = settings.get("focusSession") {
        *state.focus.lock().expect("focus mutex poisoned") = session.clone();
      }
      if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_decorations(false);
        let _ = window.set_shadow(false);
        let _ = window.set_always_on_top(true);
        if let Ok((width, height, x, y)) = main_window_geometry(&window, &settings) {
          let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width, height)));
          let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y)));
          if settings.get("x").and_then(Value::as_i64) != Some(x as i64)
            || settings.get("y").and_then(Value::as_i64) != Some(y as i64) {
            let mut corrected = settings.clone();
            corrected["x"] = Value::from(x);
            corrected["y"] = Value::from(y);
            if let Ok(mut current) = state.settings.lock() { *current = corrected.clone(); }
            schedule_save(&app.handle(), &state);
          }
        }
        let _ = window.set_ignore_cursor_events(effective_click_through(&settings, false));
      }
      if let Some(window) = app.get_webview_window("settings") {
        let width = settings.get("settingsWindowWidth").and_then(Value::as_f64).unwrap_or(620.0).clamp(500.0, 1400.0);
        let height = settings.get("settingsWindowHeight").and_then(Value::as_f64).unwrap_or(760.0).clamp(560.0, 1200.0);
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width.round() as u32, height.round() as u32)));
        if let (Some(x), Some(y)) = (settings.get("settingsWindowX").and_then(Value::as_i64), settings.get("settingsWindowY").and_then(Value::as_i64)) {
          let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x as i32, y as i32)));
        }
      }
      if let Some(window) = app.get_webview_window("speech") {
        let width = settings.get("speechWidth").and_then(Value::as_f64).unwrap_or(300.0).clamp(40.0, 414.0);
        let height = settings.get("speechHeight").and_then(Value::as_f64).unwrap_or(150.0).clamp(28.0, 594.0);
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize::new(width.round() as u32, height.round() as u32)));
        if let (Some(x), Some(y)) = (settings.get("speechX").and_then(Value::as_i64), settings.get("speechY").and_then(Value::as_i64)) {
          let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x as i32, y as i32)));
        }
      }
      let initial_settings = state.settings.lock().map(|value| value.clone()).unwrap_or(settings.clone());
      publish_initial_settings(&state);
      emit_settings(&app.handle(), &initial_settings);
      let menu = build_tray_menu(&app.handle()).map_err(|error| error.to_string())?;
      app.on_menu_event(|app, event| handle_context_menu_event(app, &event));
      let focus_app = app.handle().clone();
      thread::spawn(move || {
        let mut toolkit_ticks = 0u8;
        let mut interaction_ticks = 0u8;
        let mut follow_elapsed = Duration::ZERO;
        let mut next_edge_hide = Instant::now();
        let scheduler_step = Duration::from_millis(8);
        loop {
          let follow = focus_app.state::<AppState>().settings.lock().ok().and_then(|settings| settings.get("followMouse").and_then(Value::as_bool)).unwrap_or(false);
          if follow {
            thread::sleep(scheduler_step);
            follow_elapsed += scheduler_step;
            let interval = focus_app.state::<AppState>().settings.lock().ok()
              .and_then(|settings| settings.get("followMouseIntervalMs").and_then(Value::as_f64))
              .unwrap_or(16.0).clamp(1.0, 100.0);
            if follow_elapsed >= Duration::from_secs_f64(interval / 1000.0) {
              follow_elapsed = Duration::ZERO;
              follow_mouse_tick(&focus_app);
            }
          } else {
            follow_elapsed = Duration::ZERO;
            thread::sleep(Duration::from_millis(50));
          }
          if Instant::now() >= next_edge_hide {
            next_edge_hide = Instant::now() + EDGE_HIDE_TICK;
            edge_hide_tick(&focus_app);
          }
          interaction_ticks = interaction_ticks.wrapping_add(1);
          if interaction_ticks >= if follow { 7 } else { 1 } { 
            interaction_ticks = 0;
            tick_focus(&focus_app);
            interaction_tick(&focus_app);
            wander_tick(&focus_app);
            toolkit_ticks = toolkit_ticks.wrapping_add(1);
            if toolkit_ticks >= if follow { 36 } else { 40 } {
              toolkit_ticks = 0;
              let app_for_toolkit = focus_app.clone();
              thread::spawn(move || toolkit_tick(&app_for_toolkit));
            }
          }
        }
      });
      TrayIconBuilder::with_id("tb-pet-tray")
        .menu(&menu)
        .tooltip("TB 姬桌宠")
        .on_tray_icon_event(|tray, event| {
          if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            if let Some(window) = tray.app_handle().get_webview_window("main") {
              let visible = window.is_visible().unwrap_or(false);
              let _ = if visible { window.hide() } else { window.show() };
            }
          }
        })
        .build(app)?;
      Ok(())
    })
    .invoke_handler(tauri::generate_handler![
      settings_get,
      settings_initial_ready,
      settings_update,
      avatar_url,
      open_settings,
      close_settings,
      show_speech,
      speech_ready,
      pet_renderer_ready,
      pet_drag_start,
      pet_move_by,
      speech_move_by,
      focus_get,
      focus_action,
      recycle_paths,
      show_menu,
      pet_activity,
      pet_drag_end,
      pet_drag_cancel,
      pet_bottom_pin,
      set_pointer_region,
      set_overlay_shape,
      choose_avatar,
      reset_avatar,
      choose_speech_background,
      clear_speech_background,
      choose_speech_font,
      clear_speech_font,
      toolkit_status
    ])
    .on_window_event(|window, event| {
      match event {
        WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
          api.prevent_close();
          let _ = window.hide();
        }
        WindowEvent::CloseRequested { api, .. } if window.label() == "settings" => {
          api.prevent_close();
          let _ = hide_settings_window(&window.app_handle());
        }
        WindowEvent::Moved(position) if window.label() == "main" => {
          let state = window.app_handle().state::<AppState>();
          let settings = state.settings.lock().ok().map(|value| value.clone());
          let drag_active = state.drag_active.lock().ok().map(|value| *value).unwrap_or(false);
          let hidden = state.edge_hide.lock().ok().map(|value| value.hidden()).unwrap_or(false);
          let follow = settings.as_ref().and_then(|value| value.get("followMouse").and_then(Value::as_bool)).unwrap_or(false);
          let pinned = settings.as_ref().and_then(|value| value.get("bottomPinned").and_then(Value::as_bool)).unwrap_or(false);
          let idle_snap = state.idle.lock().ok().and_then(|value| value.get("snapApplied").and_then(Value::as_bool)).unwrap_or(false);
          let wander = state.wander.lock().ok().and_then(|value| value.get("active").and_then(Value::as_bool)).unwrap_or(false);
          if !follow && !pinned && !drag_active && !hidden && !idle_snap && !wander { 
            if let Ok(mut current) = state.settings.lock() {
              current["x"] = Value::from(position.x);
              current["y"] = Value::from(position.y);
              schedule_save(&window.app_handle(), &state);
            }
            let _ = position_speech(&window.app_handle(), &state);
          }
        }
        WindowEvent::Moved(position) if window.label() == "settings" => {
          let state = window.app_handle().state::<AppState>();
          {
            if let Ok(mut settings) = state.settings.lock() {
              settings["settingsWindowX"] = Value::from(position.x);
              settings["settingsWindowY"] = Value::from(position.y);
              schedule_save(&window.app_handle(), &state);
            }
          };
        }
        WindowEvent::Resized(size) if window.label() == "settings" => {
          let state = window.app_handle().state::<AppState>();
          {
            if let Ok(mut settings) = state.settings.lock() {
              settings["settingsWindowWidth"] = Value::from(size.width);
              settings["settingsWindowHeight"] = Value::from(size.height);
              schedule_save(&window.app_handle(), &state);
            }
          };
        }
        WindowEvent::DragDrop(event) if window.label() == "main" => {
          if let DragDropEvent::Drop { paths, .. } = event {
            let payload = serde_json::json!({ "paths": paths });
            let _ = window.emit("pet:native-drop", payload);
          }
        }
        _ => {}
      }
    })
    .run(tauri::generate_context!())
    .expect("error while running Tauri application");
}
