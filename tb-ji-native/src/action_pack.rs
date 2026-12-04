use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    config::MAX_ASSET_BYTES,
    motion::{clip_options_path, ActionOptions, Catalog},
    video::{probe_action, publish_new},
    Result,
};

// V1: magic, u32 count, then (u16 name size, u64 video size, u32 JSON size,
// UTF-8 basename, video bytes, JSON bytes) per clip. A zero JSON size means
// no sidecar. All integers are little-endian. The final u32 is the CRC-32
// of every preceding byte.
const MAGIC: [u8; 8] = *b"TBJIPAK\x01";
const MAX_CLIPS: usize = 256;
const MAX_NAME_BYTES: usize = 255 * 3;
const MAX_OPTIONS_BYTES: usize = 64 * 1024;
const MAX_PACK_BYTES: u64 = 512 * 1024 * 1024;
const PACK_OVERHEAD: u64 = 8 + 4 + 4;
const ENTRY_OVERHEAD: u64 = 2 + 8 + 4;

pub(super) fn export(path: &Path, files: &[PathBuf]) -> Result<usize> {
    export_with_limits(path, files, MAX_PACK_BYTES, MAX_CLIPS)
}

fn export_with_limits(
    path: &Path,
    files: &[PathBuf],
    max_bytes: u64,
    max_clips: usize,
) -> Result<usize> {
    if files.is_empty() {
        return Err("动作包内没有视频".into());
    }
    // A previous export's numbered volumes are never deleted or overwritten,
    // so a smaller replacement of the confirmed path would orphan them.
    reject_numbered_volumes(path)?;
    let prepared = prepare(files)?;
    let packs = plan_packs(&prepared, max_bytes, max_clips)?;
    let targets = (1..=packs.len())
        .map(|index| volume_path(path, index))
        .collect::<Result<Vec<_>>>()?;
    // Only the path confirmed by the save dialog may be replaced.
    for target in &targets[1..] {
        require_absent(target)?;
    }

    let parent = parent_directory(path);
    let staging = Staging::new(parent)?;
    let mut staged = Vec::with_capacity(packs.len());
    for (index, pack) in packs.iter().enumerate() {
        let file = staging.0.join(format!("pack-{index:03}.tmp"));
        write_pack(&file, pack)?;
        staged.push(file);
    }

    let mut published = 0;
    let result = (|| -> Result<()> {
        for (staged, target) in staged.iter().zip(&targets).skip(1) {
            publish_new(staged, target)
                .map_err(|error| format!("{}：{error}", target.display()))?;
            published += 1;
        }
        // The confirmed path is replaced last, so its previous pack survives
        // until every additional volume is already on disk.
        fs::rename(&staged[0], &targets[0])
            .map_err(|error| format!("{}：{error}", targets[0].display()))?;
        Ok(())
    })();
    if result.is_err() {
        for path in targets.iter().skip(1).take(published).rev() {
            if let Err(error) = fs::remove_file(path) {
                eprintln!("{}：回滚失败：{error}", path.display());
            }
        }
    }
    result.map(|()| packs.len())
}

struct Prepared<'a> {
    path: &'a Path,
    name: &'a str,
    video_size: u64,
    options: Vec<u8>,
    size: u64,
}

fn prepare(files: &[PathBuf]) -> Result<Vec<Prepared<'_>>> {
    let mut names = HashSet::with_capacity(files.len());
    let mut prepared = Vec::with_capacity(files.len());
    for file in files {
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("动作包需要有效的 Unicode 文件名")?;
        check_name(name, &mut names)?;
        let metadata = fs::metadata(file)?;
        if !metadata.is_file() {
            return Err(format!("{name}：动作不是普通文件").into());
        }
        let video_size = metadata.len();
        let options = read_options(file)?;
        let size = entry_bytes(name.len(), video_size, options.len())?;
        probe_action(file).map_err(|error| format!("{name}：{error}"))?;
        prepared.push(Prepared {
            path: file,
            name,
            video_size,
            options,
            size,
        });
    }
    Ok(prepared)
}

