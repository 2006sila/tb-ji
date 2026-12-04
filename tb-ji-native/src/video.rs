use std::{
    ffi::{c_char, c_void, CStr, CString},
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::motion::Source;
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
    fn tbji_video_duration(video: *mut c_void) -> i64;
    fn tbji_video_close(video: *mut c_void);
}

pub struct Frame {
    pub pixels: Vec<u8>,
    pub canvas: u32,
    pub pts: i64,
    pub duration: Duration,
}

fn preview_frame(source: &Source, canvas: u32) -> Result<Frame, String> {
    Decoder::open(source, true)?
        .read(canvas, Vec::new())?
        .ok_or_else(|| format!("{}: missing first frame", source.path.display()))
}

struct Decoder {
    handle: NonNull<c_void>,
    path: PathBuf,
    next_pts: i64,
    total: Option<Duration>,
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
        let total = unsafe { tbji_video_duration(handle.as_ptr()) };
        Ok(Self {
            handle,
            path: path.clone(),
            next_pts: 0,
            total: (total > 0).then(|| Duration::from_micros(total as u64)),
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

const PREVIEW_CANVAS: u32 = 192;

pub(super) fn probe_action(path: &Path) -> crate::Result<()> {
    let source = Source {
        path: path.to_path_buf(),
        canvas: [0, 0],
        foot: [0, 0],
    };
    let frame = Decoder::open(&source, false)
        .and_then(|mut decoder| decoder.read(PREVIEW_CANVAS, Vec::new()))
        .map_err(|error| {
            eprintln!("导入动作：{error}");
            "请使用可解码的透明 VP9 WebM"
        })?;
    if frame.is_none() {
        return Err("视频没有可用画面".into());
    }
    Ok(())
}

/// Copies a user-selected VP9 WebM into the action library. The staged copy is
/// decoded before it becomes visible, and the final name keeps the source file's
/// stem so the library never depends on a generated timestamp.
fn import_action(source: &Path, directory: &Path) -> Result<PathBuf, String> {
    if !source
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("webm"))
    {
        return Err(format!("{}: 动作视频仅支持 WebM 格式", source.display()));
    }
    let name = source
        .file_name()
        .ok_or_else(|| format!("{}: 无效的文件名", source.display()))?;
    let target = directory.join(name);
    let sidecar = crate::motion::clip_options_path(&target);
    match fs::symlink_metadata(&sidecar) {
        Ok(_) => {
            return Err(format!(
                "{}：同名动作设置已存在，请改名后再导入",
                sidecar.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", sidecar.display())),
    }
    let ((), staged) = config::import_asset(source, directory, "tmp", probe_action)
        .map_err(|error| format!("{error}（{}）", name.to_string_lossy()))?;
    if let Err(error) = publish_new(&staged, &target) {
        if let Err(cleanup) = fs::remove_file(&staged) {
            eprintln!("{}: {cleanup}", staged.display());
        }
        return if error.kind() == std::io::ErrorKind::AlreadyExists {
            Err("同名动作已存在，请改名后再导入".into())
        } else {
            Err(format!("{error}（{}）", target.display()))
        };
    }
    Ok(target)
}

/// Moves the staged file to its final name without replacing an existing file.
/// `fs::rename` uses `MOVEFILE_REPLACE_EXISTING` on Windows, so publication
/// goes through `MoveFileExW` with no flags instead.
pub(super) fn publish_new(staged: &Path, target: &Path) -> std::io::Result<()> {
    let from: Vec<u16> = staged.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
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
    Prepare(u64, Option<Source>, u32),
    Avatar(u64, ImageRequest, AvatarMode, u32),
    Background(u64, ImageRequest),
    Preview(u64, Option<(PathBuf, AvatarMode)>),
    ActionPreview(u64, Source),
    ActionPreviewNext(u64, Vec<u8>),
    ActionPreviewStop,
    ImportAction(PathBuf, PathBuf),
    Accept(u64),
    Next(u64, u32, Vec<u8>),
    Clear,
    Stop,
}

pub enum Response {
    Prepared(u64, Result<Frame, String>),
    Avatar(u64, Result<PreparedAvatar, String>),
    Background(u64, Result<(image::RgbaImage, PathBuf), String>),
    Preview(u64, Result<Frame, String>),
    ActionPreview(u64, Result<Option<Frame>, String>, Option<Duration>),
    ImportedAction(Result<PathBuf, String>),
    Next(u64, Result<Option<Frame>, String>),
}

pub struct Worker {
    pub requests: Sender<Request>,
    pub responses: Receiver<Response>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(hwnd: usize, fallback: Source) -> Result<Self, std::io::Error> {
        let (requests, input) = mpsc::channel();
        let (output, responses) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("pet-media".into())
            .spawn(move || {
                let mut active: Option<(u64, PlaybackDecoder)> = None;
                let mut prepared: Option<(u64, PlaybackDecoder)> = None;
                let mut action_preview: Option<(u64, Decoder)> = None;
                while let Ok(request) = input.recv() {
                    let reply = match request {
                        Request::Prepare(id, clip, canvas) => {
                            drop(prepared.take());
                            let still = clip.is_none();
                            let source = clip.as_ref().unwrap_or(&fallback);
                            let result = Decoder::open(source, still).and_then(|mut decoder| {
                                let frame = decoder.read(canvas, Vec::new())?.ok_or_else(|| {
                                    format!("{}: missing first frame", source.path.display())
                                })?;
                                if !still {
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
                        Request::Preview(id, avatar) => {
                            let result = match avatar {
                                Some((path, mode)) => {
                                    let preview = Avatar::preview(
                                        &path,
                                        mode == AvatarMode::Direct,
                                        PREVIEW_CANVAS,
                                    )
                                    .map_err(|error| format!("{}: {error}", path.display()));
                                    match preview {
                                        Ok(frame) => Ok(frame),
                                        // The desktop falls back to the catalog when a custom
                                        // avatar is rejected. The settings preview must show the
                                        // same static frame instead of staying blank, while the
                                        // original rejection remains visible here.
                                        Err(error) => {
                                            eprintln!("头像预览：{error}");
                                            preview_frame(&fallback, PREVIEW_CANVAS)
                                        }
                                    }
                                }
                                None => preview_frame(&fallback, PREVIEW_CANVAS),
                            };
                            Response::Preview(id, result)
                        }
                        Request::ActionPreview(id, source) => {
                            drop(action_preview.take());
                            match Decoder::open(&source, false) {
                                Ok(mut decoder) => {
                                    let total = decoder.total;
                                    let result = decoder.read(PREVIEW_CANVAS, Vec::new()).and_then(
                                        |frame| {
                                            frame.ok_or_else(|| {
                                                format!(
                                                    "{}: missing first frame",
                                                    source.path.display()
                                                )
                                            })
                                        },
                                    );
                                    if result.is_ok() {
                                        action_preview = Some((id, decoder));
                                    }
                                    Response::ActionPreview(id, result.map(Some), total)
                                }
                                Err(error) => Response::ActionPreview(id, Err(error), None),
                            }
                        }
                        Request::ActionPreviewNext(id, pixels) => {
                            let Some((key, decoder)) = action_preview.as_mut() else {
                                continue;
                            };
                            if *key != id {
                                continue;
                            }
                            let result = decoder.read(PREVIEW_CANVAS, pixels);
                            let total = decoder.total;
                            if !matches!(&result, Ok(Some(_))) {
                                drop(action_preview.take());
                            }
                            Response::ActionPreview(id, result, total)
                        }
                        Request::ActionPreviewStop => {
                            drop(action_preview.take());
                            continue;
                        }
                        Request::ImportAction(source, directory) => {
                            Response::ImportedAction(import_action(&source, &directory))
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

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    use image::{Rgba, RgbaImage};

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir =
                env::temp_dir().join(format!("tb-ji-video-{}-{name}-{stamp}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_png(path: &Path, pixels: RgbaImage) {
        pixels.save(path).unwrap();
    }

    fn preview(worker: &Worker, id: u64, avatar: (PathBuf, AvatarMode)) -> Result<Frame, String> {
        worker
            .requests
            .send(Request::Preview(id, Some(avatar)))
            .unwrap();
        match worker
            .responses
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
        {
            Response::Preview(reply, result) => {
                assert_eq!(reply, id, "the preview reply must keep its request id");
                result
            }
            _ => panic!("unexpected media response"),
        }
    }

    #[test]
    fn unusable_avatar_preview_falls_back_to_the_static_frame() {
        let temp = Temp::new("preview-fallback");
        let fallback = Source {
            path: temp.0.join("fallback.png"),
            canvas: [8, 8],
            foot: [4, 4],
        };
        write_png(
            &fallback.path,
            RgbaImage::from_pixel(8, 8, Rgba([9, 8, 7, 255])),
        );
        let expected = preview_frame(&fallback, 192).unwrap();
        let worker = Worker::start(0, fallback).unwrap();

        let frame = preview(&worker, 7, (temp.0.join("missing.png"), AvatarMode::Direct))
            .expect("a rejected avatar must still produce the static preview");

        assert_eq!(frame.canvas, 192);
        assert_eq!(frame.pixels, expected.pixels);
        assert_eq!(
            (frame.pts, frame.duration),
            (expected.pts, expected.duration)
        );
    }

    #[test]
    fn usable_avatar_preview_keeps_the_avatar_frame() {
        let temp = Temp::new("preview-avatar");
        let avatar = temp.0.join("avatar.png");
        let mut pixels = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        pixels.put_pixel(32, 32, Rgba([200, 30, 40, 255]));
        write_png(&avatar, pixels);
        let expected = Avatar::open(&avatar, false, 192).unwrap().0;
        let worker = Worker::start(
            0,
            Source {
                path: temp.0.join("fallback.png"),
                canvas: [8, 8],
                foot: [4, 4],
            },
        )
        .unwrap();

        let frame = preview(&worker, 9, (avatar, AvatarMode::Transparent))
            .expect("a usable avatar must preview");

        assert_eq!(frame.canvas, expected.canvas);
        assert_eq!(frame.pixels, expected.pixels);
        assert_eq!(
            (frame.pts, frame.duration),
            (expected.pts, expected.duration)
        );
    }

    fn bundled_idle() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/idle.webm")
    }

    fn leftovers(directory: &Path) -> Vec<PathBuf> {
        fs::read_dir(directory)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "tmp"))
            .collect()
    }

    #[test]
    fn import_action_copies_a_valid_webm_under_its_name() {
        let temp = Temp::new("import-action");
        let source = temp.0.join("Dance.WEBM");
        fs::copy(bundled_idle(), &source).unwrap();
        let directory = temp.0.join("library");

        let target = import_action(&source, &directory).expect("a valid webm must import");

        assert_eq!(target, directory.join("Dance.WEBM"));
        assert_eq!(fs::read(&target).unwrap(), fs::read(&source).unwrap());
        assert!(leftovers(&directory).is_empty());
    }

    #[test]
    fn import_action_rejects_a_non_webm_name_before_copying() {
        let temp = Temp::new("import-extension");
        let source = temp.0.join("clip.png");
        fs::write(&source, b"not a video").unwrap();
        let directory = temp.0.join("library");

        let error = import_action(&source, &directory).unwrap_err();

        assert!(error.contains("WebM"), "{error}");
        assert!(!directory.exists(), "a rejected extension must not copy");
    }

    #[test]
    fn import_action_rejects_a_non_video_webm_without_leftovers() {
        let temp = Temp::new("import-content");
        let source = temp.0.join("clip.webm");
        fs::write(&source, b"not a matroska file").unwrap();
        let directory = temp.0.join("library");

        let error = import_action(&source, &directory).unwrap_err();

        assert!(error.contains("clip.webm"), "{error}");
        assert!(leftovers(&directory).is_empty());
    }

    #[test]
    fn import_action_does_not_overwrite_an_existing_action() {
        let temp = Temp::new("import-duplicate");
        let source = temp.0.join("idle.webm");
        fs::copy(bundled_idle(), &source).unwrap();
        let directory = temp.0.join("library");
        fs::create_dir_all(&directory).unwrap();
        let existing = directory.join("idle.webm");
        fs::write(&existing, b"keep").unwrap();

        let error = import_action(&source, &directory).unwrap_err();

        assert!(error.contains("已存在"), "{error}");
        assert_eq!(fs::read(&existing).unwrap(), b"keep");
        assert!(leftovers(&directory).is_empty());
    }

    #[test]
    fn import_action_rejects_a_leftover_sidecar_without_inheriting_it() {
        let temp = Temp::new("import-leftover");
        let source = temp.0.join("idle.webm");
        fs::copy(bundled_idle(), &source).unwrap();
        let directory = temp.0.join("library");
        fs::create_dir(&directory).unwrap();
        let target = directory.join("idle.webm");
        let sidecar = crate::motion::clip_options_path(&target);
        let old = br#"{"scale":125}"#;
        fs::write(&sidecar, old).unwrap();

        let error = import_action(&source, &directory).unwrap_err();
        assert!(error.contains("同名动作设置已存在"), "{error}");
        assert!(!target.exists());
        assert_eq!(fs::read(sidecar).unwrap(), old);
    }

    #[test]
    fn stopping_action_preview_preserves_prepared_playback() {
        let source = Source {
            path: bundled_idle(),
            canvas: [640, 640],
            foot: [320, 616],
        };
        let worker = Worker::start(0, source.clone()).unwrap();
        for request in [
            Request::Prepare(1, Some(source.clone()), 64),
            Request::ActionPreview(2, source),
            Request::ActionPreviewNext(2, Vec::new()),
            Request::ActionPreviewStop,
            Request::Accept(1),
            Request::Next(1, 64, Vec::new()),
        ] {
            worker.requests.send(request).unwrap();
        }
        let receive = || {
            worker
                .responses
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
        };
        let Response::Prepared(1, Ok(first_live)) = receive() else {
            panic!("live playback should prepare");
        };
        let Response::ActionPreview(2, Ok(Some(first_preview)), _) = receive() else {
            panic!("action preview should open independently");
        };
        let Response::ActionPreview(2, Ok(Some(second_preview)), _) = receive() else {
            panic!("action preview should advance independently");
        };
        let Response::Next(1, Ok(Some(second_live))) = receive() else {
            panic!("live playback should continue after the preview stops");
        };
        assert_eq!(second_preview.canvas, 192);
        assert_eq!(second_live.canvas, 64);
        assert_eq!(first_live.pts, first_preview.pts);
        assert_eq!(second_live.pts, second_preview.pts);
        assert!(second_live.pts > first_live.pts);
    }
}
