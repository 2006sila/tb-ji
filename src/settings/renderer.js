const controls = {
  scale: document.querySelector('#scale'),
  petSizeLocked: document.querySelector('#pet-size-locked'),
  mirrorOnMove: document.querySelector('#mirror-on-move'),
  squashStrength: document.querySelector('#squash-strength'),
  pressEffectMode: document.querySelector('#press-effect-mode'),
  pressSquashEnabled: document.querySelector('#press-squash-enabled'),
  pressSquashCount: document.querySelector('#press-squash-count'),
  pressSquashSpeed: document.querySelector('#press-squash-speed'),
  pressSquashHold: document.querySelector('#press-squash-hold'),
  pressWobbleEnabled: document.querySelector('#press-wobble-enabled'),
  pressWobbleCount: document.querySelector('#press-wobble-count'),
  pressWobbleSpeed: document.querySelector('#press-wobble-speed'),
  pressComboSpeed: document.querySelector('#press-combo-speed'),
  pressRandomEnabled: document.querySelector('#press-random-enabled'),
  pressRandomCountEnabled: document.querySelector('#press-random-count-enabled'),
  speechBackground: document.querySelector('#speech-background'),
  speechTextColor: document.querySelector('#speech-text-color'),
  speechFontFamily: document.querySelector('#speech-font-family'),
  speechOpacity: document.querySelector('#speech-opacity'),
  chooseSpeechBackground: document.querySelector('#choose-speech-background'),
  clearSpeechBackground: document.querySelector('#clear-speech-background'),
  chooseSpeechFont: document.querySelector('#choose-speech-font'),
  clearSpeechFont: document.querySelector('#clear-speech-font'),
  speechFontName: document.querySelector('#speech-font-name'),
  speechBackgroundName: document.querySelector('#speech-background-name'),
  speechFollowPet: document.querySelector('#speech-follow-pet'),
  speechTextX: document.querySelector('#speech-text-x'),
  speechTextY: document.querySelector('#speech-text-y'),
  speechWidth: document.querySelector('#speech-width'),
  speechHeight: document.querySelector('#speech-height'),
  speechSizeLocked: document.querySelector('#speech-size-locked'),
  speechPositionLocked: document.querySelector('#speech-position-locked'),
  chooseAvatar: document.querySelector('#choose-avatar'),
  resetAvatar: document.querySelector('#reset-avatar'),
  avatarImportDirect: document.querySelector('#avatar-import-direct'),
  avatarName: document.querySelector('#avatar-name'),
  speechEnabled: document.querySelector('#speech-enabled'),
  speechAlwaysVisible: document.querySelector('#speech-always-visible'),
  speechIntervalMinutes: document.querySelector('#speech-interval'),
  customLines: document.querySelector('#custom-lines'),
  pressSquashLines: document.querySelector('#press-squash-lines'),
  bottomPinned: document.querySelector('#bottom-pinned'),
  settingsButtonHidden: document.querySelector('#settings-button-hidden'),
  autoPeekEnabled: document.querySelector('#auto-peek-enabled'),
  peekVisiblePixels: document.querySelector('#peek-visible-pixels'),
  peekTriggerDistance: document.querySelector('#peek-trigger-distance'),
  proximityReactionEnabled: document.querySelector('#proximity-reaction-enabled'),
  proximityReactionDistance: document.querySelector('#proximity-reaction-distance'),
  proximityReactionMode: document.querySelector('#proximity-reaction-mode'),
  proximityReactionAmplitude: document.querySelector('#proximity-reaction-amplitude'),
  clickThrough: document.querySelector('#click-through'),
  edgeSnapEnabled: document.querySelector('#edge-snap-enabled'),
  edgeSnapDistance: document.querySelector('#edge-snap-distance'),
  dragReturnToEdgeEnabled: document.querySelector('#drag-return-to-edge-enabled'),
  idleStateEnabled: document.querySelector('#idle-state-enabled'),
  idleDelay: document.querySelector('#idle-delay'),
  sleepDelay: document.querySelector('#sleep-delay'),
  idleSnapEnabled: document.querySelector('#idle-snap-enabled'),
  idleWakeOnInput: document.querySelector('#idle-wake-on-input'),
  wanderEnabled: document.querySelector('#wander-enabled'),
  wanderMode: document.querySelector('#wander-mode'),
  wanderEdgeMode: document.querySelector('#wander-edge-mode'),
  wanderMinDelay: document.querySelector('#wander-min-delay'),
  wanderMaxDelay: document.querySelector('#wander-max-delay'),
  wanderDistance: document.querySelector('#wander-distance'),
  wanderContinuousEnabled: document.querySelector('#wander-continuous-enabled'),
  wanderContinuousDuration: document.querySelector('#wander-continuous-duration'),
  wanderMoveDuration: document.querySelector('#wander-move-duration'),
  wanderPause: document.querySelector('#wander-pause'),
  followMouseInterval: document.querySelector('#follow-mouse-interval'),
  focusTimerEnabled: document.querySelector('#focus-timer-enabled'),
  focusDuration: document.querySelector('#focus-duration'),
  breakDuration: document.querySelector('#break-duration'),
  focusNotifyWindows: document.querySelector('#focus-notify-windows'),
  focusStatusLabel: document.querySelector('#focus-status-label'),
  focusRemaining: document.querySelector('#focus-remaining'),
  focusStart: document.querySelector('#focus-start'),
  focusPause: document.querySelector('#focus-pause'),
  focusStop: document.querySelector('#focus-stop'),
  recycleDropEnabled: document.querySelector('#recycle-drop-enabled'),
  recycleDropSkipConfirmation: document.querySelector('#recycle-drop-skip-confirmation'),
  launchAtLogin: document.querySelector('#launch-at-login'),
  toolkitEnabled: document.querySelector('#toolkit-enabled'),
  toolkitPort: document.querySelector('#toolkit-port'),
  saveSettings: document.querySelector('#save-settings'),
};
const toolkitFields = {
  status: document.querySelector('#toolkit-status'),
  cpuTemperature: document.querySelector('#toolkit-cpu-temperature'),
  cpuPower: document.querySelector('#toolkit-cpu-power'),
  gpuTemperature: document.querySelector('#toolkit-gpu-temperature'),
  gpuPower: document.querySelector('#toolkit-gpu-power'),
  fan1: document.querySelector('#toolkit-fan-1'),
  fan2: document.querySelector('#toolkit-fan-2'),
  mode: document.querySelector('#toolkit-mode'),
};
function applyToolkitStatus(snapshot) {
  const value = snapshot && typeof snapshot === 'object' ? snapshot : {};
  const connected = value.connected === true;
  const disabled = value.disabled === true;
  const error = typeof value.error === 'string' && value.error.trim() ? value.error.trim() : null;
  toolkitFields.status.textContent = disabled ? 'ThinkBookToolkit 已禁用' : connected ? '已连接' : error ? `ThinkBookToolkit 未连接：${error}` : 'ThinkBookToolkit 未连接';
  const telemetry = key => connected && value[key] !== undefined && value[key] !== null ? value[key] : '--';
  const withUnit = (key, unit) => {
    const raw = telemetry(key);
    if (raw === '--') return raw;
    const numeric = Number(raw);
    return `${Number.isFinite(numeric) ? Math.round(numeric) : raw} ${unit}`;
  };
  toolkitFields.cpuTemperature.textContent = withUnit('cpuTemperatureC', '°C');
  toolkitFields.cpuPower.textContent = withUnit('cpuPowerW', 'W');
  toolkitFields.gpuTemperature.textContent = withUnit('gpuTemperatureC', '°C');
  toolkitFields.gpuPower.textContent = withUnit('gpuPowerW', 'W');
  toolkitFields.fan1.textContent = withUnit('fan1Rpm', 'RPM');
  toolkitFields.fan2.textContent = withUnit('fan2Rpm', 'RPM');
  toolkitFields.mode.textContent = telemetry('performanceMode');
}