fn plan_packs<'a>(
    prepared: &'a [Prepared<'a>],
    max_bytes: u64,
    max_clips: usize,
) -> Result<Vec<&'a [Prepared<'a>]>> {
    let mut packs = Vec::new();
    let mut start = 0;
    while start < prepared.len() {
        let mut end = start;
        let mut total = PACK_OVERHEAD;
        while end < prepared.len()
            && end - start < max_clips
            && total + prepared[end].size <= max_bytes
        {
            total += prepared[end].size;
            end += 1;
        }
        if end == start {
            return Err(format!("{}：动作超出单个动作包大小限制", prepared[start].name).into());
        }
        packs.push(&prepared[start..end]);
        start = end;
    }
    Ok(packs)
}

fn volume_path(path: &Path, index: usize) -> Result<PathBuf> {
    if index == 1 {
        return Ok(path.to_path_buf());
    }
    let stem = path.file_stem().ok_or("动作包需要有效的文件名")?;
    let mut name = stem.to_os_string();
    name.push(format!("-{index:03}"));
    if let Some(extension) = path.extension() {
        if !extension.is_empty() {
            name.push(".");
            name.push(extension);
        }
    }
    Ok(path.with_file_name(name))
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

// Numbered volumes are never deleted or overwritten, so an earlier export's
// volumes would silently outlive a smaller replacement of the confirmed path.
// Refuse the export and let the user save under a fresh name instead.
fn reject_numbered_volumes(path: &Path) -> Result<()> {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("动作包需要有效的文件名")?
        .to_lowercase();
    let extension = path
        .extension()
        .filter(|extension| !extension.is_empty())
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase);
    let parent = parent_directory(path);
    for entry in fs::read_dir(parent).map_err(|error| format!("{}：{error}", parent.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str() {
            if volume_index(name, &stem, extension.as_deref()).is_some() {
                return Err(format!(
                    "{}：已存在编号卷 {}，请换用新的文件名",
                    path.display(),
                    entry.path().display()
                )
                .into());
            }
        }
    }
    Ok(())
}

// Matches only the names volume_path generates for index >= 2: the base stem,
// a hyphen, a zero-padded number of at least three digits, and the same
// extension. Windows volumes are case-insensitive like the file system.
fn volume_index(name: &str, stem: &str, extension: Option<&str>) -> Option<usize> {
    let name = name.to_lowercase();
    let rest = name.strip_prefix(stem)?.strip_prefix('-')?;
    let digits = match extension {
        Some(extension) => rest.strip_suffix(extension)?.strip_suffix('.')?,
        None => rest,
    };
    if digits.len() < 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if digits.len() > 3 && digits.starts_with('0') {
        return None;
    }
    digits.parse::<usize>().ok().filter(|index| *index >= 2)
}

fn write_pack(staged: &Path, clips: &[Prepared<'_>]) -> Result<()> {
    let mut output = Checked::new(BufWriter::new(create_new(staged)?));
    output.write_all(&MAGIC)?;
    output.write_all(&(clips.len() as u32).to_le_bytes())?;
    for clip in clips {
        output.write_all(&(clip.name.len() as u16).to_le_bytes())?;
        output.write_all(&clip.video_size.to_le_bytes())?;
        output.write_all(&(clip.options.len() as u32).to_le_bytes())?;
        output.write_all(clip.name.as_bytes())?;
        let mut video = File::open(clip.path)?;
        copy_exact(&mut video, &mut output, clip.video_size)?;
        if video.read(&mut [0])? != 0 {
            return Err(format!("{}：导出期间文件大小发生变化", clip.name).into());
        }
        output.write_all(&clip.options)?;
    }
    let checksum = output.checksum();
    let mut output = output.inner;
    output.write_all(&checksum.to_le_bytes())?;
    output.flush()?;
    output.get_ref().sync_all()?;
    Ok(())
}

pub(super) fn import(path: &Path, directory: &Path, catalog: Catalog) -> Result<Vec<PathBuf>> {
    let pack = File::open(path)?;
    let metadata = pack.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_PACK_BYTES {
        return Err("动作包过大或不可用".into());
    }
    let mut input = Checked::new(BufReader::new(pack));
    if read_array::<8>(&mut input)? != MAGIC {
        return Err("动作包格式或版本不受支持".into());
    }
    let count = u32::from_le_bytes(read_array(&mut input)?) as usize;
    check_count(count)?;

    fs::create_dir_all(directory)?;
    let staging = Staging::new(directory)?;
    let mut names = HashSet::with_capacity(count);
    let mut entries = Vec::with_capacity(count);
    let mut remaining = MAX_PACK_BYTES - PACK_OVERHEAD;
    for _ in 0..count {
        let name_size = u16::from_le_bytes(read_array(&mut input)?) as usize;
        let video_size = u64::from_le_bytes(read_array(&mut input)?);
        let options_size = u32::from_le_bytes(read_array(&mut input)?) as usize;
        check_sizes(name_size, video_size, options_size, &mut remaining)?;
        let mut name = vec![0; name_size];
        input.read_exact(&mut name)?;
        let name = String::from_utf8(name)?;
        check_name(&name, &mut names)?;

        let staged = staging.0.join(&name);
        let mut clip = create_new(&staged)?;
        copy_exact(&mut input, &mut clip, video_size)?;
        clip.sync_all()?;
        if options_size != 0 {
            let mut options = vec![0; options_size];
            input.read_exact(&mut options)?;
            validate_options(&staged, &options)?;
            let mut sidecar = create_new(&clip_options_path(&staged))?;
            sidecar.write_all(&options)?;
            sidecar.sync_all()?;
        }
        entries.push((name, options_size != 0));
    }

    let checksum = input.checksum();
    if u32::from_le_bytes(read_array(&mut input.inner)?) != checksum {
        return Err("动作包校验失败".into());
    }
    if input.inner.read(&mut [0])? != 0 {
        return Err("动作包包含多余数据".into());
    }
    for (name, _) in &entries {
        probe_action(&staging.0.join(name)).map_err(|error| format!("{name}：{error}"))?;
    }
    catalog.validate_imports(entries.iter().map(|(name, _)| staging.0.join(name)))?;
    publish(&staging.0, directory, &entries)
}

fn publish(staging: &Path, directory: &Path, entries: &[(String, bool)]) -> Result<Vec<PathBuf>> {
    let mut clips = Vec::with_capacity(entries.len());
    let mut sidecars = Vec::new();
    let result = (|| -> Result<()> {
        for (name, has_options) in entries {
            let target = directory.join(name);
            require_absent(&target)?;
            let sidecar = clip_options_path(&target);
            require_absent(&sidecar)?;
            let staged = staging.join(name);
            // A catalog reader can discover the video as soon as it is moved.
            if *has_options {
                publish_new(&clip_options_path(&staged), &sidecar)
                    .map_err(|error| format!("{}：{error}", sidecar.display()))?;
                sidecars.push(sidecar);
            }
            publish_new(&staged, &target)
                .map_err(|error| format!("{}：{error}", target.display()))?;
            clips.push(target);
        }
        Ok(())
    })();
    if result.is_err() {
        for path in clips.iter().rev().chain(sidecars.iter().rev()) {
            if let Err(error) = fs::remove_file(path) {
                eprintln!("{}：回滚失败：{error}", path.display());
            }
        }
    }
    result.map(|()| clips)
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("{}：已存在", path.display()).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{}：{error}", path.display()).into()),
    }
}

fn check_count(count: usize) -> Result<()> {
    if !(1..=MAX_CLIPS).contains(&count) {
        return Err("动作包内的视频数量超出限制".into());
    }
    Ok(())
}

fn entry_bytes(name: usize, video: u64, options: usize) -> Result<u64> {
    if !(1..=MAX_NAME_BYTES).contains(&name)
        || !(1..=MAX_ASSET_BYTES).contains(&video)
        || options > MAX_OPTIONS_BYTES
    {
        return Err("动作包条目大小超出限制".into());
    }
    Ok(ENTRY_OVERHEAD + name as u64 + video + options as u64)
}

fn check_sizes(name: usize, video: u64, options: usize, remaining: &mut u64) -> Result<()> {
    *remaining = remaining
        .checked_sub(entry_bytes(name, video, options)?)
        .ok_or("动作包总大小超出限制")?;
    Ok(())
}

fn check_name(name: &str, names: &mut HashSet<String>) -> Result<()> {
    let invalid_name = || format!("无效的动作文件名：{name:?}");
    let (stem, extension) = name.rsplit_once('.').ok_or_else(invalid_name)?;
    if stem.trim().is_empty()
        || name.encode_utf16().count() > 255
        || !extension.eq_ignore_ascii_case("webm")
        || name
            .chars()
            .any(|character| character <= '\u{1f}' || "/\\:<>\"|?*".contains(character))
    {
        return Err(invalid_name().into());
    }

    // Windows resolves device names even when they have an extension.
    let device = stem
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(number.as_bytes(), [b'1'..=b'9']) || matches!(number, "¹" | "²" | "³")
        })
    {
        return Err(invalid_name().into());
    }
    if !names.insert(name.to_uppercase()) {
        return Err(format!("动作包包含同名文件：{name}").into());
    }
    Ok(())
}

