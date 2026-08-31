import test from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_SETTINGS, getSpeechLines, sanitizeSettings } from '../src/shared/settings.js';
import { summarizeRecycleResults } from '../src/shared/recycle.js';
import {
  getPetWindowSize,
  clampWindowPosition,
  getDragDelta,
  snapWindowToWorkArea,
  nearestWorkAreaPosition,
  returnToWorkAreaEdge,
  isWindowVisibleOnWorkAreas,
  getNearestWorkAreaEdge,
  getPeekVisibleRect,
  getPeekPosition,
  shouldRestorePeek,
  distanceToWindow,
} from '../src/shared/layout.js';
import {
  WANDER_PRESETS,
  WANDER_CONTINUOUS_DURATIONS,
  chooseWanderDelaySeconds,
  getWanderTarget,
  resolveWanderProfile,
} from '../src/shared/wander.js';
import { clampSpeechPosition } from '../src/shared/speech-layout.js';

test('sanitizeSettings clamps and validates persisted input', () => {
  const settings = sanitizeSettings({ scale: 9, avatarPath: 'D:/pets/new.png', avatarImportMode: 'direct', x: 'bad', speechIntervalMinutes: 0, customLines: ['  hi ', '', 42] });
  assert.equal(settings.scale, 1.4);
  assert.equal(settings.avatarPath, 'D:/pets/new.png');
  assert.equal(settings.avatarImportMode, 'direct');
  assert.equal(settings.x, null);
  assert.equal(settings.speechIntervalMinutes, 1);
  assert.deepEqual(settings.customLines, ['hi', '42']);
});

test('scale supports a compact pet size', () => {
  assert.equal(sanitizeSettings({ scale: 0 }).scale, 0.15);
});

test('avatar import mode defaults to transparent processing', () => {
  assert.equal(sanitizeSettings({}).avatarImportMode, 'transparent');
  assert.equal(sanitizeSettings({ avatarImportMode: 'unsupported' }).avatarImportMode, 'transparent');
});


test('pet window size stays square and respects its minimum', () => {
  assert.deepEqual(getPetWindowSize(0.72), { width: 439, height: 439 });
  assert.deepEqual(getPetWindowSize(0), { width: 180, height: 180 });
});

test('window position clamps even when the window is larger than the work area', () => {
  assert.deepEqual(
    clampWindowPosition(500, 500, 1200, 900, { x: 0, y: 0, width: 800, height: 600 }),
    { x: 0, y: 0 }
  );
});

test('drag delta never changes size', () => {
  assert.deepEqual(getDragDelta({ x: 10, y: 20 }, { x: 35, y: 42 }), { x: 25, y: 22 });
});

test('edge snap chooses the nearest work-area edge within threshold', () => {
  assert.deepEqual(
    snapWindowToWorkArea(10, 300, 200, 200, { x: 0, y: 0, width: 1200, height: 800 }, 24),
    { x: 0, y: 300, edge: 'left' },
  );
  assert.equal(snapWindowToWorkArea(300, 300, 200, 200, { x: 0, y: 0, width: 1200, height: 800 }, 24).edge, null);
});

test('window visibility checks across multiple work areas', () => {
  const areas = [{ x: 0, y: 0, width: 800, height: 600 }, { x: 800, y: 0, width: 800, height: 600 }];
  assert.equal(isWindowVisibleOnWorkAreas({ x: 790, y: 10, width: 100, height: 100 }, areas), true);
  assert.equal(isWindowVisibleOnWorkAreas({ x: 1800, y: 10, width: 100, height: 100 }, areas), false);
});

test('speech position clamps to the actual viewport', () => {
  assert.deepEqual(clampSpeechPosition(500, -20, 300, 150, 610, 610), { x: 310, y: 0 });
  assert.deepEqual(clampSpeechPosition(500, 500, 700, 700, 610, 610), { x: 0, y: 0 });
});

