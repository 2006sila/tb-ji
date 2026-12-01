import { clampSpeechPosition } from '../shared/speech-layout.js';
import { createIdlePlayback } from './pet-motion.js';

const pet = document.querySelector('#pet');
const character = document.querySelector('#character');
const characterImage = character.querySelector('img');
const characterImageLayer = document.querySelector('#character-image-layer');
const characterVisual = document.querySelector('#character-visual');
const characterMedia = document.querySelector('#character-media');
const motion = createIdlePlayback(characterImage, characterMedia.querySelector('video'), schedulePointerRegionUpdate);
const speech = document.querySelector('#speech');
const dropZone = document.querySelector('#drop-zone');
const dropCount = document.querySelector('#drop-count');
const confirmPanel = document.querySelector('#confirm');
const confirmDetail = document.querySelector('#confirm-detail');
const focusDecision = document.querySelector('#focus-decision');

const builtInLines = [
  '摸摸头可以，但不要把我拖丢哦。',
  '今天也要把待办清掉一点点。',
  '盯屏幕太久了，记得活动一下。',
  '文件交给我前，要先确认哦。',
  '追鼠标模式开启后，我会努力跟上。',
  '我在这里陪你写代码。',
];
let settings;
let speechTimer;
let isDragging = false;
let dragStarted = false;
let dragMoved = false;
let dragStartRequest = Promise.resolve();
let dragCancelled = false;
let dropPaths = [];
let dropBatchKey = '';
let dropBatchActive = false;
let dropBatchAt = 0;
let dragPointer = null;
let overlayShapeFrame = 0;
let overlayShapeRevision = 0;
let overlayShapeInFlight = false;
let pendingOverlayShape;
let speechDrag = null;
let speechDragPointerId = null;
let pressTimer = 0;
let pressSequenceToken = 0;
let speechSequence = 0;
let activeSpeechPriority = -1;
let lastSpeechPayload = null;
let speechWindowVisible = false;
let avatarRequest = 0;
let avatarRetryTimer;
let avatarRetryCount = 0;
const builtInAvatarUrl = characterImage.getAttribute('src');
let moveDirection = 0;
let pointerRegionFrame = 0;
let pointerRegionGeneration = 0;
let pointerRegionInFlight = false;
let pointerRegionPending = false;
const pointerCanvas = document.createElement('canvas');
const pointerContext = pointerCanvas.getContext('2d', { willReadFrequently: true });
let idleAlpha;

function intersectRects(a, b) {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  const right = Math.min(a.x + a.width, b.x + b.width);
  const bottom = Math.min(a.y + a.height, b.y + b.height);
  if (right <= x || bottom <= y) return null;
  return { x, y, width: right - x, height: bottom - y };
}
const DRAG_THRESHOLD = 5;
const HOLD_DELAY = 140;

function refreshAvatar() {
  const request = ++avatarRequest;
  clearTimeout(avatarRetryTimer);
  avatarRetryCount = 0;
  window.tbPet.getAvatarUrl().then(url => {
    if (request !== avatarRequest) return;
    characterImage.dataset.avatarSource = url || builtInAvatarUrl;
    if (characterImage.dataset.avatarSource === builtInAvatarUrl) {
      if (characterImage.getAttribute('src') !== builtInAvatarUrl) characterImage.src = builtInAvatarUrl;
      motion.setEnabled(true);
    } else {
      const source = characterImage.dataset.avatarSource;
      characterImage.src = `${source}${source.includes('?') ? '&' : '?'}v=${request}`;
    }
  }).catch(error => {
    if (request !== avatarRequest) return;
    console.warn('[TB 姬] 头像刷新失败', error);
    if (characterImage.dataset.avatarSource && characterImage.dataset.avatarSource !== builtInAvatarUrl && avatarRetryCount < 3) {
      avatarRetryCount += 1;
      avatarRetryTimer = setTimeout(() => {
        if (request !== avatarRequest) return;
        characterImage.src = `${characterImage.dataset.avatarSource}${characterImage.dataset.avatarSource.includes('?') ? '&' : '?'}retry=${avatarRetryCount}`;
      }, 250 * avatarRetryCount);
    } else {
      characterImage.dataset.avatarSource = builtInAvatarUrl;
      characterImage.src = builtInAvatarUrl;
      motion.setEnabled(true);
    }
  });
}

