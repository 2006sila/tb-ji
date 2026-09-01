if (window.__TAURI__) {
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const callbacks = new Map();
const subscriptions = new Map();

function subscribe(channel, callback) {
  let listeners = callbacks.get(channel);
  if (!listeners) {
    listeners = new Set();
    callbacks.set(channel, listeners);
    const pending = listen(channel, event => {
      for (const listener of listeners) listener(event.payload);
    });
    subscriptions.set(channel, pending);
    pending.catch(() => {
      subscriptions.delete(channel);
      callbacks.delete(channel);
    });
  }
  listeners.add(callback);
  return () => {
    listeners.delete(callback);
    if (!listeners.size) {
      callbacks.delete(channel);
      const pending = subscriptions.get(channel);
      subscriptions.delete(channel);
      Promise.resolve(pending).then(unlisten => unlisten?.()).catch(() => {});
    }
  };
}

const command = (name, payload) => payload === undefined ? invoke(name) : invoke(name, payload);

function assetUrl(path) {
  if (typeof path !== 'string' || !path || path.startsWith('../') || path.startsWith('http://') || path.startsWith('https://')) return path;
  return window.__TAURI__.core.convertFileSrc(path, 'asset');
}

function renderSettings(settings) {
  if (!settings || typeof settings !== 'object') return settings;
  return {
    ...settings,
    avatarPath: assetUrl(settings.avatarPath),
    speechFontPath: assetUrl(settings.speechFontPath),
    speechBackgroundImage: assetUrl(settings.speechBackgroundImage),
  };
}

window.tbPet = {
  getSettings: () => command('settings_get').then(renderSettings),
  isInitialSettingsReady: () => command('settings_initial_ready'),
  updateSettings: patch => command('settings_update', { patch }).then(renderSettings),
  getAvatarUrl: () => command('avatar_url').then(assetUrl),
  getToolkitStatus: () => command('toolkit_status'),
  setPointerRegion: rects => command('set_pointer_region', { rects }),
  setOverlayShape: shape => command('set_overlay_shape', { shape }),
  dragStart: () => command('pet_drag_start'),
  moveBy: delta => command('pet_move_by', { delta }),
  dragEnd: () => command('pet_drag_end'),
  dragCancel: () => command('pet_drag_cancel'),
  reportActivity: () => command('pet_activity'),
  rendererReady: () => command('pet_renderer_ready'),
  pinToBottom: () => command('pet_bottom_pin'),
  recycle: paths => command('recycle_paths', { paths }),
  pathForFile: file => file?.path || '',
  showMenu: () => command('show_menu'),
  openSettings: () => command('open_settings'),
  closeSettings: () => command('close_settings'),
  chooseAvatar: () => command('choose_avatar'),
  resetAvatar: () => command('reset_avatar'),
  chooseSpeechBackground: () => command('choose_speech_background'),
  clearSpeechBackground: () => command('clear_speech_background'),
  chooseSpeechFont: () => command('choose_speech_font'),
  clearSpeechFont: () => command('clear_speech_font'),
  moveSpeechBy: delta => command('speech_move_by', { delta }),
  speechReady: () => command('speech_ready'),
  showSpeech: payload => command('show_speech', { payload }),
  getFocusState: () => command('focus_get'),
  focusAction: action => command('focus_action', { action }),
  onSettingsChanged: callback => subscribe('settings:changed', settings => callback(renderSettings(settings))),
  onProximityChanged: callback => subscribe('pet:proximity', callback),
  onIdleStateChanged: callback => subscribe('pet:idle-state', callback),
  onWanderStateChanged: callback => subscribe('pet:wander-state', callback),
  onMoveDirectionChanged: callback => subscribe('pet:move-direction', callback),
  onSettingsOpen: callback => subscribe('settings:open', callback),
  onSettingsClose: callback => subscribe('settings:close', callback),
  onSpeechChanged: callback => subscribe('speech:content', callback),
  onNativeDrop: callback => subscribe('pet:native-drop', callback),
  onToolkitStatus: callback => subscribe('toolkit:status', callback),
  onFocusStateChanged: callback => subscribe('pet:focus-state', callback),
  onSettingsFocusStateChanged: callback => subscribe('focus:state', callback),
};
}