test('peek and proximity settings are constrained', () => {
  const settings = sanitizeSettings({ autoPeekEnabled: true, peekVisiblePixels: 999, peekTriggerDistance: 1, proximityReactionEnabled: false, proximityReactionDistance: 999, proximityReactionAmplitude: 999, proximityReactionMode: 'avoid' });
  assert.equal(settings.autoPeekEnabled, true);
  assert.equal(settings.peekVisiblePixels, 180);
  assert.equal(settings.peekTriggerDistance, 8);
  assert.equal(settings.proximityReactionEnabled, false);
  assert.equal(settings.proximityReactionDistance, 480);
  assert.equal(settings.proximityReactionAmplitude, 500);
  assert.equal(settings.proximityReactionMode, 'avoid');
  assert.equal(sanitizeSettings({ proximityReactionAmplitude: -1 }).proximityReactionAmplitude, 0);
  assert.equal(sanitizeSettings({ proximityReactionMode: 'bad' }).proximityReactionMode, 'look');
  assert.equal(sanitizeSettings({ autoPeekEnabled: 'yes' }).autoPeekEnabled, false);
});

test('peek visible rectangles preserve the requested edge', () => {
  assert.deepEqual(getPeekVisibleRect(200, 160, 'left', 72), { x: 128, y: 0, width: 72, height: 160 });
  assert.deepEqual(getPeekVisibleRect(200, 160, 'right', 72), { x: 0, y: 0, width: 72, height: 160 });
  assert.deepEqual(getPeekVisibleRect(200, 160, 'top', 72), { x: 0, y: 88, width: 200, height: 72 });
  assert.deepEqual(getPeekVisibleRect(200, 160, 'bottom', 72), { x: 0, y: 0, width: 200, height: 72 });
  assert.deepEqual(getPeekVisibleRect(200, 160, 'left', 999), { x: 0, y: 0, width: 200, height: 160 });
  assert.deepEqual(getPeekVisibleRect(200, 160, 'unknown', 72), { x: 0, y: 0, width: 200, height: 160 });
});

test('peek layout and proximity helpers handle all edges', () => {
  const area = { x: 0, y: 0, width: 1200, height: 800 };
  const bounds = { x: 0, y: 300, width: 200, height: 200 };
  assert.equal(getNearestWorkAreaEdge(bounds, area), 'left');
  assert.deepEqual(getPeekPosition(bounds, area, 'left', 72), { x: -128, y: 300 });
  assert.equal(shouldRestorePeek({ x: 30, y: 300 }, area, 'left', 48), true);
  assert.equal(distanceToWindow({ x: 300, y: 350 }, bounds), 100);
});

test('edge snap settings are constrained', () => {
  assert.equal(sanitizeSettings({ edgeSnapEnabled: true, edgeSnapDistance: 999 }).edgeSnapEnabled, true);
  assert.equal(sanitizeSettings({ edgeSnapDistance: -4 }).edgeSnapDistance, 0);
  assert.equal(sanitizeSettings({ edgeSnapDistance: 999 }).edgeSnapDistance, 160);
  assert.equal(sanitizeSettings({ dragReturnToEdgeEnabled: true }).dragReturnToEdgeEnabled, true);
  assert.equal(sanitizeSettings({ dragReturnToEdgeEnabled: 'yes' }).dragReturnToEdgeEnabled, false);
  assert.equal(DEFAULT_SETTINGS.dragReturnToEdgeEnabled, false);
});

