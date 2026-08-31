export function clampSpeechPosition(x, y, speechWidth, speechHeight, viewportWidth, viewportHeight) {
  const maxX = Math.max(0, viewportWidth - speechWidth);
  const maxY = Math.max(0, viewportHeight - speechHeight);
  return {
    x: Math.max(0, Math.min(maxX, Math.round(x))),
    y: Math.max(0, Math.min(maxY, Math.round(y))),
  };
}