const CUSTOM_WANDER_MODES = new Set(['custom1', 'custom2', 'custom3', 'custom']);

function activeWanderProfile(settings, mode = settings.wanderMode) {
  if (CUSTOM_WANDER_MODES.has(mode)) {
    return settings.wanderCustomProfiles?.[mode === 'custom' ? 'custom1' : mode] || {
      minDelaySeconds: settings.wanderMinDelaySeconds,
      maxDelaySeconds: settings.wanderMaxDelaySeconds,
      distancePx: settings.wanderDistancePx,
      edgeMode: settings.wanderEdgeMode,
      continuousEnabled: settings.wanderContinuousEnabled,
      continuousDurationSeconds: settings.wanderContinuousDurationSeconds,
      moveDurationSeconds: settings.wanderMoveDurationSeconds,
      pauseSeconds: settings.wanderPauseSeconds,
    };
  }
  return settings;
}

function wanderProfilePatch(fields = {}) {
  const mode = controls.wanderMode.value;
  const patch = { ...fields };
  if (CUSTOM_WANDER_MODES.has(mode)) {
    const id = mode === 'custom' ? 'custom1' : mode;
    const profiles = structuredClone(latestSettings.wanderCustomProfiles || {});
    profiles[id] = {
      ...activeWanderProfile(latestSettings, id),
      minDelaySeconds: Number(controls.wanderMinDelay.value),
      maxDelaySeconds: Number(controls.wanderMaxDelay.value),
      distancePx: Number(controls.wanderDistance.value),
      edgeMode: controls.wanderEdgeMode.value,
      continuousEnabled: controls.wanderContinuousEnabled.checked,
      continuousDurationSeconds: Number(controls.wanderContinuousDuration.value),
      moveDurationSeconds: Number(controls.wanderMoveDuration.value),
      pauseSeconds: Number(controls.wanderPause.value),
      ...fields,
    };
    patch.wanderCustomProfiles = profiles;
  }
  return patch;
}

const sectionTitles = {
  welcome: '欢迎',
  appearance: '外观',
  press: '按压效果',
  speech: '对话框',
  lines: '台词',
  desktop: '桌面行为',
  'idle-wander': '空闲与巡游',
  focus: '专注计时',
  recycle: '文件回收',
  system: '系统',
};

const focusStateLabels = { idle: '未开始', focusing: '专注中', paused: '已暂停', decision: '等待选择', breaking: '休息中' };
function formatFocusTime(seconds) {
  const value = Math.max(0, Math.round(seconds || 0));
  return `${String(Math.floor(value / 60)).padStart(2, '0')}:${String(value % 60).padStart(2, '0')}`;
}
function applyFocusState(state = {}) {
  controls.focusStatusLabel.textContent = focusStateLabels[state.state] || '未开始';
  controls.focusRemaining.textContent = formatFocusTime(state.remainingSeconds);
  const running = ['focusing', 'breaking'].includes(state.state);
  controls.focusStart.disabled = !latestSettings?.focusTimerEnabled || running || state.state === 'decision';
  controls.focusPause.disabled = !['focusing', 'paused'].includes(state.state);
  controls.focusPause.textContent = state.state === 'paused' ? '继续' : '暂停';
  controls.focusStop.disabled = state.state === 'idle';
}

const status = document.querySelector('#status');
let latestSettings;
let liveUpdateTimer;
let liveUpdatePatch = {};
let liveUpdateInFlight = false;
let liveUpdateNeedsFlush = false;

function showStatus(message, persistent = false) {
  status.textContent = message;
  status.hidden = false;
  clearTimeout(showStatus.timer);
  if (!persistent) showStatus.timer = setTimeout(() => { status.hidden = true; }, 3600);
}