test('wander settings and profiles are constrained', () => {
  const settings = sanitizeSettings({
    wanderEnabled: true,
    wanderMode: 'custom',
    wanderMinDelaySeconds: 10,
    wanderMaxDelaySeconds: 20,
    wanderDistancePx: 999,
    wanderEdgeMode: 'stay-on-edge',
  });
  assert.equal(settings.wanderEnabled, true);
  assert.equal(settings.wanderMode, 'custom');
  assert.equal(settings.wanderMinDelaySeconds, 30);
  assert.equal(settings.wanderMaxDelaySeconds, 60);
  assert.equal(settings.wanderDistancePx, 500);
  assert.equal(settings.wanderEdgeMode, 'stay-on-edge');
  assert.equal(settings.wanderContinuousEnabled, false);
  assert.equal(settings.wanderContinuousDurationSeconds, 10);
  assert.equal(settings.wanderMoveDurationSeconds, 1);
  assert.equal(settings.wanderPauseSeconds, 0);
  const customProfile = resolveWanderProfile({ ...settings, wanderMoveDurationSeconds: 5, wanderPauseSeconds: 2 });
  assert.equal(customProfile.moveDurationSeconds, 5);
  assert.equal(customProfile.pauseSeconds, 2);
  assert.deepEqual(resolveWanderProfile({ ...settings, wanderMode: 'quiet' }), WANDER_PRESETS.quiet);
  assert.equal(chooseWanderDelaySeconds({ minDelaySeconds: 10, maxDelaySeconds: 20 }, 0), 10);
  assert.equal(chooseWanderDelaySeconds({ minDelaySeconds: 10, maxDelaySeconds: 20 }, 1), 20);
  assert.deepEqual(WANDER_CONTINUOUS_DURATIONS, [0, 5, 10, 30, 60]);
  assert.equal(sanitizeSettings({ wanderContinuousEnabled: true }).wanderContinuousEnabled, true);
  assert.equal(sanitizeSettings({ wanderContinuousDurationSeconds: 99 }).wanderContinuousDurationSeconds, 10);
  assert.equal(sanitizeSettings({ wanderContinuousDurationSeconds: 0 }).wanderContinuousDurationSeconds, 0);
  assert.equal(sanitizeSettings({ wanderMoveDurationSeconds: 99 }).wanderMoveDurationSeconds, 30);
  assert.equal(sanitizeSettings({ wanderPauseSeconds: -2 }).wanderPauseSeconds, 0);
  const multi = sanitizeSettings({
    wanderMode: 'custom2',
    wanderCustomProfiles: {
      custom1: { distancePx: 80 },
      custom2: { distancePx: 320, minDelaySeconds: 60, maxDelaySeconds: 90 },
    },
  });
  assert.equal(multi.wanderCustomProfiles.custom1.distancePx, 80);
  assert.equal(multi.wanderCustomProfiles.custom2.distancePx, 320);
  assert.equal(multi.wanderCustomProfiles.custom3.distancePx, 190);
  assert.equal(resolveWanderProfile(multi).distancePx, 320);
});

test('wander targets stay inside the work area and preserve edges', () => {
  const area = { x: -1920, y: 0, width: 1920, height: 1040 };
  const bounds = { x: -1920, y: 400, width: 200, height: 200 };
  assert.deepEqual(getWanderTarget(bounds, area, 300, 'stay-on-edge', 0.5, 1, 'left'), { x: -1920, y: 700 });
  assert.deepEqual(getWanderTarget({ x: -1920, y: 0, width: 200, height: 200 }, area, 300, 'stay-on-edge', 0, 0, 'left'), { x: -1920, y: 0 });
  assert.deepEqual(getWanderTarget({ x: -200, y: 840, width: 200, height: 200 }, area, 300, 'stay-on-edge', 1, 1, 'right'), { x: -200, y: 840 });
  assert.deepEqual(getWanderTarget({ x: -900, y: 400, width: 200, height: 200 }, area, 300, 'free', 0, 0), { x: -1200, y: 100 });
});

test('idle settings are constrained and preserve state ordering', () => {
  const settings = sanitizeSettings({
    idleStateEnabled: true,
    idleDelaySeconds: 1,
    sleepDelaySeconds: 40,
    idleSnapEnabled: true,
    idleWakeOnInput: false,
  });
  assert.equal(settings.idleStateEnabled, true);
  assert.equal(settings.idleDelaySeconds, 30);
  assert.equal(settings.sleepDelaySeconds, 60);
  assert.equal(settings.idleSnapEnabled, true);
  assert.equal(settings.idleWakeOnInput, false);
  assert.equal(sanitizeSettings({ idleStateEnabled: 'yes' }).idleStateEnabled, false);
});