function applySettings(next) {
  if (!next || typeof next !== 'object' || Array.isArray(next)) {
    console.warn('[TB 姬] 忽略无效设置快照', next);
    return false;
  }
  const avatarChanged = settings?.avatarPath !== next.avatarPath;
  settings = next;
  if (avatarChanged) {
    if (settings.avatarPath) motion.setEnabled(false);
    refreshAvatar();
  }
  document.body.classList.toggle('mirror-on-move', settings.mirrorOnMove);
  characterImageLayer.classList.toggle('facing-left', settings.mirrorOnMove && moveDirection < 0);
  if (!settings.idleStateEnabled) {
    document.body.classList.remove('idle-state', 'sleeping-state');
  }
  const pressure = settings.squashStrength / 100;
  pet.style.setProperty('--squash-width', 1 + pressure * 0.22);
  pet.style.setProperty('--squash-height', 1 - pressure * 0.82);
  speech.style.setProperty('--speech-width', `${settings.speechWidth}px`);
  speech.style.setProperty('--speech-height', `${settings.speechHeight}px`);
  pet.style.setProperty('--speech-background', settings.speechBackground);
  pet.style.setProperty('--speech-text-color', settings.speechTextColor);
  pet.style.setProperty('--speech-font-family', settings.speechFontPath ? 'TBImportedFont' : settings.speechFontFamily);
  pet.style.setProperty('--speech-opacity', settings.speechOpacity);
  document.body.classList.toggle('settings-button-hidden', settings.settingsButtonHidden);
  character.dataset.proximityMode = settings.proximityReactionMode;
  character.style.setProperty('--proximity-amplitude', String(settings.proximityReactionAmplitude / 100));
  speech.style.setProperty('--speech-image', settings.speechBackgroundImage ? `url(${settings.speechBackgroundImage})` : 'none');
  if (settings.speechAlwaysVisible) {
    clearTimeout(speech.hideTimer);
    speech.hideTimer = undefined;
    if (!speechWindowVisible && lastSpeechPayload?.message) {
      speechWindowVisible = true;
      window.tbPet.showSpeech({ ...lastSpeechPayload, visible: true });
    }
  } else if (speechWindowVisible && lastSpeechPayload?.message && !speech.hideTimer) {
    const sequence = speechSequence;
    speech.hideTimer = setTimeout(() => {
      if (sequence !== speechSequence || settings.speechAlwaysVisible) return;
      speechWindowVisible = false;
      activeSpeechPriority = -1;
      window.tbPet.showSpeech({ visible: false });
    }, 4200);
  }
  scheduleSpeech();
  positionOverlays();
  schedulePointerRegionUpdate();
  return true;
}

const builtInPressLines = ['呀？', '摸到了。', '嘿嘿。'];

function lines() {
  return settings.customLines.length ? settings.customLines : builtInLines;
}

function pressLines() {
  return settings.pressSquashLines.length ? settings.pressSquashLines : builtInPressLines;
}