function setOutput(id, value, suffix = '') {
  const output = document.querySelector(id);
  if (output) output.textContent = `${value}${suffix}`;
}

function queueLiveUpdate(patch, immediate = false) {
  liveUpdatePatch = { ...liveUpdatePatch, ...patch };
  clearTimeout(liveUpdateTimer);
  if (immediate) {
    liveUpdateNeedsFlush = true;
    flushLiveUpdate();
  } else {
    liveUpdateTimer = setTimeout(() => {
      liveUpdateNeedsFlush = true;
      flushLiveUpdate();
    }, 40);
  }
}

async function flushLiveUpdate() {
  if (liveUpdateInFlight) return;
  const patch = liveUpdatePatch;
  liveUpdatePatch = {};
  liveUpdateTimer = undefined;
  liveUpdateNeedsFlush = false;
  if (!Object.keys(patch).length) return;
  liveUpdateInFlight = true;
  try {
    applySettings(await window.tbPet.updateSettings(patch));
  } catch (error) {
    showStatus(`即时应用失败：${error.message || '请稍后重试。'}`);
  } finally {
    liveUpdateInFlight = false;
    if (liveUpdateNeedsFlush || Object.keys(liveUpdatePatch).length) flushLiveUpdate();
  }
}

function applySettings(settings) {
  latestSettings = settings;
  controls.scale.value = settings.scale;
  controls.scale.disabled = settings.petSizeLocked;
  controls.petSizeLocked.checked = settings.petSizeLocked;
  controls.mirrorOnMove.checked = settings.mirrorOnMove;
  controls.squashStrength.value = settings.squashStrength;
  controls.pressEffectMode.value = settings.pressEffectMode;
  controls.pressSquashEnabled.checked = settings.pressSquashEnabled;
  controls.pressSquashSpeed.value = settings.pressSquashSpeed;
  controls.pressSquashCount.value = settings.pressSquashCount;
  controls.pressSquashHold.checked = settings.pressSquashHold;
  controls.pressWobbleEnabled.checked = settings.pressWobbleEnabled;
  controls.pressWobbleCount.value = settings.pressWobbleCount;
  controls.pressWobbleSpeed.value = settings.pressWobbleSpeed;
  controls.pressComboSpeed.value = settings.pressComboSpeed;
  controls.pressRandomEnabled.checked = settings.pressRandomEnabled;
  controls.pressRandomCountEnabled.checked = settings.pressRandomCountEnabled;
  controls.speechBackground.value = settings.speechBackground;
  controls.speechTextColor.value = settings.speechTextColor;
  controls.speechFontFamily.value = settings.speechFontPath ? 'Microsoft YaHei UI' : settings.speechFontFamily;
  controls.speechFontFamily.disabled = Boolean(settings.speechFontPath);
  controls.speechOpacity.value = settings.speechOpacity;
  controls.speechBackgroundName.textContent = settings.speechBackgroundImage ? '已使用背景图片' : '使用纯色背景';
  controls.speechFontName.textContent = settings.speechFontName ? `已导入：${settings.speechFontName}；清除后可选择系统字体` : '使用系统字体';
  controls.speechFollowPet.checked = settings.speechFollowPet;
  controls.speechTextX.value = settings.speechTextX;
  controls.speechTextY.value = settings.speechTextY;
  controls.speechWidth.value = settings.speechWidth;
  controls.speechHeight.value = settings.speechHeight;
  controls.speechSizeLocked.checked = settings.speechSizeLocked;
  controls.speechWidth.disabled = settings.speechSizeLocked;
  controls.speechHeight.disabled = settings.speechSizeLocked;
  controls.speechPositionLocked.checked = settings.speechPositionLocked;
  controls.avatarName.textContent = settings.avatarPath ? '已使用自定义图片' : '使用内置 TB 姬';
  controls.avatarImportDirect.checked = settings.avatarImportMode === 'direct';
  controls.speechEnabled.checked = settings.speechEnabled;
  controls.speechAlwaysVisible.checked = settings.speechAlwaysVisible;
  controls.speechIntervalMinutes.value = settings.speechIntervalMinutes;
  if (document.activeElement !== controls.customLines) {
    controls.customLines.value = settings.customLines.join('\n');
  }
  if (document.activeElement !== controls.pressSquashLines) {
    controls.pressSquashLines.value = settings.pressSquashLines.join('\n');
  }
  controls.bottomPinned.checked = settings.bottomPinned;
  controls.settingsButtonHidden.checked = settings.settingsButtonHidden;
  controls.autoPeekEnabled.checked = settings.autoPeekEnabled;
  controls.peekVisiblePixels.value = settings.peekVisiblePixels;
  controls.peekTriggerDistance.value = settings.peekTriggerDistance;
  controls.proximityReactionEnabled.checked = settings.proximityReactionEnabled;
  controls.proximityReactionDistance.value = settings.proximityReactionDistance;
  controls.proximityReactionMode.value = settings.proximityReactionMode;
  controls.proximityReactionAmplitude.value = settings.proximityReactionAmplitude;
  setOutput('#proximity-reaction-amplitude-value', settings.proximityReactionAmplitude, '%');
  setOutput('#peek-visible-pixels-value', settings.peekVisiblePixels, ' px');
  setOutput('#peek-trigger-distance-value', settings.peekTriggerDistance, ' px');
  setOutput('#proximity-reaction-distance-value', settings.proximityReactionDistance, ' px');
  controls.clickThrough.checked = settings.clickThrough;
  controls.edgeSnapEnabled.checked = settings.edgeSnapEnabled;
  controls.dragReturnToEdgeEnabled.checked = settings.dragReturnToEdgeEnabled;
  controls.edgeSnapDistance.value = settings.edgeSnapDistance;
  setOutput('#edge-snap-distance-value', settings.edgeSnapDistance, ' px');
  controls.idleStateEnabled.checked = settings.idleStateEnabled;
  controls.idleDelay.value = settings.idleDelaySeconds;
  controls.sleepDelay.value = settings.sleepDelaySeconds;
  controls.idleSnapEnabled.checked = settings.idleSnapEnabled;
  controls.idleWakeOnInput.checked = settings.idleWakeOnInput;
  controls.wanderEnabled.checked = settings.wanderEnabled;
  controls.wanderMode.value = ['custom1', 'custom2', 'custom3', 'custom', 'quiet', 'occasional', 'active'].includes(settings.wanderMode)
    ? settings.wanderMode
    : 'occasional';
  const wanderProfile = activeWanderProfile(settings);
  controls.wanderEdgeMode.value = wanderProfile.edgeMode;
  controls.wanderMinDelay.value = wanderProfile.minDelaySeconds;
  controls.wanderMaxDelay.value = wanderProfile.maxDelaySeconds;
  controls.wanderDistance.value = wanderProfile.distancePx;
  controls.wanderContinuousEnabled.checked = wanderProfile.continuousEnabled;
  controls.wanderContinuousDuration.value = String(wanderProfile.continuousDurationSeconds);
  controls.wanderMoveDuration.value = wanderProfile.moveDurationSeconds;
  controls.wanderPause.value = wanderProfile.pauseSeconds;
  const wanderDisabled = !settings.wanderEnabled;
  const customWanderDisabled = wanderDisabled || !CUSTOM_WANDER_MODES.has(settings.wanderMode);
  const continuousDisabled = wanderDisabled || !wanderProfile.continuousEnabled;
  for (const control of [controls.idleDelay, controls.sleepDelay, controls.idleSnapEnabled, controls.idleWakeOnInput]) control.disabled = !settings.idleStateEnabled;
  for (const control of [controls.wanderMode, controls.wanderEdgeMode, controls.wanderContinuousEnabled]) control.disabled = wanderDisabled;
  for (const control of [controls.wanderMinDelay, controls.wanderMaxDelay, controls.wanderDistance]) control.disabled = customWanderDisabled;
  controls.wanderContinuousDuration.disabled = continuousDisabled;
  controls.wanderMoveDuration.disabled = continuousDisabled || !CUSTOM_WANDER_MODES.has(settings.wanderMode);
  controls.wanderPause.disabled = continuousDisabled;
  setOutput('#idle-delay-value', settings.idleDelaySeconds, ' 秒');
  setOutput('#sleep-delay-value', settings.sleepDelaySeconds, ' 秒');
  setOutput('#wander-min-delay-value', wanderProfile.minDelaySeconds, ' 秒');
  setOutput('#wander-max-delay-value', wanderProfile.maxDelaySeconds, ' 秒');
  setOutput('#wander-distance-value', wanderProfile.distancePx, ' px');
  setOutput('#wander-move-duration-value', wanderProfile.moveDurationSeconds, ' 秒');
  setOutput('#wander-pause-value', wanderProfile.pauseSeconds, ' 秒');
  controls.followMouseInterval.value = settings.followMouseIntervalMs;
  setOutput('#follow-interval-value', settings.followMouseIntervalMs, ' ms');
  controls.recycleDropEnabled.checked = settings.recycleDropEnabled;
  controls.recycleDropSkipConfirmation.checked = settings.recycleDropSkipConfirmation;
  controls.launchAtLogin.checked = settings.launchAtLogin;
  controls.toolkitEnabled.checked = settings.toolkitEnabled;
  controls.toolkitPort.value = settings.toolkitPort;
  controls.toolkitPort.disabled = !settings.toolkitEnabled;
  controls.focusTimerEnabled.checked = settings.focusTimerEnabled;
  controls.focusDuration.value = settings.focusDurationMinutes;
  controls.breakDuration.value = settings.breakDurationMinutes;
  controls.focusNotifyWindows.checked = settings.focusNotifyWindows;
  controls.focusDuration.disabled = !settings.focusTimerEnabled;
  controls.breakDuration.disabled = !settings.focusTimerEnabled;
  controls.focusNotifyWindows.disabled = !settings.focusTimerEnabled;
  setOutput('#focus-duration-value', settings.focusDurationMinutes, ' 分钟');
  setOutput('#break-duration-value', settings.breakDurationMinutes, ' 分钟');
  setOutput('#scale-value', Number(settings.scale).toFixed(2));
  setOutput('#squash-value', settings.squashStrength, '%');
  setOutput('#press-squash-count-value', settings.pressSquashCount, ' 次');
  setOutput('#press-squash-speed-value', settings.pressSquashSpeed, 'x');
  setOutput('#press-wobble-count-value', settings.pressWobbleCount, ' 次');
  setOutput('#press-wobble-speed-value', settings.pressWobbleSpeed, 'x');
  setOutput('#press-combo-speed-value', settings.pressComboSpeed, 'x');
  setOutput('#speech-opacity-value', Math.round(settings.speechOpacity * 100), '%');
  setOutput('#speech-width-value', settings.speechWidth, ' px');
  setOutput('#speech-height-value', settings.speechHeight, ' px');
  setOutput('#speech-text-x-value', settings.speechTextX, ' px');
  setOutput('#speech-text-y-value', settings.speechTextY, ' px');
}

