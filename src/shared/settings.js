const DEFAULT_LINES = [
  '摸摸头可以，但不要把我拖丢哦。',
  '今天也要把待办清掉一点点。',
  '盯屏幕太久了，记得活动一下。',
  '文件交给我前，要先确认哦。',
  '追鼠标模式开启后，我会努力跟上。',
  '我在这里陪你写代码。',
];

export const DEFAULT_SETTINGS = Object.freeze({
  scale: 0.72,
  petSizeLocked: false,
  squashStrength: 45,
  pressEffectMode: 'squash',
  pressSquashEnabled: true,
  pressSquashCount: 1,
  pressSquashSpeed: 1,
  pressSquashHold: false,
  pressWobbleEnabled: false,
  pressWobbleCount: 1,
  pressWobbleSpeed: 1,
  pressComboSpeed: 1,
  pressRandomEnabled: false,
  pressRandomCountEnabled: false,
  speechBackground: '#2c1f3b',
  speechTextColor: '#ffffff',
  speechFontFamily: 'Microsoft YaHei UI',
  speechFontPath: null,
  speechFontName: '',
  speechOpacity: 0.93,
  speechBackgroundImage: null,
  speechFollowPet: true,
  speechTextX: 0,
  speechTextY: 0,
  speechPositionLocked: false,
  speechSizeLocked: false,
  speechWidth: 300,
  speechHeight: 150,
  speechX: 8,
  speechY: 80,
  avatarPath: null,
  avatarImportMode: 'transparent',
  x: null,
  y: null,
  bottomPinned: true,
  followMouse: false,
  followMouseIntervalMs: 16,
  clickThrough: false,
  settingsButtonHidden: false,
  mirrorOnMove: false,
  autoPeekEnabled: false,
  peekVisiblePixels: 72,
  peekTriggerDistance: 48,
  proximityReactionEnabled: true,
  proximityReactionDistance: 180,
  proximityReactionAmplitude: 100,
  proximityReactionMode: 'look',
  edgeSnapEnabled: false,
  edgeSnapDistance: 24,
  dragReturnToEdgeEnabled: false,
  idleStateEnabled: false,
  idleDelaySeconds: 120,
  sleepDelaySeconds: 600,
  idleSnapEnabled: false,
  idleWakeOnInput: true,
  focusTimerEnabled: true,
  focusDurationMinutes: 25,
  breakDurationMinutes: 5,
  focusNotifyWindows: true,
  focusSession: Object.freeze({ state: 'idle', endAt: null, remainingSeconds: 0 }),
  wanderEnabled: false,
  wanderMode: 'occasional',
  wanderMinDelaySeconds: 120,
  wanderMaxDelaySeconds: 360,
  wanderDistancePx: 190,
  wanderEdgeMode: 'free',
  wanderContinuousEnabled: false,
  wanderContinuousDurationSeconds: 10,
  wanderMoveDurationSeconds: 1,
  wanderPauseSeconds: 0,
  wanderCustomProfiles: Object.freeze({
    custom1: Object.freeze({
      minDelaySeconds: 120,
      maxDelaySeconds: 360,
      distancePx: 190,
      edgeMode: 'free',
      continuousEnabled: false,
      continuousDurationSeconds: 10,
      moveDurationSeconds: 1,
      pauseSeconds: 0,
    }),
    custom2: Object.freeze({
      minDelaySeconds: 120,
      maxDelaySeconds: 360,
      distancePx: 190,
      edgeMode: 'free',
      continuousEnabled: false,
      continuousDurationSeconds: 10,
      moveDurationSeconds: 1,
      pauseSeconds: 0,
    }),
    custom3: Object.freeze({
      minDelaySeconds: 120,
      maxDelaySeconds: 360,
      distancePx: 190,
      edgeMode: 'free',
      continuousEnabled: false,
      continuousDurationSeconds: 10,
      moveDurationSeconds: 1,
      pauseSeconds: 0,
    }),
  }),
  speechEnabled: true,
  speechAlwaysVisible: false,
  speechIntervalMinutes: 8,
  recycleDropEnabled: true,
  recycleDropSkipConfirmation: false,
  customLines: [],
  pressSquashLines: [],
  launchAtLogin: false,
  settingsWindowX: null,
  settingsWindowY: null,
  settingsWindowWidth: 620,
  settingsWindowHeight: 760,
});