function buildPointerRects() {
  const source = motion.source;
  const isImage = source === characterImage;
  if (isImage && !source.complete) return [];
  const width = isImage ? source.naturalWidth : source.videoWidth;
  const height = isImage ? source.naturalHeight : source.videoHeight;
  if (!width || !height) return [];
  const host = characterMedia.getBoundingClientRect();
  const layoutWidth = characterMedia.clientWidth;
  const layoutHeight = characterMedia.clientHeight;
  const contained = Math.min(layoutWidth / width, layoutHeight / height);
  const renderedWidth = width * contained * host.width / layoutWidth;
  const renderedHeight = height * contained * host.height / layoutHeight;
  const left = host.left + (host.width - renderedWidth) / 2;
  const top = host.bottom - renderedHeight;
  const step = 5;
  const rects = [];
  if (isImage && settings?.avatarImportMode === 'direct' && source.getAttribute('src') !== builtInAvatarUrl) {
    rects.push({ x: left, y: top, width: renderedWidth, height: renderedHeight });
  } else {
    const sampleScale = isImage ? 1 : Math.min(1, 160 / Math.max(width, height));
    const sampleWidth = Math.round(width * sampleScale);
    const sampleHeight = Math.round(height * sampleScale);
    let alpha = isImage ? undefined : idleAlpha;
    if (!alpha) {
      if (pointerCanvas.width !== sampleWidth || pointerCanvas.height !== sampleHeight) {
        pointerCanvas.width = sampleWidth;
        pointerCanvas.height = sampleHeight;
      }
      pointerContext.clearRect(0, 0, sampleWidth, sampleHeight);
      pointerContext.drawImage(source, 0, 0, sampleWidth, sampleHeight);
      alpha = pointerContext.getImageData(0, 0, sampleWidth, sampleHeight).data;
      // The idle clip holds one pose. Reuse its first frame for hit testing.
      if (!isImage) idleAlpha = alpha;
    }
    const mirrored = settings?.mirrorOnMove && moveDirection < 0;
    for (let y = 0; y < renderedHeight; y += step) {
      const sourceY = Math.floor(y * sampleHeight / renderedHeight);
      let first = -1;
      let last = -1;
      for (let x = 0; x < renderedWidth; x += step) {
        const column = Math.floor(x * sampleWidth / renderedWidth);
        const sourceX = mirrored ? sampleWidth - 1 - column : column;
        if (alpha[(sourceY * sampleWidth + sourceX) * 4 + 3] > 28) {
          if (first < 0) first = x;
          last = x;
        }
      }
      if (first >= 0) {
        rects.push({
          x: Math.max(0, left + first - 3),
          y: Math.max(0, top + y - 2),
          width: Math.min(host.width, last - first + step + 6),
          height: step + 4,
        });
      }
    }
  }
  const settingsButton = document.querySelector('#settings-toggle');
  if (settingsButton && !settingsButton.hidden && getComputedStyle(settingsButton).display !== 'none') {
    const buttonRect = settingsButton.getBoundingClientRect();
    if (buttonRect.width > 0 && buttonRect.height > 0) {
      rects.push({
        x: buttonRect.left,
        y: buttonRect.top,
        width: buttonRect.width,
        height: buttonRect.height,
      });
    }
  }
  return rects;
}

async function updatePointerRegion() {
  pointerRegionPending = true;
  if (pointerRegionInFlight) return;
  pointerRegionInFlight = true;
  try {
    while (pointerRegionPending) {
      pointerRegionPending = false;
      const generation = ++pointerRegionGeneration;
      if (motion.source === characterImage && (!characterImage.complete || !characterImage.naturalWidth)) return;
      const rects = buildPointerRects();
      if (generation !== pointerRegionGeneration) continue;
      if (!rects.length && settings?.avatarImportMode === 'direct') return;
      await window.tbPet.setPointerRegion(rects);
    }
  } finally {
    pointerRegionInFlight = false;
    if (pointerRegionPending) updatePointerRegion();
  }
}

function schedulePointerRegionUpdate() {
  cancelAnimationFrame(pointerRegionFrame);
  pointerRegionFrame = requestAnimationFrame(() => updatePointerRegion());
}

function refreshOverlayShape() {
  cancelAnimationFrame(overlayShapeFrame);
  overlayShapeFrame = requestAnimationFrame(() => {
    const revision = ++overlayShapeRevision;
    let shape = 'none';
    if (!focusDecision.hidden) {
      shape = 'full';
    } else {
      const overlays = [];
      if (!confirmPanel.hidden) overlays.push(confirmPanel.getBoundingClientRect());
      if (!focusDecision.hidden) overlays.push(focusDecision.getBoundingClientRect());
      if (speech.classList.contains('visible')) overlays.push(speech.getBoundingClientRect());
      if (overlays.length) shape = { mode: 'rects', rects: overlays.map(rect => ({ x: rect.x, y: rect.y, width: rect.width, height: rect.height })) };
    }
    pendingOverlayShape = { revision, shape };
    flushOverlayShape();
  });
}

