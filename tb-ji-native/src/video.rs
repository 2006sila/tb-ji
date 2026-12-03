use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::mpsc::{self, Receiver, Sender},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::motion::{Catalog, Source};
use crate::{
    config::{self, AvatarMode},
    images::{self, Avatar},
};

pub const FRAME_READY: u32 = WM_APP + 1;

extern "C" {
    fn tbji_video_open(
        path: *const c_char,
        width: i32,
        height: i32,
        still: i32,
        error: *mut c_char,
        capacity: usize,
    ) -> *mut c_void;
    fn tbji_video_read(
        video: *mut c_void,
        canvas: i32,
        pixels: *mut u8,
        pts: *mut i64,
        duration: *mut i64,
        error: *mut c_char,
        capacity: usize,
    ) -> i32;
    fn tbji_video_close(video: *mut c_void);
}

pub struct Frame {
    pub pixels: Vec<u8>,
    pub canvas: u32,
    pub pts: i64,
    pub duration: Duration,
}

pub(super) fn preview_frame(source: &Source, canvas: u32) -> Result<Frame, String> {
    Decoder::open(source, true)?
        .read(canvas, Vec::new())?
        .ok_or_else(|| format!("{}: missing first frame", source.path.display()))
}

struct Decoder {
    handle: NonNull<c_void>,
    path: PathBuf,
    next_pts: i64,
}

impl Decoder {
    fn open(source: &Source, still: bool) -> Result<Self, String> {
        let path = &source.path;
        if !path.is_file() {
            return Err(format!("{}: expected a local media file", path.display()));
        }
        let file_name = CString::new(path.to_str().ok_or("media path is not valid Unicode")?)
            .map_err(|error| error.to_string())?;
        let mut error = [0; 512];
        let handle = unsafe {
            tbji_video_open(
                file_name.as_ptr(),
                source.canvas[0] as i32,
                source.canvas[1] as i32,
                i32::from(still),
                error.as_mut_ptr(),
                error.len(),
            )
        };
        let handle = NonNull::new(handle).ok_or_else(|| media_error(path, &error))?;
        Ok(Self {
            handle,
            path: path.clone(),
            next_pts: 0,
        })
    }

    fn read(&mut self, canvas: u32, mut pixels: Vec<u8>) -> Result<Option<Frame>, String> {
        let bytes = (canvas * canvas * 4) as usize;
        // Keep tail padding available for FFmpeg's SIMD paths.
        pixels.resize(bytes + 64, 0);
        let (mut pts, mut duration) = (0, 0);
        let mut error = [0; 512];
        let result = unsafe {
            tbji_video_read(
                self.handle.as_ptr(),
                canvas as i32,
                pixels.as_mut_ptr(),
                &mut pts,
                &mut duration,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        match result {
            1 => {
                if pts == i64::MIN {
                    pts = self.next_pts;
                }
                self.next_pts = pts.saturating_add(duration);
                pixels.truncate(bytes);
                Ok(Some(Frame {
                    pixels,
                    canvas,
                    pts,
                    duration: Duration::from_micros(duration as u64),
                }))
            }
            0 => Ok(None),
            _ => Err(media_error(&self.path, &error)),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { tbji_video_close(self.handle.as_ptr()) }
    }
}

fn media_error(path: &Path, error: &[c_char]) -> String {
    format!(
        "{}: {}",
        path.display(),
        unsafe { CStr::from_ptr(error.as_ptr()) }.to_string_lossy()
    )
}

pub struct ImageRequest {
    pub path: PathBuf,
    pub import_dir: Option<PathBuf>,
}

impl ImageRequest {
    fn load<T>(
        &self,
        load: impl FnOnce(&Path) -> crate::Result<T>,
    ) -> Result<(T, PathBuf), String> {
        let result = match &self.import_dir {
            Some(directory) => config::import_asset(&self.path, directory, "img", load),
            None => load(&self.path).map(|asset| (asset, self.path.clone())),
        };
        result.map_err(|error| format!("{}: {error}", self.path.display()))
    }
}

enum PlaybackDecoder {
    WebM(Decoder),
    Image(Avatar),
}

pub struct PreparedAvatar {
    pub frame: Frame,
    pub animated: bool,
    pub path: PathBuf,
}

pub enum Request {
    Prepare(u64, Option<usize>, u32),
    Avatar(u64, ImageRequest, AvatarMode, u32),
    Background(u64, ImageRequest),
    Accept(u64),
    Next(u64, u32, Vec<u8>),
    Clear,
    Stop,
}

pub enum Response {
    Prepared(u64, Result<Frame, String>),
    Avatar(u64, Result<PreparedAvatar, String>),
    Background(u64, Result<(image::RgbaImage, PathBuf), String>),
    Next(u64, Result<Option<Frame>, String>),
}

pub struct Worker {
    pub requests: Sender<Request>,
    pub responses: Receiver<Response>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(hwnd: usize, catalog: Arc<Catalog>) -> Result<Self, std::io::Error> {
        let (requests, input) = mpsc::channel();
        let (output, responses) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("pet-media".into())
            .spawn(move || {
                let mut active: Option<(u64, PlaybackDecoder)> = None;
                let mut prepared: Option<(u64, PlaybackDecoder)> = None;
                while let Ok(request) = input.recv() {
                    let reply = match request {
                        Request::Prepare(id, clip, canvas) => {
                            drop(prepared.take());
                            let source = clip
                                .map_or(&catalog.fallback, |index| &catalog.actions[index].source);
                            let result =
                                Decoder::open(source, clip.is_none()).and_then(|mut decoder| {
                                    let frame =
                                        decoder.read(canvas, Vec::new())?.ok_or_else(|| {
                                            format!(
                                                "{}: missing first frame",
                                                source.path.display()
                                            )
                                        })?;
                                    if clip.is_some() {
                                        prepared = Some((id, PlaybackDecoder::WebM(decoder)));
                                    }
                                    Ok(frame)
                                });
                            Response::Prepared(id, result)
                        }
                        Request::Avatar(id, source, mode, canvas) => {
                            drop(prepared.take());
                            let result = source
                                .load(|path| Avatar::open(path, mode == AvatarMode::Direct, canvas))
                                .map(|((frame, animation), path)| {
                                    let animated = animation.is_some();
                                    prepared = animation
                                        .map(|decoder| (id, PlaybackDecoder::Image(decoder)));
                                    PreparedAvatar {
                                        frame,
                                        animated,
                                        path,
                                    }
                                });
                            Response::Avatar(id, result)
                        }
                        Request::Background(id, source) => {
                            Response::Background(id, source.load(images::background))
                        }
                        Request::Accept(id) => {
                            if prepared.as_ref().is_some_and(|(key, _)| *key == id) {
                                active = prepared.take();
                            }
                            continue;
                        }
                        Request::Next(id, canvas, pixels) => {
                            let Some((key, decoder)) = active.as_mut() else {
                                continue;
                            };
                            if *key != id {
                                continue;
                            }
                            let result = match decoder {
                                PlaybackDecoder::WebM(decoder) => decoder.read(canvas, pixels),
                                PlaybackDecoder::Image(decoder) => decoder
                                    .next(canvas, pixels)
                                    .map_err(|error| error.to_string()),
                            };
                            Response::Next(id, result)
                        }
                        Request::Clear => {
                            drop(active.take());
                            drop(prepared.take());
                            continue;
                        }
                        Request::Stop => break,
                    };
                    if output.send(reply).is_err() {
                        break;
                    }
                    if unsafe { PostMessageW(hwnd as _, FRAME_READY, 0, 0) } == 0 {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests,
            responses,
            thread: Some(thread),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