const bool = (value, fallback) => typeof value === 'boolean' ? value : fallback;
const numberIn = (value, fallback, min, max) => Number.isFinite(value) ? Math.max(min, Math.min(max, value)) : fallback;
const colorOr = (value, fallback) => typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value) ? value : fallback;

function sanitizeWanderCustomProfiles(raw, legacy) {
  const source = raw.wanderCustomProfiles && typeof raw.wanderCustomProfiles === 'object'
    ? raw.wanderCustomProfiles
    : {};
  return Object.fromEntries(['custom1', 'custom2', 'custom3'].map(id => {
    const item = source[id] && typeof source[id] === 'object' ? source[id] : {};
    const fallback = id === 'custom1' ? legacy : DEFAULT_SETTINGS.wanderCustomProfiles[id];
    const minDelaySeconds = Math.round(numberIn(item.minDelaySeconds, fallback.minDelaySeconds, 30, 3600));
    return [id, {
      minDelaySeconds,
      maxDelaySeconds: Math.max(
        minDelaySeconds,
        Math.round(numberIn(item.maxDelaySeconds, fallback.maxDelaySeconds, 60, 7200)),
      ),
      distancePx: Math.round(numberIn(item.distancePx, fallback.distancePx, 40, 500)),
      edgeMode: ['free', 'stay-on-edge'].includes(item.edgeMode) ? item.edgeMode : fallback.edgeMode,
      continuousEnabled: bool(item.continuousEnabled, fallback.continuousEnabled),
      continuousDurationSeconds: [0, 5, 10, 30, 60].includes(item.continuousDurationSeconds)
        ? item.continuousDurationSeconds
        : fallback.continuousDurationSeconds,
      moveDurationSeconds: Math.round(numberIn(item.moveDurationSeconds, fallback.moveDurationSeconds, 1, 30)),
      pauseSeconds: Math.round(numberIn(item.pauseSeconds, fallback.pauseSeconds, 0, 10)),
    }];
  }));
}

