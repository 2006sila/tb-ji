import { clampWindowPosition } from './layout.js';

export const WANDER_PRESETS = Object.freeze({
  quiet: { minDelaySeconds: 300, maxDelaySeconds: 720, distancePx: 110, moveDurationSeconds: 1, pauseSeconds: 0 },
  occasional: { minDelaySeconds: 120, maxDelaySeconds: 360, distancePx: 190, moveDurationSeconds: 1, pauseSeconds: 0 },
  active: { minDelaySeconds: 45, maxDelaySeconds: 150, distancePx: 280, moveDurationSeconds: 1, pauseSeconds: 0 },
});

export const WANDER_CONTINUOUS_DURATIONS = Object.freeze([0, 5, 10, 30, 60]);

export function resolveWanderProfile(settings) {
  const preset = WANDER_PRESETS[settings.wanderMode];
  const customId = settings.wanderMode === 'custom' ? null : settings.wanderMode;
  const custom = customId ? settings.wanderCustomProfiles?.[customId] : null;
  if (custom) {
    return {
      minDelaySeconds: custom.minDelaySeconds,
      maxDelaySeconds: custom.maxDelaySeconds,
      distancePx: custom.distancePx,
      edgeMode: custom.edgeMode,
      continuousEnabled: custom.continuousEnabled,
      continuousDurationSeconds: custom.continuousDurationSeconds,
      moveDurationSeconds: custom.moveDurationSeconds,
      pauseSeconds: custom.pauseSeconds,
    };
  }
  if (settings.wanderMode !== 'custom' && preset) return { ...preset };
  return {
    minDelaySeconds: settings.wanderMinDelaySeconds,
    maxDelaySeconds: settings.wanderMaxDelaySeconds,
    distancePx: settings.wanderDistancePx,
    edgeMode: settings.wanderEdgeMode,
    continuousEnabled: settings.wanderContinuousEnabled,
    continuousDurationSeconds: settings.wanderContinuousDurationSeconds,
    moveDurationSeconds: settings.wanderMoveDurationSeconds ?? 1,
    pauseSeconds: settings.wanderPauseSeconds ?? 0,
  };
}

export function chooseWanderDelaySeconds(profile, random = Math.random()) {
  const value = Math.max(0, Math.min(1, Number(random) || 0));
  return Math.round(profile.minDelaySeconds + (profile.maxDelaySeconds - profile.minDelaySeconds) * value);
}

export function getWanderTarget(bounds, workArea, distance, edgeMode = 'free', randomX = 0.5, randomY = 0.5, edge = null) {
  const amount = Math.max(1, Math.round(distance));
  const clamped = clampWindowPosition(bounds.x, bounds.y, bounds.width, bounds.height, workArea);
  if (edgeMode === 'stay-on-edge') {
    const side = edge || nearestEdgeForWander(bounds, workArea);
    const maxX = workArea.x + workArea.width - bounds.width;
    const maxY = workArea.y + workArea.height - bounds.height;
    if (side === 'left' || side === 'right') {
      const base = side === 'left' ? workArea.x : maxX;
      return clampWindowPosition(
        base,
        clamped.y + (Math.max(0, Math.min(1, randomY)) - 0.5) * amount * 2,
        bounds.width,
        bounds.height,
        workArea,
      );
    }
    const base = side === 'top' ? workArea.y : maxY;
    return clampWindowPosition(
      clamped.x + (Math.max(0, Math.min(1, randomX)) - 0.5) * amount * 2,
      base,
      bounds.width,
      bounds.height,
      workArea,
    );
  }
  return clampWindowPosition(
    bounds.x + (Math.max(0, Math.min(1, randomX)) - 0.5) * amount * 2,
    bounds.y + (Math.max(0, Math.min(1, randomY)) - 0.5) * amount * 2,
    bounds.width,
    bounds.height,
    workArea,
  );
}

export function nearestEdgeForWander(bounds, workArea) {
  const right = workArea.x + workArea.width - bounds.width;
  const bottom = workArea.y + workArea.height - bounds.height;
  const values = [
    ['left', Math.abs(bounds.x - workArea.x)],
    ['right', Math.abs(bounds.x - right)],
    ['top', Math.abs(bounds.y - workArea.y)],
    ['bottom', Math.abs(bounds.y - bottom)],
  ];
  return values.reduce((best, item) => item[1] < best[1] ? item : best)[0];
}