async function flushOverlayShape() {
  if (overlayShapeInFlight || !pendingOverlayShape) return;
  const request = pendingOverlayShape;
  pendingOverlayShape = undefined;
  overlayShapeInFlight = true;
  try {
    await window.tbPet.setOverlayShape(request.shape);
  } finally {
    overlayShapeInFlight = false;
    if (pendingOverlayShape && pendingOverlayShape.revision > request.revision) flushOverlayShape();
  }
}

function positionOverlays() {
  const visual = characterImage.getBoundingClientRect();
  const viewportWidth = pet.clientWidth;
  const viewportHeight = pet.clientHeight;
  const speechWidth = Math.min(settings.speechWidth, viewportWidth);
  const speechHeight = Math.min(settings.speechHeight, viewportHeight);
  const followedPosition = {
    x: visual.left + visual.width / 2 - speechWidth / 2,
    y: visual.top - speechHeight - 12,
  };
  const savedPosition = clampSpeechPosition(
    settings.speechX,
    settings.speechY,
    speechWidth,
    speechHeight,
    viewportWidth,
    viewportHeight,
  );
  const speechPosition = settings.speechFollowPet
    ? clampSpeechPosition(followedPosition.x, followedPosition.y, speechWidth, speechHeight, viewportWidth, viewportHeight)
    : savedPosition;
  speech.style.left = `${speechPosition.x}px`;
  speech.style.top = `${speechPosition.y}px`;
  const panelWidth = Math.min(300, viewportWidth - 16);
  const panelLeft = Math.max(8, Math.min(viewportWidth - panelWidth - 8, visual.left + visual.width / 2 - panelWidth / 2));
  confirmPanel.style.left = `${panelLeft}px`;
  const confirmHeight = confirmPanel.hidden ? 0 : confirmPanel.getBoundingClientRect().height;
  confirmPanel.style.top = `${Math.max(8, Math.min(viewportHeight - confirmHeight - 8, visual.top - confirmHeight - 12))}px`;
}

async function say(message, duration = 4200, priority = 1) {
  if (!settings?.speechEnabled && priority < 3) return;
  if (priority < activeSpeechPriority) return;
  const sequence = ++speechSequence;
  activeSpeechPriority = priority;
  clearTimeout(speech.hideTimer);
  speech.hideTimer = undefined;
  lastSpeechPayload = {
    message,
    background: settings.speechBackground,
    textColor: settings.speechTextColor,
    fontFamily: settings.speechFontPath ? 'TBImportedFont' : settings.speechFontFamily,
    fontPath: settings.speechFontPath,
    textX: settings.speechTextX,
    textY: settings.speechTextY,
    backgroundImage: settings.speechBackgroundImage,
    opacity: settings.speechOpacity,
  };
  speechWindowVisible = true;
  await window.tbPet.showSpeech({ ...lastSpeechPayload, visible: true });
  if (sequence !== speechSequence || settings.speechAlwaysVisible || duration <= 0) return;
  speech.hideTimer = setTimeout(() => {
    if (sequence !== speechSequence) return;
    activeSpeechPriority = -1;
    speechWindowVisible = false;
    window.tbPet.showSpeech({ visible: false });
  }, duration);
}

function scheduleSpeech() {
  clearInterval(speechTimer);
  if (!settings?.speechEnabled) return;
  speechTimer = setInterval(() => {
    if (isDragging || !confirmPanel.hidden || document.body.classList.contains('sleeping-state')) return;
    const choices = lines();
    say(choices[Math.floor(Math.random() * choices.length)]);
  }, settings.speechIntervalMinutes * 60_000);
}