export function sanitizeSettings(input = {}) {
  const raw = input && typeof input === 'object' ? input : {};
  const legacyWander = {
    minDelaySeconds: Math.round(numberIn(raw.wanderMinDelaySeconds, DEFAULT_SETTINGS.wanderMinDelaySeconds, 30, 3600)),
    maxDelaySeconds: Math.round(numberIn(raw.wanderMaxDelaySeconds, DEFAULT_SETTINGS.wanderMaxDelaySeconds, 60, 7200)),
    distancePx: Math.round(numberIn(raw.wanderDistancePx, DEFAULT_SETTINGS.wanderDistancePx, 40, 500)),
    edgeMode: ['free', 'stay-on-edge'].includes(raw.wanderEdgeMode) ? raw.wanderEdgeMode : DEFAULT_SETTINGS.wanderEdgeMode,
    continuousEnabled: bool(raw.wanderContinuousEnabled, DEFAULT_SETTINGS.wanderContinuousEnabled),
    continuousDurationSeconds: [0, 5, 10, 30, 60].includes(raw.wanderContinuousDurationSeconds)
      ? raw.wanderContinuousDurationSeconds
      : DEFAULT_SETTINGS.wanderContinuousDurationSeconds,
    moveDurationSeconds: Math.round(numberIn(raw.wanderMoveDurationSeconds, DEFAULT_SETTINGS.wanderMoveDurationSeconds, 1, 30)),
    pauseSeconds: Math.round(numberIn(raw.wanderPauseSeconds, DEFAULT_SETTINGS.wanderPauseSeconds, 0, 10)),
  };
  legacyWander.maxDelaySeconds = Math.max(legacyWander.minDelaySeconds, legacyWander.maxDelaySeconds);
  const wanderCustomProfiles = sanitizeWanderCustomProfiles(raw, legacyWander);
  return {
    scale: numberIn(raw.scale, DEFAULT_SETTINGS.scale, 0.15, 1.4),
    petSizeLocked: bool(raw.petSizeLocked, DEFAULT_SETTINGS.petSizeLocked),
    squashStrength: numberIn(raw.squashStrength, DEFAULT_SETTINGS.squashStrength, 0, 100),
    pressEffectMode: ['squash', 'wobble', 'combo'].includes(raw.pressEffectMode)
      ? raw.pressEffectMode
      : raw.pressWobbleEnabled && raw.pressSquashEnabled ? 'combo'
        : raw.pressWobbleEnabled ? 'wobble' : DEFAULT_SETTINGS.pressEffectMode,
    pressSquashEnabled: bool(raw.pressSquashEnabled, DEFAULT_SETTINGS.pressSquashEnabled),
    pressSquashCount: Math.round(numberIn(raw.pressSquashCount, DEFAULT_SETTINGS.pressSquashCount, 1, 10)),
    pressSquashSpeed: numberIn(raw.pressSquashSpeed, DEFAULT_SETTINGS.pressSquashSpeed, 0.25, 3),
    pressSquashHold: bool(raw.pressSquashHold, DEFAULT_SETTINGS.pressSquashHold),
    pressWobbleEnabled: bool(raw.pressWobbleEnabled, DEFAULT_SETTINGS.pressWobbleEnabled),
    pressWobbleCount: Math.round(numberIn(raw.pressWobbleCount, DEFAULT_SETTINGS.pressWobbleCount, 1, 10)),
    pressWobbleSpeed: numberIn(raw.pressWobbleSpeed, DEFAULT_SETTINGS.pressWobbleSpeed, 0.25, 3),
    pressComboSpeed: numberIn(raw.pressComboSpeed, DEFAULT_SETTINGS.pressComboSpeed, 0.25, 3),
    pressRandomEnabled: bool(raw.pressRandomEnabled, DEFAULT_SETTINGS.pressRandomEnabled),
    pressRandomCountEnabled: bool(raw.pressRandomCountEnabled, DEFAULT_SETTINGS.pressRandomCountEnabled),
    speechBackground: colorOr(raw.speechBackground, DEFAULT_SETTINGS.speechBackground),
    speechTextColor: colorOr(raw.speechTextColor, DEFAULT_SETTINGS.speechTextColor),
    speechFontFamily: typeof raw.speechFontFamily === 'string' && raw.speechFontFamily.length <= 80 && !/[\r\n]/.test(raw.speechFontFamily)
      ? raw.speechFontFamily
      : DEFAULT_SETTINGS.speechFontFamily,
    speechFontPath: typeof raw.speechFontPath === 'string' && raw.speechFontPath.trim() ? raw.speechFontPath : null,
    speechFontName: typeof raw.speechFontName === 'string' && raw.speechFontName.length <= 160 && !/[\r\n]/.test(raw.speechFontName) ? raw.speechFontName : '',
    speechOpacity: numberIn(raw.speechOpacity, DEFAULT_SETTINGS.speechOpacity, 0.35, 1),
    speechBackgroundImage: typeof raw.speechBackgroundImage === 'string' && raw.speechBackgroundImage ? raw.speechBackgroundImage : null,
    speechFollowPet: bool(raw.speechFollowPet, DEFAULT_SETTINGS.speechFollowPet),
    speechTextX: numberIn(raw.speechTextX, DEFAULT_SETTINGS.speechTextX, -80, 160),
    speechTextY: numberIn(raw.speechTextY, DEFAULT_SETTINGS.speechTextY, -50, 200),
    speechPositionLocked: bool(raw.speechPositionLocked, DEFAULT_SETTINGS.speechPositionLocked),
    speechSizeLocked: bool(raw.speechSizeLocked, DEFAULT_SETTINGS.speechSizeLocked),
    speechWidth: numberIn(raw.speechWidth, DEFAULT_SETTINGS.speechWidth, 40, 414),
    speechHeight: numberIn(raw.speechHeight, DEFAULT_SETTINGS.speechHeight, 28, 594),
    speechX: Number.isFinite(raw.speechX) ? Math.round(raw.speechX) : DEFAULT_SETTINGS.speechX,
    speechY: Number.isFinite(raw.speechY) ? Math.round(raw.speechY) : DEFAULT_SETTINGS.speechY,
    avatarPath: typeof raw.avatarPath === 'string' && raw.avatarPath ? raw.avatarPath : null,
    avatarImportMode: raw.avatarImportMode === 'direct' ? 'direct' : 'transparent',
    x: Number.isFinite(raw.x) ? Math.round(raw.x) : null,
    y: Number.isFinite(raw.y) ? Math.round(raw.y) : null,
    bottomPinned: bool(raw.bottomPinned, DEFAULT_SETTINGS.bottomPinned),
    followMouse: bool(raw.followMouse, DEFAULT_SETTINGS.followMouse),
    followMouseIntervalMs: numberIn(raw.followMouseIntervalMs, DEFAULT_SETTINGS.followMouseIntervalMs, 1, 100),
    clickThrough: bool(raw.clickThrough, DEFAULT_SETTINGS.clickThrough),
    settingsButtonHidden: bool(raw.settingsButtonHidden, DEFAULT_SETTINGS.settingsButtonHidden),
    mirrorOnMove: bool(raw.mirrorOnMove, DEFAULT_SETTINGS.mirrorOnMove),
    autoPeekEnabled: bool(raw.autoPeekEnabled, DEFAULT_SETTINGS.autoPeekEnabled),
    peekVisiblePixels: numberIn(raw.peekVisiblePixels, DEFAULT_SETTINGS.peekVisiblePixels, 24, 180),
    peekTriggerDistance: numberIn(raw.peekTriggerDistance, DEFAULT_SETTINGS.peekTriggerDistance, 8, 240),
    proximityReactionEnabled: bool(raw.proximityReactionEnabled, DEFAULT_SETTINGS.proximityReactionEnabled),
    proximityReactionDistance: numberIn(raw.proximityReactionDistance, DEFAULT_SETTINGS.proximityReactionDistance, 60, 480),
    proximityReactionAmplitude: numberIn(raw.proximityReactionAmplitude, DEFAULT_SETTINGS.proximityReactionAmplitude, 0, 500),
    proximityReactionMode: ['look', 'avoid', 'move'].includes(raw.proximityReactionMode)
      ? raw.proximityReactionMode
      : DEFAULT_SETTINGS.proximityReactionMode,
    edgeSnapEnabled: bool(raw.edgeSnapEnabled, DEFAULT_SETTINGS.edgeSnapEnabled),
    edgeSnapDistance: numberIn(raw.edgeSnapDistance, DEFAULT_SETTINGS.edgeSnapDistance, 0, 160),
    dragReturnToEdgeEnabled: bool(raw.dragReturnToEdgeEnabled, DEFAULT_SETTINGS.dragReturnToEdgeEnabled),
    idleStateEnabled: bool(raw.idleStateEnabled, DEFAULT_SETTINGS.idleStateEnabled),
    idleDelaySeconds: Math.round(numberIn(raw.idleDelaySeconds, DEFAULT_SETTINGS.idleDelaySeconds, 30, 1800)),
    sleepDelaySeconds: Math.max(
      Math.round(numberIn(raw.idleDelaySeconds, DEFAULT_SETTINGS.idleDelaySeconds, 30, 1800)),
      Math.round(numberIn(raw.sleepDelaySeconds, DEFAULT_SETTINGS.sleepDelaySeconds, 60, 3600)),
    ),
    idleSnapEnabled: bool(raw.idleSnapEnabled, DEFAULT_SETTINGS.idleSnapEnabled),
    idleWakeOnInput: bool(raw.idleWakeOnInput, DEFAULT_SETTINGS.idleWakeOnInput),
    focusTimerEnabled: bool(raw.focusTimerEnabled, DEFAULT_SETTINGS.focusTimerEnabled),
    focusDurationMinutes: Math.round(numberIn(raw.focusDurationMinutes, DEFAULT_SETTINGS.focusDurationMinutes, 5, 180)),
    breakDurationMinutes: Math.round(numberIn(raw.breakDurationMinutes, DEFAULT_SETTINGS.breakDurationMinutes, 1, 60)),
    focusNotifyWindows: bool(raw.focusNotifyWindows, DEFAULT_SETTINGS.focusNotifyWindows),
    focusSession: (() => {
      const session = raw.focusSession && typeof raw.focusSession === 'object' ? raw.focusSession : {};
      return {
        state: ['idle', 'focusing', 'paused', 'decision', 'breaking'].includes(session.state) ? session.state : 'idle',
        endAt: Number.isFinite(session.endAt) && session.endAt > 0 ? Math.round(session.endAt) : null,
        remainingSeconds: Math.round(numberIn(session.remainingSeconds, 0, 0, 10800)),
      };
    })(),
    wanderEnabled: bool(raw.wanderEnabled, DEFAULT_SETTINGS.wanderEnabled),
    wanderMode: ['quiet', 'occasional', 'active', 'custom', 'custom1', 'custom2', 'custom3'].includes(raw.wanderMode)
      ? raw.wanderMode
      : DEFAULT_SETTINGS.wanderMode,
    wanderMinDelaySeconds: legacyWander.minDelaySeconds,
    wanderMaxDelaySeconds: legacyWander.maxDelaySeconds,
    wanderDistancePx: legacyWander.distancePx,
    wanderEdgeMode: legacyWander.edgeMode,
    wanderContinuousEnabled: legacyWander.continuousEnabled,
    wanderContinuousDurationSeconds: legacyWander.continuousDurationSeconds,
    wanderMoveDurationSeconds: legacyWander.moveDurationSeconds,
    wanderPauseSeconds: legacyWander.pauseSeconds,
    wanderCustomProfiles,
    speechEnabled: bool(raw.speechEnabled, DEFAULT_SETTINGS.speechEnabled),
    speechAlwaysVisible: bool(raw.speechAlwaysVisible, DEFAULT_SETTINGS.speechAlwaysVisible),
    speechIntervalMinutes: numberIn(raw.speechIntervalMinutes, DEFAULT_SETTINGS.speechIntervalMinutes, 1, 120),
    recycleDropEnabled: bool(raw.recycleDropEnabled, DEFAULT_SETTINGS.recycleDropEnabled),
    recycleDropSkipConfirmation: bool(raw.recycleDropSkipConfirmation, DEFAULT_SETTINGS.recycleDropSkipConfirmation),
    customLines: Array.isArray(raw.customLines)
      ? raw.customLines.map(line => String(line).trim()).filter(Boolean).slice(0, 50)
      : [],
    pressSquashLines: Array.isArray(raw.pressSquashLines)
      ? raw.pressSquashLines.map(line => String(line).trim()).filter(Boolean).slice(0, 50)
      : [],
    launchAtLogin: bool(raw.launchAtLogin, DEFAULT_SETTINGS.launchAtLogin),
    settingsWindowX: Number.isFinite(raw.settingsWindowX) ? Math.round(raw.settingsWindowX) : null,
    settingsWindowY: Number.isFinite(raw.settingsWindowY) ? Math.round(raw.settingsWindowY) : null,
    settingsWindowWidth: numberIn(raw.settingsWindowWidth, DEFAULT_SETTINGS.settingsWindowWidth, 500, 1400),
    settingsWindowHeight: numberIn(raw.settingsWindowHeight, DEFAULT_SETTINGS.settingsWindowHeight, 560, 1200),
  };
}

export function getSpeechLines(settings) {
  return settings.customLines.length ? settings.customLines : DEFAULT_LINES;
}
