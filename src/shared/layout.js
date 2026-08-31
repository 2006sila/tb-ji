export const PET_BASE_WIDTH = 610;
export const PET_BASE_HEIGHT = 610;
export const PET_MIN_WIDTH = 180;
export const PET_MIN_HEIGHT = 180;

export function getPetWindowSize(scale) {
  const value = Number.isFinite(scale) ? scale : 1;
  return {
    width: Math.max(PET_MIN_WIDTH, Math.round(PET_BASE_WIDTH * value)),
    height: Math.max(PET_MIN_HEIGHT, Math.round(PET_BASE_HEIGHT * value)),
  };
}

export function clampWindowPosition(x, y, width, height, workArea) {
  const maxX = Math.max(workArea.x, workArea.x + workArea.width - width);
  const maxY = Math.max(workArea.y, workArea.y + workArea.height - height);
  return {
    x: Math.round(Math.min(Math.max(x, workArea.x), maxX)),
    y: Math.round(Math.min(Math.max(y, workArea.y), maxY)),
  };
}

export function snapWindowToWorkArea(x, y, width, height, workArea, distance) {
  const threshold = Math.max(0, Number.isFinite(distance) ? distance : 0);
  const clamped = clampWindowPosition(x, y, width, height, workArea);
  const right = workArea.x + workArea.width - width;
  const bottom = workArea.y + workArea.height - height;
  const candidates = [
    { edge: 'left', x: workArea.x, y: clamped.y, delta: Math.abs(clamped.x - workArea.x) },
    { edge: 'right', x: right, y: clamped.y, delta: Math.abs(clamped.x - right) },
    { edge: 'top', x: clamped.x, y: workArea.y, delta: Math.abs(clamped.y - workArea.y) },
    { edge: 'bottom', x: clamped.x, y: bottom, delta: Math.abs(clamped.y - bottom) },
  ];
  const nearest = candidates.reduce((best, candidate) => candidate.delta < best.delta ? candidate : best);
  return nearest.delta <= threshold ? { x: Math.round(nearest.x), y: Math.round(nearest.y), edge: nearest.edge } : { ...clamped, edge: null };
}

export function nearestWorkAreaPosition(bounds, workArea) {
  const clamped = clampWindowPosition(bounds.x, bounds.y, bounds.width, bounds.height, workArea);
  const right = workArea.x + workArea.width - bounds.width;
  const bottom = workArea.y + workArea.height - bounds.height;
  const candidates = [
    { edge: 'left', x: workArea.x, y: clamped.y, distance: Math.abs(clamped.x - workArea.x) },
    { edge: 'right', x: right, y: clamped.y, distance: Math.abs(clamped.x - right) },
    { edge: 'top', x: clamped.x, y: workArea.y, distance: Math.abs(clamped.y - workArea.y) },
    { edge: 'bottom', x: clamped.x, y: bottom, distance: Math.abs(clamped.y - bottom) },
  ];
  const nearest = candidates.reduce((best, candidate) => candidate.distance < best.distance ? candidate : best);
  return { x: Math.round(nearest.x), y: Math.round(nearest.y), edge: nearest.edge };
}

export function returnToWorkAreaEdge(bounds, workArea, edge) {
  const position = clampWindowPosition(
    bounds.x,
    bounds.y,
    bounds.width,
    bounds.height,
    workArea,
  );
  const right = workArea.x + workArea.width - bounds.width;
  const bottom = workArea.y + workArea.height - bounds.height;
  if (edge === 'left') return { x: workArea.x, y: position.y };
  if (edge === 'right') return { x: right, y: position.y };
  if (edge === 'top') return { x: position.x, y: workArea.y };
  if (edge === 'bottom') return { x: position.x, y: bottom };
  return position;
}

export function getNearestWorkAreaEdge(bounds, workArea, tolerance = 24) {
  const right = workArea.x + workArea.width;
  const bottom = workArea.y + workArea.height;
  const distances = [
    { edge: 'left', distance: Math.abs(bounds.x - workArea.x) },
    { edge: 'right', distance: Math.abs(right - (bounds.x + bounds.width)) },
    { edge: 'top', distance: Math.abs(bounds.y - workArea.y) },
    { edge: 'bottom', distance: Math.abs(bottom - (bounds.y + bounds.height)) },
  ];
  const nearest = distances.reduce((best, item) => item.distance < best.distance ? item : best);
  return nearest.distance <= tolerance ? nearest.edge : null;
}

export function getPeekVisibleRect(width, height, edge, visiblePixels) {
  const safeWidth = Math.max(1, Math.round(Number.isFinite(width) ? width : 1));
  const safeHeight = Math.max(1, Math.round(Number.isFinite(height) ? height : 1));
  const visible = Math.max(1, Math.min(Math.round(Number.isFinite(visiblePixels) ? visiblePixels : 1), Math.max(safeWidth, safeHeight)));
  if (edge === 'left') return { x: Math.max(0, safeWidth - visible), y: 0, width: Math.min(safeWidth, visible), height: safeHeight };
  if (edge === 'right') return { x: 0, y: 0, width: Math.min(safeWidth, visible), height: safeHeight };
  if (edge === 'top') return { x: 0, y: Math.max(0, safeHeight - visible), width: safeWidth, height: Math.min(safeHeight, visible) };
  if (edge === 'bottom') return { x: 0, y: 0, width: safeWidth, height: Math.min(safeHeight, visible) };
  return { x: 0, y: 0, width: safeWidth, height: safeHeight };
}

export function getPeekPosition(bounds, workArea, edge, visiblePixels) {
  const visible = Math.max(1, Math.round(visiblePixels));
  const right = workArea.x + workArea.width;
  const bottom = workArea.y + workArea.height;
  if (edge === 'left') return { x: workArea.x - bounds.width + visible, y: bounds.y };
  if (edge === 'right') return { x: right - visible, y: bounds.y };
  if (edge === 'top') return { x: bounds.x, y: workArea.y - bounds.height + visible };
  if (edge === 'bottom') return { x: bounds.x, y: bottom - visible };
  return { x: bounds.x, y: bounds.y };
}

export function shouldRestorePeek(cursor, workArea, edge, triggerDistance) {
  const distance = Math.max(0, Number.isFinite(triggerDistance) ? triggerDistance : 0);
  if (edge === 'left') return cursor.x <= workArea.x + distance;
  if (edge === 'right') return cursor.x >= workArea.x + workArea.width - distance;
  if (edge === 'top') return cursor.y <= workArea.y + distance;
  if (edge === 'bottom') return cursor.y >= workArea.y + workArea.height - distance;
  return false;
}

export function distanceToWindow(cursor, bounds) {
  const dx = Math.max(bounds.x - cursor.x, 0, cursor.x - (bounds.x + bounds.width));
  const dy = Math.max(bounds.y - cursor.y, 0, cursor.y - (bounds.y + bounds.height));
  return Math.hypot(dx, dy);
}

export function isWindowVisibleOnWorkAreas(bounds, workAreas, minimumVisible = 24) {
  return Array.isArray(workAreas) && workAreas.some(area => {
    const left = Math.max(bounds.x, area.x);
    const top = Math.max(bounds.y, area.y);
    const right = Math.min(bounds.x + bounds.width, area.x + area.width);
    const bottom = Math.min(bounds.y + bounds.height, area.y + area.height);
    return right - left >= minimumVisible && bottom - top >= minimumVisible;
  });
}

export function getDragDelta(previous, current) {
  if (!previous || !current) return { x: 0, y: 0 };
  return {
    x: current.x - previous.x,
    y: current.y - previous.y,
  };
}