function beginSpeechDrag(event) {
  if (!speech.classList.contains('visible') || settings.speechFollowPet || settings.speechPositionLocked || event.button !== 0) return false;
  event.preventDefault();
  event.stopPropagation();
  const rect = speech.getBoundingClientRect();
  const host = pet.getBoundingClientRect();
  speechDrag = {
    id: event.pointerId,
    x: event.clientX,
    y: event.clientY,
    startX: rect.left - host.left,
    startY: rect.top - host.top,
  };
  speechDragPointerId = event.pointerId;
  speech.setPointerCapture(event.pointerId);
  speech.style.cursor = 'grabbing';
  return true;
}
speech.addEventListener('pointerdown', beginSpeechDrag);
document.addEventListener('pointerdown', event => {
  if (!speech.classList.contains('visible') || settings.speechFollowPet || settings.speechPositionLocked) return;
  const rect = speech.getBoundingClientRect();
  if (event.clientX >= rect.left && event.clientX <= rect.right && event.clientY >= rect.top && event.clientY <= rect.bottom) {
    if (beginSpeechDrag(event)) event.stopImmediatePropagation();
  }
}, true);
speech.addEventListener('pointermove', event => {
  if (!speechDrag || event.pointerId !== speechDrag.id) return;
  event.preventDefault();
  event.stopPropagation();
  const position = clampSpeechPosition(
    speechDrag.startX + event.clientX - speechDrag.x,
    speechDrag.startY + event.clientY - speechDrag.y,
    speech.offsetWidth,
    speech.offsetHeight,
    pet.clientWidth,
    pet.clientHeight,
  );
  settings.speechX = position.x;
  settings.speechY = position.y;
  positionOverlays();
  refreshOverlayShape();
});
speech.addEventListener('pointerup', async event => {
  if (!speechDrag || event.pointerId !== speechDrag.id) return;
  event.preventDefault();
  event.stopPropagation();
  speech.releasePointerCapture(event.pointerId);
  speechDrag = null;
  speechDragPointerId = null;
  speech.style.cursor = 'grab';
  await window.tbPet.updateSettings({ speechX: settings.speechX, speechY: settings.speechY });
});
speech.addEventListener('pointercancel', event => {
  if (!speechDrag || event.pointerId !== speechDrag.id) return;
  speechDrag = null;
  speechDragPointerId = null;
  speech.style.cursor = 'grab';
});
speech.addEventListener('lostpointercapture', event => {
  if (!speechDrag || event.pointerId !== speechDrag.id) return;
  speech.style.cursor = 'grab';
});

document.addEventListener('pointermove', event => {
  if (!speechDrag || event.pointerId !== speechDragPointerId) return;
  event.preventDefault();
}, true);
document.addEventListener('pointerup', event => {
  if (!speechDrag || event.pointerId !== speechDragPointerId) return;
  event.preventDefault();
}, true);

function cancelPressSquash() {
  document.body.classList.remove('idle-state', 'sleeping-state', 'wandering-state');
  clearTimeout(pressTimer);
  pressTimer = 0;
  pressSequenceToken += 1;
  character.classList.remove('pressed', 'held', 'wobble', 'wobble-combo');
  characterMedia.style.removeProperty('animation-duration');
  characterMedia.getAnimations().forEach(animation => animation.cancel());
}

function playPressSquash() {
  const modes = ['squash', 'wobble', 'combo'];
  const mode = settings.pressRandomEnabled
    ? modes[Math.floor(Math.random() * modes.length)]
    : settings.pressEffectMode || (settings.pressWobbleEnabled ? 'wobble' : 'squash');
  if (isDragging || dragMoved || settings.squashStrength === 0 && mode !== 'wobble') return;
  const token = ++pressSequenceToken;
  const randomCount = () => Math.floor(Math.random() * 10) + 1;
  let squashLeft = mode === 'squash' || mode === 'combo'
    ? settings.pressRandomCountEnabled ? randomCount() : settings.pressSquashCount
    : 0;
  let wobbleLeft = mode === 'wobble' || mode === 'combo'
    ? settings.pressRandomCountEnabled ? randomCount() : settings.pressWobbleCount
    : 0;
  if (!squashLeft && !wobbleLeft) return;

  const playNext = () => {
    if (token !== pressSequenceToken || isDragging || dragMoved || (!squashLeft && !wobbleLeft)) return;
    character.classList.remove('pressed', 'wobble', 'wobble-combo');
    void characterMedia.offsetWidth;
    let effect;
    let duration;
    if (squashLeft && wobbleLeft) {
      effect = 'wobble-combo';
      duration = 900 / settings.pressComboSpeed;
      squashLeft -= 1;
      wobbleLeft -= 1;
    } else if (squashLeft) {
      effect = 'pressed';
      duration = 330 / settings.pressSquashSpeed;
      squashLeft -= 1;
    } else {
      effect = 'wobble';
      duration = 720 / settings.pressWobbleSpeed;
      wobbleLeft -= 1;
    }
    characterMedia.style.animationDuration = `${duration}ms`;
    character.classList.add(effect);
    pressTimer = setTimeout(() => {
      if (token !== pressSequenceToken) return;
      character.classList.remove(effect);
      playNext();
    }, duration);
  };

  playNext();
}