async function saveSettings() {
  controls.saveSettings.disabled = true;
  try {
    await window.tbPet.updateSettings({
      scale: Number(controls.scale.value),
      petSizeLocked: controls.petSizeLocked.checked,
      mirrorOnMove: controls.mirrorOnMove.checked,
      avatarImportMode: controls.avatarImportDirect.checked ? 'direct' : 'transparent',
      squashStrength: Number(controls.squashStrength.value),
      pressEffectMode: controls.pressEffectMode.value,
      pressSquashEnabled: controls.pressSquashEnabled.checked,
      pressSquashSpeed: Number(controls.pressSquashSpeed.value),
      pressSquashCount: Number(controls.pressSquashCount.value),
      pressSquashHold: controls.pressSquashHold.checked,
      pressWobbleEnabled: controls.pressWobbleEnabled.checked,
      pressWobbleCount: Number(controls.pressWobbleCount.value),
      pressWobbleSpeed: Number(controls.pressWobbleSpeed.value),
      pressComboSpeed: Number(controls.pressComboSpeed.value),
      pressRandomEnabled: controls.pressRandomEnabled.checked,
      pressRandomCountEnabled: controls.pressRandomCountEnabled.checked,
      speechBackground: controls.speechBackground.value,
      speechTextColor: controls.speechTextColor.value,
      speechFontFamily: latestSettings.speechFontPath ? 'TBImportedFont' : controls.speechFontFamily.value,
      speechOpacity: Number(controls.speechOpacity.value),
      speechFollowPet: controls.speechFollowPet.checked,
      speechTextX: Number(controls.speechTextX.value),
      speechTextY: Number(controls.speechTextY.value),
      speechWidth: Number(controls.speechWidth.value),
      speechHeight: Number(controls.speechHeight.value),
      speechSizeLocked: controls.speechSizeLocked.checked,
      speechPositionLocked: controls.speechPositionLocked.checked,
      speechEnabled: controls.speechEnabled.checked,
      speechAlwaysVisible: controls.speechAlwaysVisible.checked,
      speechIntervalMinutes: Number(controls.speechIntervalMinutes.value),
      customLines: controls.customLines.value.split('\n'),
      pressSquashLines: controls.pressSquashLines.value.split('\n'),
      bottomPinned: controls.bottomPinned.checked,
      settingsButtonHidden: controls.settingsButtonHidden.checked,
      autoPeekEnabled: controls.autoPeekEnabled.checked,
      peekVisiblePixels: Number(controls.peekVisiblePixels.value),
      peekTriggerDistance: Number(controls.peekTriggerDistance.value),
      proximityReactionEnabled: controls.proximityReactionEnabled.checked,
      proximityReactionDistance: Number(controls.proximityReactionDistance.value),
      proximityReactionMode: controls.proximityReactionMode.value,
      proximityReactionAmplitude: Number(controls.proximityReactionAmplitude.value),
      clickThrough: controls.clickThrough.checked,
      edgeSnapEnabled: controls.edgeSnapEnabled.checked,
      edgeSnapDistance: Number(controls.edgeSnapDistance.value),
      dragReturnToEdgeEnabled: controls.dragReturnToEdgeEnabled.checked,
      idleStateEnabled: controls.idleStateEnabled.checked,
      idleDelaySeconds: Number(controls.idleDelay.value),
      sleepDelaySeconds: Number(controls.sleepDelay.value),
      idleSnapEnabled: controls.idleSnapEnabled.checked,
      idleWakeOnInput: controls.idleWakeOnInput.checked,
      wanderEnabled: controls.wanderEnabled.checked,
      wanderMode: controls.wanderMode.value,
      ...wanderProfilePatch({
        wanderEdgeMode: controls.wanderEdgeMode.value,
        wanderMinDelaySeconds: Number(controls.wanderMinDelay.value),
        wanderMaxDelaySeconds: Number(controls.wanderMaxDelay.value),
        wanderDistancePx: Number(controls.wanderDistance.value),
        wanderContinuousEnabled: controls.wanderContinuousEnabled.checked,
        wanderContinuousDurationSeconds: Number(controls.wanderContinuousDuration.value),
        wanderMoveDurationSeconds: Number(controls.wanderMoveDuration.value),
        wanderPauseSeconds: Number(controls.wanderPause.value),
      }),
      followMouseIntervalMs: Number(controls.followMouseInterval.value),
      recycleDropEnabled: controls.recycleDropEnabled.checked,
      recycleDropSkipConfirmation: controls.recycleDropSkipConfirmation.checked,
      launchAtLogin: controls.launchAtLogin.checked,
      toolkitEnabled: controls.toolkitEnabled.checked,
      toolkitPort: Number(controls.toolkitPort.value),
      focusTimerEnabled: controls.focusTimerEnabled.checked,
      focusDurationMinutes: Number(controls.focusDuration.value),
      breakDurationMinutes: Number(controls.breakDuration.value),
      focusNotifyWindows: controls.focusNotifyWindows.checked,
    });
    window.tbPet.closeSettings();
  } catch (error) {
    showStatus(`保存失败：${error.message || '请稍后重试。'}`);
  } finally {
    controls.saveSettings.disabled = false;
  }
}

