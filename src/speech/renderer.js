const speech = document.querySelector('#speech');
let drag = null;
let speechFollowPet = true;
let speechPositionLocked = false;

if (!window.tbPet) {
  document.body.textContent = 'TB 姬对话框未能连接到 Tauri bridge。';
  throw new Error('Tauri bridge 未加载');
}

function apply(payload = {}) {
  speech.textContent = payload.message || '';
  speech.style.setProperty('--speech-background', payload.background || '#2c1f3b');
  speech.style.setProperty('--speech-text-color', payload.textColor || '#fff');
  speech.style.setProperty('--speech-font-family', payload.fontFamily || 'Microsoft YaHei UI');
  speech.style.setProperty('--speech-text-x', `${payload.textX || 0}px`);
  speech.style.setProperty('--speech-text-y', `${payload.textY || 0}px`);
  const importedFont = document.querySelector('#imported-font');
  if (payload.fontPath) {
    const style = importedFont || document.head.appendChild(Object.assign(document.createElement('style'), { id: 'imported-font' }));
    style.textContent = `@font-face { font-family: TBImportedFont; src: url("${payload.fontPath}"); }`;
  } else {
    importedFont?.remove();
  }
  speech.style.setProperty('--speech-opacity', payload.opacity ?? 0.93);
  speech.style.setProperty('--speech-image', payload.backgroundImage ? `url(${payload.backgroundImage})` : 'none');
  speech.classList.toggle('visible', payload.visible !== false && Boolean(payload.message));
  speech.setAttribute('aria-hidden', payload.visible === false || !payload.message ? 'true' : 'false');
}

let currentPayload = {};
window.tbPet.onSpeechChanged(payload => {
  currentPayload = { ...currentPayload, ...payload };
  apply(currentPayload);
});
function applySettings(settings) {
  speechFollowPet = Boolean(settings.speechFollowPet);
  speechPositionLocked = Boolean(settings.speechPositionLocked);
  if ((speechFollowPet || speechPositionLocked) && drag) stopDrag();
  speech.style.cursor = speechFollowPet || speechPositionLocked ? 'default' : 'grab';
  currentPayload = {
    ...currentPayload,
    background: settings.speechBackground,
    textColor: settings.speechTextColor,
    fontFamily: settings.speechFontPath ? 'TBImportedFont' : settings.speechFontFamily,
    fontPath: settings.speechFontPath,
    backgroundImage: settings.speechBackgroundImage,
    opacity: settings.speechOpacity,
    textX: settings.speechTextX,
    textY: settings.speechTextY,
  };
  apply(currentPayload);
}
window.tbPet.onSettingsChanged(applySettings);
applySettings(await window.tbPet.getSettings());
await window.tbPet.speechReady();
speech.addEventListener('pointerdown', event => {
  if (event.button !== 0 || !speech.classList.contains('visible') || speechFollowPet || speechPositionLocked) return;
  event.preventDefault();
  drag = { x: event.screenX, y: event.screenY };
  speech.setPointerCapture(event.pointerId);
  speech.style.cursor = 'grabbing';
});
speech.addEventListener('pointermove', async event => {
  if (!drag || event.buttons !== 1) return;
  event.preventDefault();
  const delta = { x: event.screenX - drag.x, y: event.screenY - drag.y };
  drag = { x: event.screenX, y: event.screenY };
  await window.tbPet.moveSpeechBy(delta);
});
function stopDrag() {
  drag = null;
  speech.style.cursor = 'grab';
}
speech.addEventListener('pointerup', stopDrag);
speech.addEventListener('pointercancel', stopDrag);
speech.addEventListener('lostpointercapture', stopDrag);