function startHeldSquash() {
  if (!settings.pressSquashHold || settings.squashStrength === 0) return;
  character.classList.remove('pressed', 'wobble', 'wobble-combo');
  character.classList.add('held');
}

function stopHeldSquash() {
  character.classList.remove('held');
}

character.addEventListener('animationend', event => {
  if (event.target === characterMedia && !pressTimer) character.classList.remove('pressed', 'wobble', 'wobble-combo');
});
character.addEventListener('pointerdown', event => {
  if (event.button !== 0 || settings.followMouse) return;
  event.preventDefault();
  dragStartRequest = window.tbPet.dragStart().catch(() => {});
  cancelPressSquash();
  isDragging = false;
  dragStarted = false;
  dragMoved = false;
  dragCancelled = false;
  dragPointer = { x: event.screenX, y: event.screenY };
  character.setPointerCapture(event.pointerId);
  if (settings.pressSquashHold && settings.squashStrength > 0) {
    pressTimer = setTimeout(() => {
      if (dragPointer && !dragStarted && !dragMoved && !dragCancelled) startHeldSquash();
    }, HOLD_DELAY);
  }
});
character.addEventListener('pointermove', async event => {
  if (event.buttons !== 1 || settings.followMouse || !dragPointer) return;
  event.preventDefault();
  const delta = { x: event.screenX - dragPointer.x, y: event.screenY - dragPointer.y };
  if (Math.abs(delta.x) + Math.abs(delta.y) < DRAG_THRESHOLD) return;
  cancelPressSquash();
  if (!dragStarted) {
    isDragging = true;
    dragStarted = true;
    character.classList.add('dragging');
  }
  dragMoved = true;
  dragPointer = { x: event.screenX, y: event.screenY };
  await dragStartRequest;
  await window.tbPet.moveBy(delta);
});
async function finishDrag({ canceled = false } = {}) {
  const didDrag = dragStarted;
  const hadPointer = Boolean(dragPointer);
  dragPointer = null;
  isDragging = false;
  dragStarted = false;
  dragMoved = false;
  dragCancelled = false;
  character.classList.remove('dragging');
  if (!didDrag) {
    if (hadPointer) await window.tbPet.dragCancel();
    return false;
  }
  await window.tbPet.dragEnd();
  return true;
}

character.addEventListener('pointerup', async event => {
  if (event.button !== 0) return;
  event.preventDefault();
  cancelPressSquash();
  const didDrag = await finishDrag();
  if (didDrag) {
    say('新位置收到。', 1800, 2);
  } else {
    window.tbPet.reportActivity();
    playPressSquash();
    const choices = pressLines();
    say(choices[Math.floor(Math.random() * choices.length)], 1800, 3);
  }
});
character.addEventListener('pointercancel', async () => {
  cancelPressSquash();
  await finishDrag({ canceled: true });
});
character.addEventListener('lostpointercapture', async () => {
  if (!dragPointer) return;
  clearTimeout(pressTimer);
  pressTimer = 0;
  cancelPressSquash();
  await finishDrag({ canceled: true });
});
async function cancelInterruptedDrag() {
  if (!dragPointer) return;
  clearTimeout(pressTimer);
  pressTimer = 0;
  cancelPressSquash();
  await finishDrag({ canceled: true });
}
window.addEventListener('blur', () => { cancelInterruptedDrag(); });
document.addEventListener('visibilitychange', () => { if (document.hidden) cancelInterruptedDrag(); });
window.addEventListener('pagehide', () => { cancelInterruptedDrag(); });
character.addEventListener('contextmenu', event => {
  event.preventDefault();
  window.tbPet.showMenu();
});