function selectSection(section) {
  const selected = sectionTitles[section] ? section : 'welcome';
  document.querySelectorAll('.nav-item').forEach(button => {
    const active = button.dataset.section === selected;
    button.classList.toggle('active', active);
    button.setAttribute('aria-current', active ? 'page' : 'false');
  });
  document.querySelectorAll('.settings-section').forEach(panel => panel.classList.toggle('active', panel.dataset.panel === selected));
  document.querySelector('#section-title').textContent = sectionTitles[selected];
}

document.querySelectorAll('.nav-item').forEach(button => button.addEventListener('click', () => selectSection(button.dataset.section)));
document.querySelectorAll('[data-jump]').forEach(button => button.addEventListener('click', () => selectSection(button.dataset.jump)));

for (const id of ['scale', 'squash-strength', 'press-squash-count', 'press-squash-speed', 'press-wobble-count', 'press-wobble-speed', 'press-combo-speed', 'speech-opacity', 'speech-text-x', 'speech-text-y', 'speech-width', 'speech-height']) {
  const element = document.querySelector(`#${id}`);
  element.addEventListener('input', () => {
    const suffix = id === 'scale' ? '' : id === 'speech-opacity' ? '%' : id === 'squash-strength' ? '%' : ['press-squash-count', 'press-wobble-count'].includes(id) ? ' 次' : ['press-squash-speed', 'press-wobble-speed', 'press-combo-speed'].includes(id) ? 'x' : ' px';
    const value = id === 'speech-opacity' ? Math.round(Number(element.value) * 100) : id === 'scale' ? Number(element.value).toFixed(2) : element.value;
    setOutput(`#${id}-value`, value, suffix);
    const liveFields = {
      'speech-opacity': 'speechOpacity',
      'press-squash-count': 'pressSquashCount',
      'press-squash-speed': 'pressSquashSpeed',
      'press-wobble-count': 'pressWobbleCount',
      'press-wobble-speed': 'pressWobbleSpeed',
      'press-combo-speed': 'pressComboSpeed',
      'speech-text-x': 'speechTextX',
      'speech-text-y': 'speechTextY',
      'speech-width': 'speechWidth',
      'speech-height': 'speechHeight',
    };
    const field = liveFields[id];
    if (field && !(controls.speechSizeLocked.checked && (field === 'speechWidth' || field === 'speechHeight'))) {
      queueLiveUpdate({ [field]: Number(element.value) });
    }
  });
  if (id.startsWith('speech-')) element.addEventListener('change', () => flushLiveUpdate());
}
controls.edgeSnapEnabled.addEventListener('change', () => queueLiveUpdate({ edgeSnapEnabled: controls.edgeSnapEnabled.checked }, true));
controls.dragReturnToEdgeEnabled.addEventListener('change', () => queueLiveUpdate({ dragReturnToEdgeEnabled: controls.dragReturnToEdgeEnabled.checked }, true));
controls.edgeSnapDistance.addEventListener('input', () => {
  setOutput('#edge-snap-distance-value', controls.edgeSnapDistance.value, ' px');
  queueLiveUpdate({ edgeSnapDistance: Number(controls.edgeSnapDistance.value) });
});
controls.edgeSnapDistance.addEventListener('change', () => flushLiveUpdate());
controls.followMouseInterval.addEventListener('input', () => {
  setOutput('#follow-interval-value', controls.followMouseInterval.value, ' ms');
});
async function runAssetPicker(button, selectingText, action, failureText) {
  if (button.disabled) return;
  button.disabled = true;
  button.setAttribute('aria-busy', 'true');
  showStatus(`${selectingText}；可在系统对话框中取消。`, true);
  try {
    const result = await action();
    if (result?.canceled) {
      showStatus('已取消选择。');
      return;
    }
    if (result?.error) {
      showStatus(`${failureText}：${result.error}`);
      return;
    }
    applySettings(await window.tbPet.getSettings());
  } catch (error) {
    showStatus(`${failureText}：${error.message || '请稍后重试。'}`);
  } finally {
    button.disabled = false;
    button.removeAttribute('aria-busy');
  }
}