fn read_options(clip: &Path) -> Result<Vec<u8>> {
    let path = clip_options_path(clip);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}：{error}", path.display()).into()),
    };
    let mut options = Vec::new();
    file.take((MAX_OPTIONS_BYTES + 1) as u64)
        .read_to_end(&mut options)?;
    if options.len() > MAX_OPTIONS_BYTES {
        return Err(format!("{}：动作参数文件过大", path.display()).into());
    }
    validate_options(clip, &options)?;
    Ok(options)
}

fn validate_options(clip: &Path, bytes: &[u8]) -> Result<()> {
    let result = (|| -> Result<()> {
        serde_json::from_slice::<ActionOptions>(bytes)?.validate()?;
        Ok(())
    })();
    result.map_err(|error| format!("{}：无效的动作参数：{error}", clip.display()).into())
}

fn read_array<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn copy_exact(input: &mut impl Read, output: &mut impl Write, size: u64) -> io::Result<()> {
    if io::copy(&mut input.take(size), output)? != size {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "动作视频数据不完整",
        ));
    }
    Ok(())
}

fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

struct Staging(PathBuf);

impl Staging {
    fn new(parent: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = parent.join(format!(".action-pack-{}-{time}-{id}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("{}：无法清理临时目录：{error}", self.0.display());
        }
    }
}

struct Checked<T> {
    inner: T,
    crc: u32,
}

impl<T> Checked<T> {
    fn new(inner: T) -> Self {
        Self { inner, crc: !0 }
    }