for (const eventName of ['dragenter', 'dragover']) {
  pet.addEventListener(eventName, event => {
    event.preventDefault();
    window.tbPet.reportActivity();
    if (settings.followMouse || !settings.recycleDropEnabled) {
      dropZone.classList.remove('active');
      return;
    }
    const files = [...event.dataTransfer.files];
    dropZone.classList.add('active');
    dropCount.textContent = files.length ? ` ${files.length} 个项目` : '';
  });
}
for (const eventName of ['dragleave', 'dragend']) {
  pet.addEventListener(eventName, event => {
    if (event.target === pet || event.type === 'dragend') dropZone.classList.remove('active');
  });
}
function normalizeDroppedPaths(paths) {
  const unique = new Map();
  for (const path of paths) {
    if (typeof path !== 'string' || !path.trim()) continue;
    const value = path.trim().replaceAll('/', '\\');
    unique.set(value.toLowerCase(), value);
  }
  return [...unique.values()];
}

async function recycleDroppedPaths() {
  const batch = [...dropPaths];
  if (!batch.length) return [];
  const results = await window.tbPet.recycle(batch);
  const succeeded = results.filter(result => result.ok).length;
  const failed = results.length - succeeded;
  confirmPanel.hidden = true;
  dropPaths = [];
  dropBatchActive = false;
  refreshOverlayShape();
  say(failed ? `${succeeded} 个项目已回收，${failed} 个未能处理。` : `${succeeded} 个项目已送入回收站。`, 5000, 4);
  return results;
}

async function handleDroppedPaths(paths) {
  if (settings.followMouse || !settings.recycleDropEnabled) return;
  const batch = normalizeDroppedPaths(paths);
  if (!batch.length) return say('没有收到可处理的本地文件。');
  const key = batch.map(path => path.toLowerCase()).sort().join('|');
  const now = Date.now();
  if (dropBatchActive || key === dropBatchKey && now - dropBatchAt < 1000) return;
  dropBatchActive = true;
  dropBatchKey = key;
  dropBatchAt = now;
  dropPaths = batch;
  if (settings.recycleDropSkipConfirmation) {
    await recycleDroppedPaths();
    return;
  }
  confirmDetail.textContent = `将把 ${batch.length} 个项目送入 Windows 回收站，可从回收站还原。`;
  confirmPanel.hidden = false;
  positionOverlays();
  refreshOverlayShape();
}

pet.addEventListener('drop', async event => {
  event.preventDefault();
  window.tbPet.reportActivity();
  dropZone.classList.remove('active');
  await handleDroppedPaths([...event.dataTransfer.files].map(file => window.tbPet.pathForFile(file)));
});

document.querySelector('#confirm-cancel').addEventListener('click', async () => {
  confirmPanel.hidden = true;
  dropPaths = [];
  dropBatchActive = false;
  refreshOverlayShape();
  say('好，文件留在原处。');
});
document.querySelector('#confirm-recycle').addEventListener('click', recycleDroppedPaths);

function handleNativeDrop(payload) {
  const paths = Array.isArray(payload?.paths) ? payload.paths : [];
  handleDroppedPaths(paths);
}
window.tbPet.onNativeDrop(handleNativeDrop);

async function handleFocusAction(action) {
  focusDecision.hidden = true;
  refreshOverlayShape();
  await window.tbPet.focusAction(action);
}

document.querySelector('#focus-break').addEventListener('click', () => handleFocusAction('break'));
document.querySelector('#focus-snooze').addEventListener('click', () => handleFocusAction('snooze'));
document.querySelector('#focus-skip').addEventListener('click', () => handleFocusAction('skip'));

