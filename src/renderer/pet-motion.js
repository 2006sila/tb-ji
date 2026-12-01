const idleUrl = '../assets/motion/idle.webm';

export function createIdlePlayback(image, video, onSourceChanged) {
  let playback;
  let frameId = 0;

  function stop() {
    playback.abort();
    playback = undefined;
    video.cancelVideoFrameCallback(frameId);
    video.pause();
    video.classList.remove('active');
    video.removeAttribute('src');
    video.load();
    image.hidden = false;
    onSourceChanged();
  }

  return {
    get source() { return image.hidden ? video : image; },
    setEnabled(enabled) {
      if (enabled === Boolean(playback)) return;
      if (!enabled) {
        stop();
        return;
      }

      playback = new AbortController();
      const { signal } = playback;
      const failed = error => {
        if (signal.aborted) return;
        console.error(`[TB 姬] 待机播放失败 (${idleUrl})`, error);
        stop();
      };
      const painted = () => {
        if (signal.aborted) return;
        video.classList.add('active');
        image.hidden = true;
        onSourceChanged();
      };
      video.addEventListener('error', () => failed(video.error), { signal });
      video.src = idleUrl;
      frameId = video.requestVideoFrameCallback(painted);
      video.play().catch(failed);
    },
  };
}