async function runSettingsAction(action, failureText) {
  try {
    applySettings(await action());
  } catch (error) {
    showStatus(`${failureText}：${error.message || '请稍后重试。'}`);
  }
}

controls.chooseSpeechBackground.addEventListener('click', () => runAssetPicker(controls.chooseSpeechBackground, '正在选择背景图片', () => window.tbPet.chooseSpeechBackground(), '背景图片未能替换'));
controls.clearSpeechBackground.addEventListener('click', () => runSettingsAction(() => window.tbPet.clearSpeechBackground(), '背景图片清除失败'));
controls.chooseSpeechFont.addEventListener('click', () => runAssetPicker(controls.chooseSpeechFont, '正在选择字体文件', () => window.tbPet.chooseSpeechFont(), '字体导入失败'));
controls.clearSpeechFont.addEventListener('click', () => runSettingsAction(() => window.tbPet.clearSpeechFont(), '字体清除失败'));
controls.chooseAvatar.addEventListener('click', () => runAssetPicker(controls.chooseAvatar, '正在选择桌宠图片', () => window.tbPet.chooseAvatar(), '图片未能替换'));
controls.resetAvatar.addEventListener('click', () => runSettingsAction(() => window.tbPet.resetAvatar(), '默认形象恢复失败'));
controls.speechBackground.addEventListener('input', () => queueLiveUpdate({ speechBackground: controls.speechBackground.value }));
controls.speechTextColor.addEventListener('input', () => queueLiveUpdate({ speechTextColor: controls.speechTextColor.value }));
controls.speechFontFamily.addEventListener('input', () => queueLiveUpdate({ speechFontFamily: controls.speechFontFamily.value }));
controls.speechEnabled.addEventListener('change', () => queueLiveUpdate({ speechEnabled: controls.speechEnabled.checked }, true));
controls.speechAlwaysVisible.addEventListener('change', () => queueLiveUpdate({ speechAlwaysVisible: controls.speechAlwaysVisible.checked }, true));
controls.speechIntervalMinutes.addEventListener('input', () => queueLiveUpdate({ speechIntervalMinutes: Number(controls.speechIntervalMinutes.value) }, true));
controls.customLines.addEventListener('input', () => queueLiveUpdate({ customLines: controls.customLines.value.split('\n') }));
controls.pressSquashLines.addEventListener('input', () => queueLiveUpdate({ pressSquashLines: controls.pressSquashLines.value.split('\n') }));
controls.pressEffectMode.addEventListener('change', () => queueLiveUpdate({ pressEffectMode: controls.pressEffectMode.value }, true));
controls.pressRandomEnabled.addEventListener('change', () => queueLiveUpdate({ pressRandomEnabled: controls.pressRandomEnabled.checked }, true));
controls.pressRandomCountEnabled.addEventListener('change', () => queueLiveUpdate({ pressRandomCountEnabled: controls.pressRandomCountEnabled.checked }, true));
controls.pressWobbleEnabled.addEventListener('change', () => queueLiveUpdate({ pressWobbleEnabled: controls.pressWobbleEnabled.checked }, true));
controls.customLines.addEventListener('blur', () => flushLiveUpdate());
controls.pressSquashLines.addEventListener('blur', () => flushLiveUpdate());
controls.speechFollowPet.addEventListener('change', () => queueLiveUpdate({ speechFollowPet: controls.speechFollowPet.checked }, true));
controls.settingsButtonHidden.addEventListener('change', () => queueLiveUpdate({ settingsButtonHidden: controls.settingsButtonHidden.checked }, true));
controls.autoPeekEnabled.addEventListener('change', () => queueLiveUpdate({ autoPeekEnabled: controls.autoPeekEnabled.checked }, true));
controls.idleStateEnabled.addEventListener('change', () => {
  const enabled = controls.idleStateEnabled.checked;
  for (const control of [controls.idleDelay, controls.sleepDelay, controls.idleSnapEnabled, controls.idleWakeOnInput]) control.disabled = !enabled;
  queueLiveUpdate({ idleStateEnabled: enabled }, true);
});
controls.idleSnapEnabled.addEventListener('change', () => queueLiveUpdate({ idleSnapEnabled: controls.idleSnapEnabled.checked }, true));
controls.idleWakeOnInput.addEventListener('change', () => queueLiveUpdate({ idleWakeOnInput: controls.idleWakeOnInput.checked }, true));
controls.wanderEnabled.addEventListener('change', () => {
  const enabled = controls.wanderEnabled.checked;
  controls.wanderMode.disabled = !enabled;
  controls.wanderEdgeMode.disabled = !enabled;
  controls.wanderContinuousEnabled.disabled = !enabled;
  controls.wanderContinuousDuration.disabled = !enabled || !controls.wanderContinuousEnabled.checked;
  controls.wanderPause.disabled = !enabled || !controls.wanderContinuousEnabled.checked;
  const custom = CUSTOM_WANDER_MODES.has(controls.wanderMode.value);
  controls.wanderMoveDuration.disabled = !enabled || !controls.wanderContinuousEnabled.checked || !custom;
  for (const control of [controls.wanderMinDelay, controls.wanderMaxDelay, controls.wanderDistance]) control.disabled = !enabled || !custom;
  queueLiveUpdate({ wanderEnabled: enabled }, true);
});
controls.wanderMode.addEventListener('change', () => {
  const custom = CUSTOM_WANDER_MODES.has(controls.wanderMode.value);
  controls.wanderMoveDuration.disabled = !controls.wanderEnabled.checked || !controls.wanderContinuousEnabled.checked || !custom;
  for (const control of [controls.wanderMinDelay, controls.wanderMaxDelay, controls.wanderDistance]) control.disabled = !controls.wanderEnabled.checked || !custom;
  const profile = activeWanderProfile(latestSettings, controls.wanderMode.value);
  controls.wanderEdgeMode.value = profile.edgeMode;
  controls.wanderMinDelay.value = profile.minDelaySeconds;
  controls.wanderMaxDelay.value = profile.maxDelaySeconds;
  controls.wanderDistance.value = profile.distancePx;
  controls.wanderContinuousEnabled.checked = profile.continuousEnabled;
  controls.wanderContinuousDuration.value = String(profile.continuousDurationSeconds);
  controls.wanderMoveDuration.value = profile.moveDurationSeconds;
  controls.wanderPause.value = profile.pauseSeconds;
  queueLiveUpdate({ wanderMode: controls.wanderMode.value }, true);
});
controls.wanderContinuousEnabled.addEventListener('change', () => {
  const enabled = controls.wanderContinuousEnabled.checked;
  controls.wanderContinuousDuration.disabled = !enabled || !controls.wanderEnabled.checked;
  controls.wanderPause.disabled = !enabled || !controls.wanderEnabled.checked;
  controls.wanderMoveDuration.disabled = !enabled || !controls.wanderEnabled.checked || !CUSTOM_WANDER_MODES.has(controls.wanderMode.value);
  queueLiveUpdate(wanderProfilePatch({ continuousEnabled: enabled }), true);
});
controls.wanderContinuousDuration.addEventListener('change', () => queueLiveUpdate(wanderProfilePatch({ continuousDurationSeconds: Number(controls.wanderContinuousDuration.value) }), true));
controls.wanderEdgeMode.addEventListener('change', () => queueLiveUpdate(wanderProfilePatch({ edgeMode: controls.wanderEdgeMode.value }), true));
controls.proximityReactionEnabled.addEventListener('change', () => queueLiveUpdate({ proximityReactionEnabled: controls.proximityReactionEnabled.checked }, true));
controls.proximityReactionMode.addEventListener('change', () => queueLiveUpdate({ proximityReactionMode: controls.proximityReactionMode.value }, true));
for (const [control, field, output, suffix] of [
  [controls.proximityReactionAmplitude, 'proximityReactionAmplitude', '#proximity-reaction-amplitude-value', ' %'],
  [controls.peekVisiblePixels, 'peekVisiblePixels', '#peek-visible-pixels-value', ' px'],
  [controls.peekTriggerDistance, 'peekTriggerDistance', '#peek-trigger-distance-value', ' px'],
  [controls.proximityReactionDistance, 'proximityReactionDistance', '#proximity-reaction-distance-value', ' px'],
  [controls.idleDelay, 'idleDelaySeconds', '#idle-delay-value', ' 秒'],
  [controls.sleepDelay, 'sleepDelaySeconds', '#sleep-delay-value', ' 秒'],
  [controls.wanderMinDelay, 'wanderMinDelaySeconds', '#wander-min-delay-value', ' 秒'],
  [controls.wanderMaxDelay, 'wanderMaxDelaySeconds', '#wander-max-delay-value', ' 秒'],
  [controls.wanderDistance, 'wanderDistancePx', '#wander-distance-value', ' px'],
  [controls.wanderMoveDuration, 'wanderMoveDurationSeconds', '#wander-move-duration-value', ' 秒'],
  [controls.wanderPause, 'wanderPauseSeconds', '#wander-pause-value', ' 秒'],
]) {
  control.addEventListener('input', () => {
    setOutput(output, control.value, suffix);
    const profileFields = {
      wanderMinDelaySeconds: 'minDelaySeconds',
      wanderMaxDelaySeconds: 'maxDelaySeconds',
      wanderDistancePx: 'distancePx',
      wanderMoveDurationSeconds: 'moveDurationSeconds',
      wanderPauseSeconds: 'pauseSeconds',
    };
    queueLiveUpdate(profileFields[field]
      ? wanderProfilePatch({ [profileFields[field]]: Number(control.value) })
      : { [field]: Number(control.value) });
  });
  control.addEventListener('change', () => flushLiveUpdate());
}
controls.speechPositionLocked.addEventListener('change', () => queueLiveUpdate({ speechPositionLocked: controls.speechPositionLocked.checked }, true));
controls.petSizeLocked.addEventListener('change', () => {
  controls.scale.disabled = controls.petSizeLocked.checked;
  queueLiveUpdate({ petSizeLocked: controls.petSizeLocked.checked }, true);
});
controls.mirrorOnMove.addEventListener('change', () => queueLiveUpdate({ mirrorOnMove: controls.mirrorOnMove.checked }, true));
controls.avatarImportDirect.addEventListener('change', () => queueLiveUpdate({ avatarImportMode: controls.avatarImportDirect.checked ? 'direct' : 'transparent' }, true));
controls.speechSizeLocked.addEventListener('change', () => {
  controls.speechWidth.disabled = controls.speechSizeLocked.checked;
  controls.speechHeight.disabled = controls.speechSizeLocked.checked;
  queueLiveUpdate({ speechSizeLocked: controls.speechSizeLocked.checked }, true);
});
controls.saveSettings.addEventListener('click', saveSettings);
controls.focusTimerEnabled.addEventListener('change', () => {
  const enabled = controls.focusTimerEnabled.checked;
  for (const control of [controls.focusDuration, controls.breakDuration, controls.focusNotifyWindows]) control.disabled = !enabled;
  queueLiveUpdate({ focusTimerEnabled: enabled }, true);
});
for (const [control, field, output] of [[controls.focusDuration, 'focusDurationMinutes', '#focus-duration-value'], [controls.breakDuration, 'breakDurationMinutes', '#break-duration-value']]) {
  control.addEventListener('input', () => { setOutput(output, control.value, ' 分钟'); queueLiveUpdate({ [field]: Number(control.value) }); });
  control.addEventListener('change', () => flushLiveUpdate());
}
controls.focusNotifyWindows.addEventListener('change', () => queueLiveUpdate({ focusNotifyWindows: controls.focusNotifyWindows.checked }, true));
controls.toolkitEnabled.addEventListener('change', () => {
  controls.toolkitPort.disabled = !controls.toolkitEnabled.checked;
  queueLiveUpdate({ toolkitEnabled: controls.toolkitEnabled.checked }, true);
  window.setTimeout(() => window.tbPet.getToolkitStatus().then(applyToolkitStatus).catch(() => applyToolkitStatus(null)), 120);
});
controls.toolkitPort.addEventListener('change', () => {
  queueLiveUpdate({ toolkitPort: Number(controls.toolkitPort.value) }, true);
  window.setTimeout(() => window.tbPet.getToolkitStatus().then(applyToolkitStatus).catch(() => applyToolkitStatus(null)), 120);
});
controls.focusStart.addEventListener('click', async () => applyFocusState(await window.tbPet.focusAction('start')));
controls.focusPause.addEventListener('click', async () => applyFocusState(await window.tbPet.focusAction(controls.focusPause.textContent === '继续' ? 'resume' : 'pause')));
controls.focusStop.addEventListener('click', async () => applyFocusState(await window.tbPet.focusAction('stop')));
if (!window.tbPet) {
  throw new Error('Tauri bridge 未加载');
}

let settingsVisible = false;
let focusPollTimer;
function refreshVisibleSettings() {
  if (!settingsVisible) return;
  window.tbPet.getToolkitStatus().then(applyToolkitStatus).catch(() => applyToolkitStatus(null));
  window.tbPet.getFocusState().then(applyFocusState).catch(() => {});
}
function setSettingsVisible(visible) {
  settingsVisible = visible;
  clearInterval(focusPollTimer);
  focusPollTimer = undefined;
  if (!visible) return;
  refreshVisibleSettings();
  focusPollTimer = setInterval(() => {
    if (settingsVisible) window.tbPet.getFocusState().then(applyFocusState).catch(() => {});
  }, 1000);
}
window.tbPet.onFocusStateChanged(applyFocusState);
window.tbPet.onSettingsFocusStateChanged(applyFocusState);
window.tbPet.onSettingsChanged(applySettings);
window.tbPet.onToolkitStatus(snapshot => { if (settingsVisible) applyToolkitStatus(snapshot); });
window.tbPet.onSettingsOpen(() => setSettingsVisible(true));
window.tbPet.onSettingsClose(() => setSettingsVisible(false));
selectSection('welcome');
applySettings(await window.tbPet.getSettings());
applyFocusState(await window.tbPet.getFocusState());