document.querySelector('#settings-toggle').addEventListener('click', () => {
  window.tbPet.openSettings().catch(error => console.warn('[TB 姬] 设置窗口打开失败', error));
});
characterImage.addEventListener('load', () => {
  characterVisual.classList.toggle('custom-avatar', characterImage.getAttribute('src') !== builtInAvatarUrl);
  schedulePointerRegionUpdate();
  refreshOverlayShape();
});
characterImage.addEventListener('error', () => {
  if (characterImage.dataset.avatarSource !== builtInAvatarUrl && avatarRetryCount < 3) {
    avatarRetryCount += 1;
    clearTimeout(avatarRetryTimer);
    avatarRetryTimer = setTimeout(() => {
      const source = characterImage.dataset.avatarSource;
      if (!source) return;
      characterImage.src = `${source}${source.includes('?') ? '&' : '?'}retry=${avatarRetryCount}`;
    }, 250 * avatarRetryCount);
  } else if (characterImage.dataset.avatarSource !== builtInAvatarUrl) {
    characterImage.dataset.avatarSource = builtInAvatarUrl;
    characterImage.src = builtInAvatarUrl;
    motion.setEnabled(true);
  }
  schedulePointerRegionUpdate();
});
window.addEventListener('resize', schedulePointerRegionUpdate);
window.tbPet.onSettingsChanged(applySettings);
window.tbPet.onIdleStateChanged(state => {
  const next = settings?.idleStateEnabled ? state?.state : 'awake';
  document.body.classList.toggle('idle-state', next === 'idle');
  document.body.classList.toggle('sleeping-state', next === 'sleeping');
  if (next !== 'awake') document.body.classList.remove('wandering-state');
  if (next === 'awake') characterVisual.getAnimations().forEach(animation => animation.cancel());
});
window.tbPet.onWanderStateChanged(state => {
  const active = Boolean(state?.active) && settings?.wanderEnabled && !isDragging;
  document.body.classList.toggle('wandering-state', active);
  character.dataset.wanderDirection = state?.direction < 0 ? 'left' : 'right';
});
window.tbPet.onFocusStateChanged(state => {
  const active = ['focusing', 'breaking'].includes(state?.state);
  document.body.classList.toggle('focus-state', active);
  document.body.classList.toggle('break-state', state?.state === 'breaking');
  if (state?.state === 'decision') {
    focusDecision.hidden = false;
    document.body.classList.remove('wandering-state');
    positionOverlays();
    refreshOverlayShape();
    window.tbPet.showSpeech({ visible: false });
  } else if (focusDecision && !focusDecision.hidden) {
    focusDecision.hidden = true;
    activeSpeechPriority = -1;
    refreshOverlayShape();
  }
  if (state?.state === 'focusing') say('专注开始，加油。', 2200, 4);
  if (state?.state === 'breaking') say('休息开始，放松一下吧。', 2200, 4);
});
window.tbPet.onMoveDirectionChanged(state => {
  if (!state?.direction) return;
  moveDirection = state.direction < 0 ? -1 : 1;
  characterImageLayer.classList.toggle('facing-left', settings?.mirrorOnMove && moveDirection < 0);
  schedulePointerRegionUpdate();
});
window.tbPet.onProximityChanged(state => {
  const near = Boolean(state?.near) && !settings?.followMouse && settings.proximityReactionAmplitude > 0;
  const direction = settings.proximityReactionMode === 'avoid' ? -(state.direction || 0) : (state.direction || 0);
  character.classList.toggle('proximity-near', near);
  character.classList.toggle('proximity-left', near && direction < 0);
  character.classList.toggle('proximity-right', near && direction > 0);
  character.style.setProperty('--proximity-intensity', near ? String(state.intensity || 0) : '0');
});
async function loadInitialSettings() {
  const deadline = Date.now() + 3000;
  do {
    const [ready, snapshot] = await Promise.all([
      window.tbPet.isInitialSettingsReady(),
      window.tbPet.getSettings(),
    ]);
    if (ready && applySettings(snapshot)) return true;
    await new Promise(resolve => setTimeout(resolve, 25));
  } while (Date.now() < deadline);
  return applySettings(await window.tbPet.getSettings());
}

try {
  if (!await loadInitialSettings()) {
    throw new Error('未收到有效的初始设置');
  }
} catch (error) {
  console.error('[TB 姬] 初始设置加载失败', error);
} finally {
  try {
    await window.tbPet.rendererReady();
  } catch (error) {
    console.warn('[TB 姬] 调度器启动信号失败', error);
  }
}
window.tbPet.getFocusState().then(state => {
  if (state?.state === 'decision') {
    focusDecision.hidden = false;
    positionOverlays();
    refreshOverlayShape();
  }
}).catch(error => console.warn('[TB 姬] 专注状态初始化失败', error));
refreshAvatar();
schedulePointerRegionUpdate();
refreshOverlayShape();
setTimeout(() => say('TB 姬已上线。'), 800);