test('idle snap chooses the nearest edge from any work-area position', () => {
  assert.deepEqual(
    nearestWorkAreaPosition(
      { x: -850, y: 300, width: 200, height: 200 },
      { x: -1920, y: 0, width: 1920, height: 1040 },
    ),
    { x: -850, y: 0, edge: 'top' },
  );
  assert.deepEqual(
    nearestWorkAreaPosition(
      { x: 1100, y: 450, width: 200, height: 200 },
      { x: 0, y: 0, width: 1200, height: 800 },
    ),
    { x: 1000, y: 450, edge: 'right' },
  );
});

test('drag return keeps the dragged position along its original edge', () => {
  const area = { x: -1920, y: 40, width: 1920, height: 1040 };
  const bounds = { x: -600, y: 980, width: 200, height: 200 };
  assert.deepEqual(returnToWorkAreaEdge(bounds, area, 'left'), { x: -1920, y: 880 });
  assert.deepEqual(returnToWorkAreaEdge(bounds, area, 'right'), { x: -200, y: 880 });
  assert.deepEqual(returnToWorkAreaEdge(bounds, area, 'top'), { x: -600, y: 40 });
  assert.deepEqual(returnToWorkAreaEdge(bounds, area, 'bottom'), { x: -600, y: 880 });
});

test('follow mouse interval is constrained', () => {
  assert.equal(sanitizeSettings({ followMouseIntervalMs: 0 }).followMouseIntervalMs, 1);
  assert.equal(sanitizeSettings({ followMouseIntervalMs: 240 }).followMouseIntervalMs, 100);
  assert.equal(DEFAULT_SETTINGS.followMouseIntervalMs, 16);
});

test('settings window bounds are persisted and constrained', () => {
  const settings = sanitizeSettings({
    settingsWindowX: 120.6,
    settingsWindowY: 88.4,
    settingsWindowWidth: 1800,
    settingsWindowHeight: 300,
  });
  assert.equal(settings.settingsWindowX, 121);
  assert.equal(settings.settingsWindowY, 88);
  assert.equal(settings.settingsWindowWidth, 1400);
  assert.equal(settings.settingsWindowHeight, 560);
});

test('focus timer settings and session are sanitized', () => {
  const settings = sanitizeSettings({
    focusTimerEnabled: false,
    focusDurationMinutes: 999,
    breakDurationMinutes: 0,
    focusNotifyWindows: false,
    focusSession: { state: 'breaking', endAt: 1234.8, remainingSeconds: 99.6 },
  });
  assert.equal(settings.focusTimerEnabled, false);
  assert.equal(settings.focusDurationMinutes, 180);
  assert.equal(settings.breakDurationMinutes, 1);
  assert.equal(settings.focusNotifyWindows, false);
  assert.deepEqual(settings.focusSession, { state: 'breaking', endAt: 1235, remainingSeconds: 100 });
  assert.equal(sanitizeSettings({ focusSession: { state: 'bad', endAt: -1, remainingSeconds: 99999 } }).focusSession.state, 'idle');
  assert.equal(sanitizeSettings({ focusSession: { state: 'bad', endAt: -1, remainingSeconds: 99999 } }).focusSession.endAt, null);
  assert.equal(sanitizeSettings({ focusSession: { state: 'bad', endAt: -1, remainingSeconds: 99999 } }).focusSession.remainingSeconds, 10800);
});

test('desktop pet feature toggles preserve booleans', () => {
  const settings = sanitizeSettings({ petSizeLocked: true, speechAlwaysVisible: true, recycleDropEnabled: false, settingsButtonHidden: true, mirrorOnMove: true });
  assert.equal(settings.petSizeLocked, true);
  assert.equal(settings.speechAlwaysVisible, true);
  assert.equal(settings.recycleDropEnabled, false);
  assert.equal(settings.settingsButtonHidden, true);
  assert.equal(settings.mirrorOnMove, true);
  const fallback = sanitizeSettings({ petSizeLocked: 'yes', speechAlwaysVisible: 1, recycleDropEnabled: null });
  assert.equal(fallback.petSizeLocked, false);
  assert.equal(fallback.speechAlwaysVisible, false);
  assert.equal(fallback.recycleDropEnabled, true);
});