    fn checksum(&self) -> u32 {
        !self.crc
    }

    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.crc = (self.crc >> 8) ^ CRC_TABLE[((self.crc as u8) ^ byte) as usize];
        }
    }
}

impl<T: Read> Read for Checked<T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(bytes)?;
        self.update(&bytes[..count]);
        Ok(count)
    }
}

impl<T: Write> Write for Checked<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(bytes)?;
        self.update(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 * (crc & 1));
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/idle.webm")
    }

    fn source(root: &Path, name: &str) -> PathBuf {
        let clip = root.join(name);
        fs::copy(idle(), &clip).unwrap();
        clip
    }

    fn import(path: &Path, directory: &Path) -> Result<Vec<PathBuf>> {
        super::import(path, directory, bundled_catalog())
    }

    fn bundled_catalog() -> Catalog {
        Catalog::load(&idle().with_file_name("actions.json")).unwrap()
    }

    const OPTIONS: &[u8] = br#"{ "label": "Dance", "scale": 125, "next": "imported:Rest" }"#;

    #[test]
    fn action_pack_round_trip_replaces_export_and_preserves_sidecar_bytes() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let dance = source(&temp.0, "跳舞.WEBM");
        let rest = source(&temp.0, "Rest.webm");
        fs::write(clip_options_path(&dance), OPTIONS).unwrap();
        let pack = temp.0.join("round-trip.tbpack");
        fs::write(&pack, b"replace me").unwrap();
        assert_eq!(export(&pack, &[dance, rest]).unwrap(), 1);

        let library = temp.0.join("library");
        let imported = import(&pack, &library).unwrap();
        assert_eq!(
            imported,
            [library.join("跳舞.WEBM"), library.join("Rest.webm")]
        );
        let expected_video = fs::read(idle()).unwrap();
        assert_eq!(fs::read(&imported[0]).unwrap(), expected_video);
        assert_eq!(fs::read(&imported[1]).unwrap(), expected_video);
        assert_eq!(fs::read(clip_options_path(&imported[0])).unwrap(), OPTIONS);
        assert!(!clip_options_path(&imported[1]).exists());
        assert_eq!(fs::read_dir(&library).unwrap().count(), 3);
    }

    #[test]
    fn action_pack_splits_by_bytes_and_imports_in_order() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let dance = source(&temp.0, "Dance.webm");
        let rest = source(&temp.0, "Rest.webm");
        const SPLIT_OPTIONS: &[u8] = br#"{ "label": "Dance", "scale": 125 }"#;
        fs::write(clip_options_path(&dance), SPLIT_OPTIONS).unwrap();
        let pack = temp.0.join("Library.tbjactions");
        let video = fs::metadata(idle()).unwrap().len();
        let dance_entry = PACK_OVERHEAD
            + ENTRY_OVERHEAD
            + "Dance.webm".len() as u64
            + video
            + SPLIT_OPTIONS.len() as u64;
        let rest_entry = PACK_OVERHEAD + ENTRY_OVERHEAD + "Rest.webm".len() as u64 + video;
        let budget = dance_entry.max(rest_entry) + 1;
        assert!(dance_entry + rest_entry - PACK_OVERHEAD > budget);

        assert_eq!(
            export_with_limits(&pack, &[dance, rest], budget, MAX_CLIPS).unwrap(),
            2
        );
        let second = temp.0.join("Library-002.tbjactions");
        assert!(pack.exists());
        assert!(second.exists());
        assert!(!temp.0.join("Library-003.tbjactions").exists());

        let library = temp.0.join("library");
        let first_import = import(&pack, &library).unwrap();
        let second_import = import(&second, &library).unwrap();
        assert_eq!(first_import, [library.join("Dance.webm")]);
        assert_eq!(second_import, [library.join("Rest.webm")]);
        assert_eq!(
            fs::read(clip_options_path(&first_import[0])).unwrap(),
            SPLIT_OPTIONS
        );
        assert!(!clip_options_path(&second_import[0]).exists());
    }

    #[test]
    fn action_pack_splits_when_a_volume_reaches_the_clip_limit() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clips = (1..=3)
            .map(|number| source(&temp.0, &format!("Clip{number}.webm")))
            .collect::<Vec<_>>();
        let pack = temp.0.join("Many.tbjactions");

        assert_eq!(
            export_with_limits(&pack, &clips, MAX_PACK_BYTES, 2).unwrap(),
            2
        );
        let second = temp.0.join("Many-002.tbjactions");
        let library = temp.0.join("library");
        assert_eq!(import(&pack, &library).unwrap().len(), 2);
        assert_eq!(import(&second, &library).unwrap().len(), 1);
    }

    #[test]
    fn action_pack_split_leaves_existing_volumes_and_the_selected_pack_untouched() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Keep.tbjactions");
        fs::write(&pack, b"original").unwrap();
        let existing = temp.0.join("Keep-002.tbjactions");
        fs::write(&existing, b"keep").unwrap();

        let error = export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap_err();
        assert!(error.to_string().contains("已存在"), "{error}");
        assert_eq!(fs::read(&pack).unwrap(), b"original");
        assert_eq!(fs::read(&existing).unwrap(), b"keep");
    }

    #[test]
    fn action_pack_shrink_refuses_orphaned_volumes_even_across_gaps() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clip = source(&temp.0, "Only.webm");
        let pack = temp.0.join("Shrink.tbjactions");
        fs::write(&pack, b"old first volume").unwrap();
        let second = temp.0.join("Shrink-002.tbjactions");
        let fourth = temp.0.join("shrink-004.TBJActions");
        fs::write(&second, b"old second volume").unwrap();
        fs::write(&fourth, b"old fourth volume").unwrap();

        let error = export(&pack, &[clip]).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("已存在编号卷"), "{message}");
        assert!(message.contains("请换用新的文件名"), "{message}");
        assert_eq!(fs::read(&pack).unwrap(), b"old first volume");
        assert_eq!(fs::read(&second).unwrap(), b"old second volume");
        assert_eq!(fs::read(&fourth).unwrap(), b"old fourth volume");

        fs::remove_file(&second).unwrap();
        let error = export(&pack, &[source(&temp.0, "Again.webm")]).unwrap_err();
        assert!(error.to_string().contains("已存在编号卷"), "{error}");
        assert_eq!(fs::read(&fourth).unwrap(), b"old fourth volume");
    }

    #[test]
    fn action_pack_leaves_similarly_named_files_alone() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clip = source(&temp.0, "Only.webm");
        let pack = temp.0.join("Only.tbjactions");
        let similar = [
            "Only-copy.tbjactions",
            "Only-002-extra.tbjactions",
            "Only-001.tbjactions",
            "Only-0002.tbjactions",
            "Only-002.tbjactions.bak",
        ];
        for name in similar {
            fs::write(temp.0.join(name), b"keep").unwrap();
        }

        assert_eq!(export(&pack, &[clip]).unwrap(), 1);
        for name in similar {
            assert_eq!(fs::read(temp.0.join(name)).unwrap(), b"keep");
        }
        assert!(pack.exists());
    }

    #[test]
    fn action_pack_split_rolls_back_new_volumes_when_the_selected_path_cannot_be_replaced() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Blocked.tbjactions");
        fs::create_dir(&pack).unwrap();

        let error = export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap_err();
        assert!(error.to_string().contains("Blocked.tbjactions"), "{error}");
        assert!(!temp.0.join("Blocked-002.tbjactions").exists());
        assert!(pack.is_dir());
    }

    #[test]
    fn action_pack_rejects_cycles_with_builtin_overrides_before_publishing() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clip = source(&temp.0, "Dance.webm");
        fs::write(clip_options_path(&clip), br#"{"next":"wave"}"#).unwrap();
        let pack = temp.0.join("cycle.tbjactions");
        export(&pack, &[clip]).unwrap();
        let library = temp.0.join("library");
        let mut catalog = bundled_catalog();
        let overrides = std::collections::BTreeMap::from([(
            "wave".into(),
            ActionOptions {
                label: Some("Custom wave".into()),
                next: Some("imported:Dance".into()),
                ..ActionOptions::default()
            },
        )]);
        catalog.load_builtin_options(&overrides).unwrap();

        let error = super::import(&pack, &library, catalog).unwrap_err();
        assert!(error.to_string().contains("循环"), "{error}");
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);

        // A library made by an earlier version may already contain this cycle.
        let existing = source(&library, "Dance.webm");
        fs::write(clip_options_path(&existing), br#"{"next":"wave"}"#).unwrap();
        let mut reloaded = bundled_catalog();
        reloaded.load_builtin_options(&overrides).unwrap();
        reloaded.load_imported(&library).unwrap();
        let wave = reloaded
            .actions
            .iter()
            .position(|action| action.id == "wave")
            .unwrap();
        assert_eq!(reloaded.actions[wave].label, "Custom wave");
        let dance = reloaded.after(wave);
        assert_eq!(reloaded.actions[dance].id, "imported:Dance");
        assert_eq!(reloaded.after(dance), reloaded.idle);
    }

    #[test]
    fn action_pack_rolls_back_prior_clips_and_metadata_on_collision() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let dance = source(&temp.0, "Dance.webm");
        let rest = source(&temp.0, "Rest.webm");
        fs::write(clip_options_path(&dance), OPTIONS).unwrap();
        let pack = temp.0.join("collision.tbpack");
        export(&pack, &[dance, rest]).unwrap();
        let library = temp.0.join("library");
        fs::create_dir(&library).unwrap();
        let existing = library.join("Rest.webm");
        fs::write(&existing, b"keep").unwrap();
        let existing_options = clip_options_path(&existing);
        fs::write(&existing_options, b"keep metadata").unwrap();

        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("已存在"), "{error}");
        assert_eq!(fs::read(&existing).unwrap(), b"keep");
        assert_eq!(fs::read(&existing_options).unwrap(), b"keep metadata");
        assert_eq!(fs::read_dir(&library).unwrap().count(), 2);

        fs::remove_file(existing).unwrap();
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("已存在"), "{error}");
        assert_eq!(fs::read(&existing_options).unwrap(), b"keep metadata");
        assert_eq!(fs::read_dir(&library).unwrap().count(), 1);
    }

    fn fixture(entries: &[(&str, u64, &[u8], &[u8])]) -> Vec<u8> {
        let mut output = Checked::new(Vec::new());
        output.write_all(&MAGIC).unwrap();
        output
            .write_all(&(entries.len() as u32).to_le_bytes())
            .unwrap();
        for (name, video_size, video, options) in entries {
            output
                .write_all(&(name.len() as u16).to_le_bytes())
                .unwrap();
            output.write_all(&video_size.to_le_bytes()).unwrap();
            output
                .write_all(&(options.len() as u32).to_le_bytes())
                .unwrap();
            output.write_all(name.as_bytes()).unwrap();
            output.write_all(video).unwrap();
            output.write_all(options).unwrap();
        }
        let checksum = output.checksum();
        output.inner.extend(checksum.to_le_bytes());
        output.inner
    }

    #[test]
    fn action_pack_rejects_bad_entries_before_publication() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let pack = temp.0.join("invalid.tbpack");
        let library = temp.0.join("library");
        let clip = fs::read(idle()).unwrap();
        let valid = ("Idle.webm", clip.len() as u64, clip.as_slice(), &[][..]);
        let different_case = ("idle.WEBM", valid.1, valid.2, valid.3);
        for (bytes, message) in [
            (
                fixture(&[("../outside.webm", 1, b"X", b"")]),
                "无效的动作文件名",
            ),
            (fixture(&[("NUL.webm", 1, b"X", b"")]), "无效的动作文件名"),
            (fixture(&[("  .webm", 1, b"X", b"")]), "无效的动作文件名"),
            (fixture(&[valid, different_case]), "包含同名文件"),
            (
                fixture(&[("Large.webm", MAX_ASSET_BYTES + 1, b"", b"")]),
                "条目大小超出限制",
            ),
            (
                fixture(&[(valid.0, valid.1, valid.2, br#"{"scale": 151}"#)]),
                "无效的动作参数",
            ),
            (
                fixture(&[valid, ("Broken.webm", 1, b"X", b"")]),
                "Broken.webm",
            ),
        ] {
            fs::write(&pack, bytes).unwrap();
            let error = import(&pack, &library).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
        }
        assert!(!temp.0.join("outside.webm").exists());
    }

    #[test]
    fn action_pack_rejects_damage_and_truncation_without_publishing() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let pack = temp.0.join("damaged.tbpack");
        let library = temp.0.join("library");
        export(&pack, &[idle()]).unwrap();
        let mut bytes = fs::read(&pack).unwrap();
        bytes.push(0);
        fs::write(&pack, &bytes).unwrap();
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("包含多余数据"), "{error}");
        bytes.pop();

        let clip_offset = 12 + ENTRY_OVERHEAD as usize + "idle.webm".len();
        bytes[clip_offset] ^= 1;
        fs::write(&pack, &bytes).unwrap();
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("校验失败"), "{error}");

        bytes.truncate(clip_offset + 1);
        fs::write(&pack, &bytes).unwrap();
        let error = import(&pack, &library).unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
    }

    #[test]
    fn action_pack_failed_export_keeps_preexisting_pack() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let pack = temp.0.join("existing.tbpack");
        fs::write(&pack, b"original").unwrap();
        let bad = temp.0.join("Broken.webm");
        fs::write(&bad, b"bad video data").unwrap();

        assert!(export(&pack, &[idle(), bad]).is_err());
        assert_eq!(fs::read(&pack).unwrap(), b"original");
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
    }
}