test('recycle confirmation bypass setting is boolean', () => {
  assert.equal(sanitizeSettings({ recycleDropSkipConfirmation: true }).recycleDropSkipConfirmation, true);
  assert.equal(sanitizeSettings({ recycleDropSkipConfirmation: false }).recycleDropSkipConfirmation, false);
  assert.equal(sanitizeSettings({ recycleDropSkipConfirmation: 'yes' }).recycleDropSkipConfirmation, false);
  assert.equal(DEFAULT_SETTINGS.recycleDropSkipConfirmation, false);
});

test('squash strength supports a fully flattened setting', () => {
  assert.equal(sanitizeSettings({ squashStrength: 200 }).squashStrength, 100);
  assert.equal(sanitizeSettings({ squashStrength: -1 }).squashStrength, 0);
});

test('press squash hold setting is boolean', () => {
  assert.equal(sanitizeSettings({ pressSquashHold: true }).pressSquashHold, true);
  assert.equal(sanitizeSettings({ pressSquashHold: 'yes' }).pressSquashHold, false);
  assert.equal(DEFAULT_SETTINGS.pressSquashHold, false);
});

test('press wobble setting is boolean and disabled by default', () => {
  assert.equal(sanitizeSettings({ pressWobbleEnabled: true }).pressWobbleEnabled, true);
  assert.equal(sanitizeSettings({ pressWobbleEnabled: 'yes' }).pressWobbleEnabled, false);
  assert.equal(DEFAULT_SETTINGS.pressWobbleEnabled, false);
});

test('press effect modes and speeds are constrained', () => {
  assert.equal(sanitizeSettings({ pressEffectMode: 'combo' }).pressEffectMode, 'combo');
  assert.equal(sanitizeSettings({ pressEffectMode: 'bad' }).pressEffectMode, 'squash');
  assert.equal(sanitizeSettings({ pressWobbleEnabled: true, pressSquashEnabled: true }).pressEffectMode, 'combo');
  assert.equal(sanitizeSettings({ pressWobbleEnabled: true, pressSquashEnabled: false }).pressEffectMode, 'wobble');
  assert.equal(sanitizeSettings({ pressSquashSpeed: 0.1 }).pressSquashSpeed, 0.25);
  assert.equal(sanitizeSettings({ pressWobbleSpeed: 4 }).pressWobbleSpeed, 3);
  assert.equal(sanitizeSettings({ pressComboSpeed: 1.5 }).pressComboSpeed, 1.5);
  assert.equal(DEFAULT_SETTINGS.pressEffectMode, 'squash');
  assert.equal(sanitizeSettings({ pressRandomEnabled: true }).pressRandomEnabled, true);
  assert.equal(sanitizeSettings({ pressRandomCountEnabled: 'yes' }).pressRandomCountEnabled, false);
});

test('press effect repeat counts are constrained', () => {
  assert.equal(sanitizeSettings({ pressSquashCount: 0 }).pressSquashCount, 1);
  assert.equal(sanitizeSettings({ pressSquashCount: 3.6 }).pressSquashCount, 4);
  assert.equal(sanitizeSettings({ pressSquashCount: 99 }).pressSquashCount, 10);
  assert.equal(sanitizeSettings({ pressWobbleCount: -2 }).pressWobbleCount, 1);
  assert.equal(sanitizeSettings({ pressWobbleCount: 2.4 }).pressWobbleCount, 2);
  assert.equal(DEFAULT_SETTINGS.pressSquashCount, 1);
  assert.equal(DEFAULT_SETTINGS.pressWobbleCount, 1);
});

test('press squash animation can be disabled', () => {
  assert.equal(sanitizeSettings({ pressSquashEnabled: false }).pressSquashEnabled, false);
  assert.equal(sanitizeSettings({ pressSquashEnabled: 'false' }).pressSquashEnabled, true);
});

test('speech appearance and position settings are sanitized', () => {
  const settings = sanitizeSettings({ speechBackground: 'url(evil)', speechOpacity: 2, speechFollowPet: false, speechWidth: 999, speechHeight: -5, speechX: 999, speechY: -5 });
  assert.equal(settings.speechBackground, '#2c1f3b');
  assert.equal(settings.speechTextColor, '#ffffff');
  assert.equal(settings.speechFontFamily, 'Microsoft YaHei UI');
  assert.equal(settings.speechFontPath, null);
  assert.equal(settings.speechFontName, '');
  assert.equal(settings.speechOpacity, 1);
  assert.equal(settings.speechFollowPet, false);
  assert.equal(settings.speechPositionLocked, false);
  assert.equal(settings.speechSizeLocked, false);
  assert.equal(settings.speechWidth, 414);
  assert.equal(settings.speechHeight, 28);
  assert.equal(settings.speechBackgroundImage, null);
  assert.equal(settings.speechX, 999);
  assert.equal(settings.speechY, -5);
});

test('speech text color and font are sanitized', () => {
  const settings = sanitizeSettings({ speechTextColor: '#12abEF', speechFontFamily: 'SimHei' });
  assert.equal(settings.speechTextColor, '#12abEF');
  assert.equal(settings.speechFontFamily, 'SimHei');
  assert.equal(sanitizeSettings({ speechTextColor: 'red' }).speechTextColor, '#ffffff');
  assert.equal(sanitizeSettings({ speechFontFamily: 'bad\nfont' }).speechFontFamily, 'Microsoft YaHei UI');
});

test('speech text position and follow mode are sanitized', () => {
  const settings = sanitizeSettings({ speechFollowPet: false, speechTextX: 140, speechTextY: -40, speechX: -1920, speechY: 900 });
  assert.equal(settings.speechFollowPet, false);
  assert.equal(settings.speechTextX, 140);
  assert.equal(settings.speechTextY, -40);
  assert.equal(settings.speechX, -1920);
  assert.equal(settings.speechY, 900);
  assert.equal(sanitizeSettings({ speechTextX: 999 }).speechTextX, 160);
  assert.equal(sanitizeSettings({ speechTextY: -999 }).speechTextY, -50);
});

test('speech size and locks are persisted independently', () => {
  const settings = sanitizeSettings({ speechWidth: 1, speechHeight: 999, speechSizeLocked: true, speechFollowPet: false, speechPositionLocked: true });
  assert.equal(settings.speechWidth, 40);
  assert.equal(settings.speechHeight, 594);
  assert.equal(settings.speechSizeLocked, true);
  assert.equal(settings.speechFollowPet, false);
  assert.equal(settings.speechPositionLocked, true);
});

test('speech falls back to built-in TB Ji lines', () => {
  assert.deepEqual(getSpeechLines(sanitizeSettings({ customLines: [] })), getSpeechLines(DEFAULT_SETTINGS));
});

test('custom speech and Q弹 lines are sanitized and persisted', () => {
  const settings = sanitizeSettings({
    customLines: ['  随机台词  ', '', 42],
    pressSquashLines: ['  Q弹台词  ', '', 7],
  });
  assert.deepEqual(settings.customLines, ['随机台词', '42']);
  assert.deepEqual(settings.pressSquashLines, ['Q弹台词', '7']);
  assert.deepEqual(sanitizeSettings({ pressSquashLines: 'bad' }).pressSquashLines, []);
});

test('recycle summary reports successful items', () => {
  assert.deepEqual(
    summarizeRecycleResults([{ ok: true }, { ok: true }]),
    {
      succeeded: 2,
      failed: 0,
      title: 'TB 姬已完成回收',
      body: '已将 2 个项目送入 Windows 回收站。',
    },
  );
});

test('recycle summary reports partial failures and ignores invalid input', () => {
  assert.deepEqual(
    summarizeRecycleResults([{ ok: true }, { ok: false }, { ok: false }]),
    {
      succeeded: 1,
      failed: 2,
      title: 'TB 姬回收文件',
      body: '已送入回收站 1 个项目，2 个项目处理失败。',
    },
  );
  assert.equal(summarizeRecycleResults([]), null);
  assert.equal(summarizeRecycleResults(null), null);
});
