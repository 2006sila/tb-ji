use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
};

use crate::{
    config::MAX_ASSET_BYTES,
    motion::{clip_options_path, ActionOptions, Catalog},
    video::{probe_action, publish_new, ClipThumbnail},
    Result,
};

// V1: magic, u32 count, then (u16 name size, u64 video size, u32 JSON size,
// UTF-8 basename, video bytes, JSON bytes) per clip. A zero JSON size means
// no sidecar. All integers are little-endian. The final u32 is the CRC-32
// of every preceding byte.
//
// V2: magic, u64 batch ID, u32 volume number, u32 volume count, u32 clip
// count, the same entries, and the CRC. Every volume of one export carries the
// same batch ID; importing any volume assembles and verifies the whole batch
// before anything is published. V1 packs stay readable one volume at a time.
const MAGIC_V1: [u8; 8] = *b"TBJIPAK\x01";
const MAGIC: [u8; 8] = *b"TBJIPAK\x02";
const MAX_CLIPS: usize = 256;
const MAX_VOLUMES: u32 = 64;
const MAX_NAME_BYTES: usize = 255 * 3;
const MAX_OPTIONS_BYTES: usize = 64 * 1024;
const MAX_PACK_BYTES: u64 = 512 * 1024 * 1024;
const PACK_OVERHEAD: u64 = 8 + 8 + 4 + 4 + 4 + 4;
const PACK_OVERHEAD_V1: u64 = 8 + 4 + 4;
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
    // The journal is this target's export lock. It also carries the batch and
    // staging directory of an interrupted attempt, so taking it over cleans
    // only that attempt's leftovers before the numbered-volume check below.
    let mut journal = ExportJournal::open(path)?;
    // A previous export's numbered volumes are never deleted or overwritten,
    // so a smaller replacement of the confirmed path would orphan them.
    reject_numbered_volumes(path)?;
    let prepared = prepare(files)?;
    let packs = plan_packs(&prepared, max_bytes, max_clips)?;
    if packs.len() > MAX_VOLUMES as usize {
        return Err(format!(
            "动作包需要 {} 个分卷，超过 {MAX_VOLUMES} 个的上限",
            packs.len()
        )
        .into());
    }
    let targets = (1..=packs.len())
        .map(|index| volume_path(path, index))
        .collect::<Result<Vec<_>>>()?;
    // Only the path confirmed by the save dialog may be replaced.
    for target in &targets[1..] {
        require_absent(target)?;
    }

    let parent = parent_directory(path);
    let batch = batch_id()?;
    let stage = Staging::path(parent)?;
    // The record names the batch, planned volume count, and staging directory
    // before any of them exist on disk. A crash after this point can identify
    // exactly which leftovers belong to this export.
    journal.record(batch, packs.len(), &stage)?;
    fs::create_dir(&stage)?;
    let staging = Staging(stage);
    let mut staged = Vec::with_capacity(packs.len());
    for (index, pack) in packs.iter().enumerate() {
        let file = staging.0.join(format!("pack-{index:03}.tmp"));
        write_pack(&file, pack, batch, index + 1, packs.len())?;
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
    } else {
        let stage = staging.0.clone();
        drop(staging);
        if matches!(fs::symlink_metadata(&stage), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            journal.evidence = false;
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

fn write_pack(
    staged: &Path,
    clips: &[Prepared<'_>],
    batch: u64,
    volume: usize,
    volumes: usize,
) -> Result<()> {
    let mut output = Checked::new(BufWriter::new(create_new(staged)?));
    output.write_all(&MAGIC)?;
    output.write_all(&batch.to_le_bytes())?;
    output.write_all(&(volume as u32).to_le_bytes())?;
    output.write_all(&(volumes as u32).to_le_bytes())?;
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

fn batch_id() -> Result<u64> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as u64;
    Ok(time ^ (u64::from(std::process::id()) << 32) ^ sequence)
}

/// Volumes of one export, resolved around the pack the user selected.
struct Batch {
    // None for a legacy V1 pack, which has no batch metadata.
    id: Option<u64>,
    total: u32,
    volumes: Vec<(u32, PathBuf)>,
}

struct Header {
    batch: Option<u64>,
    index: u32,
    total: u32,
}

fn read_header(path: &Path) -> Result<Header> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_PACK_BYTES {
        return Err("动作包过大或不可用".into());
    }
    let magic = read_array::<8>(&mut file)?;
    if magic == MAGIC_V1 {
        return Ok(Header {
            batch: None,
            index: 1,
            total: 1,
        });
    }
    if magic != MAGIC {
        return Err("动作包格式或版本不受支持".into());
    }
    let batch = u64::from_le_bytes(read_array(&mut file)?);
    let index = u32::from_le_bytes(read_array(&mut file)?);
    let total = u32::from_le_bytes(read_array(&mut file)?);
    if !(1..=MAX_VOLUMES).contains(&total) || !(1..=total).contains(&index) {
        return Err("动作包分卷信息无效".into());
    }
    Ok(Header {
        batch: Some(batch),
        index,
        total,
    })
}

fn pack_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase)
}

// Collects every volume of the selected batch from the pack's folder, so the
// user can open any surviving volume. Each volume is only a candidate when its
// header carries the same batch ID; duplicates and a different total volume
// count are refused instead of being resolved silently.
fn select_volumes(path: &Path) -> Result<Batch> {
    let header = read_header(path)?;
    let Some(id) = header.batch else {
        return Ok(Batch {
            id: None,
            total: 1,
            volumes: vec![(1, path.to_path_buf())],
        });
    };
    if header.total == 1 {
        return Ok(Batch {
            id: Some(id),
            total: 1,
            volumes: vec![(header.index, path.to_path_buf())],
        });
    }
    let extension = pack_extension(path);
    let mut volumes = Vec::with_capacity(header.total as usize);
    for entry in fs::read_dir(parent_directory(path))? {
        let entry = entry?;
        let candidate = entry.path();
        if !entry.file_type()?.is_file() || pack_extension(&candidate) != extension {
            continue;
        }
        // A folder next to a pack can hold arbitrary files; only a readable V2
        // header of this batch makes a candidate part of the import.
        let Ok(found) = read_header(&candidate) else {
            continue;
        };
        if found.batch != Some(id) {
            continue;
        }
        if found.total != header.total {
            return Err(format!("{}：动作包批次信息不一致", candidate.display()).into());
        }
        if volumes.iter().any(|(index, _)| *index == found.index) {
            return Err(format!(
                "{}：动作包包含重复的第 {} 卷",
                candidate.display(),
                found.index
            )
            .into());
        }
        volumes.push((found.index, candidate));
    }
    volumes.sort_by_key(|(index, _)| *index);
    if let Some(index) =
        (1..=header.total).find(|expected| volumes.iter().all(|(index, _)| index != expected))
    {
        return Err(format!("动作包缺少第 {index} 卷，请确认同批分卷都在同一目录").into());
    }
    Ok(Batch {
        id: Some(id),
        total: header.total,
        volumes,
    })
}

#[derive(Debug)]
pub(super) struct Imported {
    pub paths: Vec<PathBuf>,
    /// First frames for a bounded prefix of `paths`, in publication order.
    pub thumbnails: Vec<ClipThumbnail>,
}

pub(super) fn import(
    path: &Path,
    directory: &Path,
    catalog: Catalog,
    thumbnail_limit: usize,
) -> Result<Imported> {
    let batch = select_volumes(path)?;
    fs::create_dir_all(directory)?;
    let staging = Staging::new(directory)?;
    let mut names = HashSet::new();
    let mut entries = Vec::new();
    for (volume, path) in &batch.volumes {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_PACK_BYTES {
            return Err("动作包过大或不可用".into());
        }
        let mut input = Checked::new(BufReader::new(file));
        let magic = read_array::<8>(&mut input)?;
        match batch.id {
            Some(id) => {
                if magic != MAGIC {
                    return Err("动作包格式或版本不受支持".into());
                }
                let found = u64::from_le_bytes(read_array(&mut input)?);
                let index = u32::from_le_bytes(read_array(&mut input)?);
                let total = u32::from_le_bytes(read_array(&mut input)?);
                if found != id || index != *volume || total != batch.total {
                    return Err(format!("{}：动作包分卷信息不一致", path.display()).into());
                }
            }
            None => {
                if magic != MAGIC_V1 {
                    return Err("动作包格式或版本不受支持".into());
                }
            }
        }
        let count = u32::from_le_bytes(read_array(&mut input)?) as usize;
        check_count(count)?;
        let overhead = if batch.id.is_some() {
            PACK_OVERHEAD
        } else {
            PACK_OVERHEAD_V1
        };
        let mut remaining = MAX_PACK_BYTES - overhead;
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
    }
    if batch.id.is_some() {
        keep_unpublished(&staging.0, directory, &mut entries)?;
    }
    let mut thumbnails = Vec::with_capacity(entries.len().min(thumbnail_limit));
    for (name, _) in &entries {
        let frame =
            probe_action(&staging.0.join(name)).map_err(|error| format!("{name}：{error}"))?;
        if thumbnails.len() < thumbnail_limit {
            thumbnails.push(frame);
        }
    }
    catalog.validate_imports(entries.iter().map(|(name, _)| staging.0.join(name)))?;
    let paths = publish(&staging.0, directory, &entries)?;
    Ok(Imported { paths, thumbnails })
}

fn keep_unpublished(
    staging: &Path,
    directory: &Path,
    entries: &mut Vec<(String, bool)>,
) -> Result<()> {
    let mut remaining = 0;
    for index in 0..entries.len() {
        let (name, has_options) = &entries[index];
        let staged = staging.join(name);
        let target = directory.join(name);
        let sidecar = clip_options_path(&target);
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                require_absent(&sidecar)?;
                entries.swap(remaining, index);
                remaining += 1;
            }
            Err(error) => return Err(format!("{}：{error}", target.display()).into()),
            Ok(_) => {
                let same_options = if *has_options {
                    same_regular_file(&clip_options_path(&staged), &sidecar)?
                } else {
                    match fs::symlink_metadata(&sidecar) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                        Err(error) => return Err(error.into()),
                        Ok(_) => false,
                    }
                };
                if !same_options || !same_regular_file(&staged, &target)? {
                    return Err(format!("{}：已存在不同的动作视频或设置", target.display()).into());
                }
            }
        }
    }
    entries.truncate(remaining);
    Ok(())
}

fn same_regular_file(source: &Path, target: &Path) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut source = File::open(source)?;
    let mut remaining = metadata.len();
    if source.metadata()?.len() != remaining {
        return Ok(false);
    }
    let mut target = File::open(target)?;
    let mut expected = [0; 8192];
    let mut actual = [0; 8192];
    while remaining != 0 {
        let size = remaining.min(expected.len() as u64) as usize;
        source.read_exact(&mut expected[..size])?;
        target.read_exact(&mut actual[..size])?;
        if expected[..size] != actual[..size] {
            return Ok(false);
        }
        remaining -= size as u64;
    }
    Ok(target.read(&mut [0])? == 0)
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
    fn path(parent: &Path) -> Result<PathBuf> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        Ok(parent.join(format!("{STAGE_PREFIX}{}-{time}-{id}", std::process::id())))
    }

    fn new(parent: &Path) -> Result<Self> {
        let dir = Self::path(parent)?;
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

// One export per confirmed path. Before anything is staged, the journal names
// the batch, the planned volume count, and the staging directory, and it stays
// open for the whole export with write access shared for reading only. A
// second export therefore cannot take over or delete a journal that a live
// export owns, while a journal left by an interrupted export carries exactly
// the evidence needed to remove that export's own leftovers and nothing else.
const JOURNAL_MAGIC: [u8; 8] = *b"TBJIJRN\x01";
const JOURNAL_PREFIX: &str = ".tb-ji-export-";
const JOURNAL_SUFFIX: &str = ".journal";
const STAGE_PREFIX: &str = ".action-pack-";
const MAX_JOURNAL_BYTES: u64 = 8 + 2 + u16::MAX as u64 + 8 + 4 + 2 + u16::MAX as u64 + 4;

struct ExportJournal {
    path: PathBuf,
    target: String,
    file: File,
    // True while the record on disk may describe leftovers that a retry must
    // keep as evidence.
    evidence: bool,
}

impl ExportJournal {
    fn open(path: &Path) -> Result<Self> {
        let journal = journal_path(path)?;
        let target = target_name(path)?.to_owned();
        let file = OpenOptions::new()
            .write(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&journal)
            .map_err(|error| {
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) {
                    format!("{}：另一个导出正在进行", journal.display())
                } else {
                    format!("{}：{error}", journal.display())
                }
            })?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!("{}：导出记录必须是普通文件", journal.display()).into());
        }
        let mut open = Self {
            path: journal,
            target,
            file,
            evidence: true,
        };
        open.recover(path)?;
        Ok(open)
    }

    // Runs while this export holds the journal's write handle, so the record
    // it reads cannot belong to a live export.
    fn recover(&mut self, target_path: &Path) -> Result<()> {
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(MAX_JOURNAL_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{}：{error}", self.path.display()))?;
        if bytes.is_empty() {
            // The record is written before the staging directory exists, so an
            // empty journal cannot describe any leftovers.
            self.evidence = false;
            return Ok(());
        }
        let record = JournalRecord::decode(&bytes)
            .ok_or_else(|| format!("{}：导出记录损坏，未改动任何文件", self.path.display()))?;
        if record.target.to_lowercase() != self.target.to_lowercase() {
            return Err(format!("{}：导出记录属于其他动作包", self.path.display()).into());
        }
        recover_published(target_path, &record)?;
        // The leftovers are gone; clearing the record lets a later failure of
        // this attempt leave no stale evidence behind.
        self.file
            .set_len(0)
            .and_then(|()| self.file.seek(SeekFrom::Start(0)).map(drop))
            .map_err(|error| format!("{}：{error}", self.path.display()))?;
        self.evidence = false;
        Ok(())
    }

    fn record(&mut self, batch: u64, planned: usize, stage: &Path) -> Result<()> {
        let record = JournalRecord {
            target: self.target.clone(),
            batch,
            planned: u32::try_from(planned).map_err(|_| "动作包分卷数量超出限制")?,
            stage: stage
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("动作包暂存目录无效")?
                .to_owned(),
        };
        let bytes = record.encode()?;
        self.file
            .write_all(&bytes)
            .and_then(|()| self.file.sync_all())
            .map_err(|error| format!("{}：{error}", self.path.display()))?;
        self.evidence = true;
        Ok(())
    }
}

impl Drop for ExportJournal {
    fn drop(&mut self) {
        if !self.evidence {
            // Schedule deletion on the file we still own before releasing the lock.
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
            if unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    std::ptr::from_ref(&disposition).cast(),
                    std::mem::size_of_val(&disposition) as u32,
                )
            } == 0
            {
                eprintln!(
                    "{}：无法清理导出记录：{}",
                    self.path.display(),
                    io::Error::last_os_error()
                );
            }
        }
    }
}

fn journal_path(path: &Path) -> Result<PathBuf> {
    let name = target_name(path)?.to_lowercase();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok(parent_directory(path).join(format!("{JOURNAL_PREFIX}{hash:016x}{JOURNAL_SUFFIX}")))
}

fn target_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "动作包需要有效的文件名".into())
}

struct JournalRecord {
    target: String,
    batch: u64,
    planned: u32,
    stage: String,
}

impl JournalRecord {
    fn encode(&self) -> Result<Vec<u8>> {
        let target = self.target.as_bytes();
        let stage = self.stage.as_bytes();
        let target_len = u16::try_from(target.len()).map_err(|_| "导出记录无效")?;
        let stage_len = u16::try_from(stage.len()).map_err(|_| "导出记录无效")?;
        let mut output = Checked::new(Vec::new());
        output.write_all(&JOURNAL_MAGIC)?;
        output.write_all(&target_len.to_le_bytes())?;
        output.write_all(target)?;
        output.write_all(&self.batch.to_le_bytes())?;
        output.write_all(&self.planned.to_le_bytes())?;
        output.write_all(&stage_len.to_le_bytes())?;
        output.write_all(stage)?;
        let checksum = output.checksum();
        output.inner.extend(checksum.to_le_bytes());
        Ok(output.inner)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (body, checksum) = bytes.split_at(bytes.len().checked_sub(4)?);
        if crc32(body) != u32::from_le_bytes(checksum.try_into().ok()?) {
            return None;
        }
        let mut input = body;
        if read_array::<8>(&mut input).ok()? != JOURNAL_MAGIC {
            return None;
        }
        let target_len = u16::from_le_bytes(read_array(&mut input).ok()?) as usize;
        let target = read_text(&mut input, target_len)?;
        let batch = u64::from_le_bytes(read_array(&mut input).ok()?);
        let planned = u32::from_le_bytes(read_array(&mut input).ok()?);
        let stage_len = u16::from_le_bytes(read_array(&mut input).ok()?) as usize;
        let stage = read_text(&mut input, stage_len)?;
        if !input.is_empty() || !(1..=MAX_VOLUMES).contains(&planned) {
            return None;
        }
        Some(Self {
            target,
            batch,
            planned,
            stage,
        })
    }
}

fn read_text(input: &mut &[u8], size: usize) -> Option<String> {
    if input.len() < size {
        return None;
    }
    let (value, rest) = input.split_at(size);
    *input = rest;
    String::from_utf8(value.to_vec()).ok()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0;
    for &byte in bytes {
        crc = (crc >> 8) ^ CRC_TABLE[((crc as u8) ^ byte) as usize];
    }
    !crc
}

// Removes only leftovers whose own metadata names the interrupted export. The
// base pack is never deleted: if it already carries the journal's batch the
// export had actually finished, so only the staging directory is cleaned.
fn recover_published(path: &Path, record: &JournalRecord) -> Result<()> {
    if !completed_export(path, record)? {
        for index in 2..=record.planned as usize {
            remove_interrupted_volume(path, index, record)?;
        }
    }
    remove_stage(path, record)
}

fn completed_export(path: &Path, record: &JournalRecord) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}：{error}", path.display()).into()),
    };
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Ok(false);
    }
    matches_export_volume(path, 1, record)
}

fn remove_interrupted_volume(path: &Path, index: usize, record: &JournalRecord) -> Result<()> {
    let target = volume_path(path, index)?;
    let metadata = match fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}：{error}", target.display()).into()),
    };
    // A reparse point or a different kind of entry is never deleted on a
    // guess; the export stops with the journal intact instead.
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!("{}：无法确认编号卷归属", target.display()).into());
    }
    if !matches_export_volume(&target, index, record)? {
        return Ok(());
    }
    fs::remove_file(&target).map_err(|error| format!("{}：{error}", target.display()).into())
}

fn matches_export_volume(path: &Path, index: usize, record: &JournalRecord) -> Result<bool> {
    match read_header(path) {
        Ok(header) => Ok(header.batch == Some(record.batch)
            && header.index as usize == index
            && header.total == record.planned),
        Err(error) => {
            if let Some(io) = error.downcast_ref::<io::Error>() {
                if io.kind() != io::ErrorKind::UnexpectedEof {
                    return Err(format!("{}：{error}", path.display()).into());
                }
            }
            Ok(false)
        }
    }
}

fn remove_stage(path: &Path, record: &JournalRecord) -> Result<()> {
    if !valid_stage_name(&record.stage) {
        return Err(format!("{}：导出记录中的暂存目录无效", record.stage).into());
    }
    let stage = parent_directory(path).join(&record.stage);
    let metadata = match fs::symlink_metadata(&stage) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}：{error}", stage.display()).into()),
    };
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!("{}：无法确认暂存目录归属", stage.display()).into());
    }
    fs::remove_dir_all(&stage).map_err(|error| format!("{}：{error}", stage.display()).into())
}

// Matches `Staging::path`: `.action-pack-<pid>-<nanos>-<counter>`. A journal
// naming anything else did not come from this module's staging step.
fn valid_stage_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(STAGE_PREFIX) else {
        return false;
    };
    let parts = rest.split('-').collect::<Vec<_>>();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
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
        Ok(super::import(path, directory, bundled_catalog(), 0)?.paths)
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
        let batch = super::import(&pack, &library, bundled_catalog(), 1).unwrap();
        let imported = batch.paths;
        assert_eq!(batch.thumbnails.len(), 1);
        assert_eq!(batch.thumbnails[0].size, [640, 640]);
        assert_eq!(
            batch.thumbnails[0].frame.pixels,
            probe_action(&imported[0]).unwrap().frame.pixels
        );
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
        let imported = import(&pack, &library).unwrap();
        assert_eq!(
            imported,
            [library.join("Dance.webm"), library.join("Rest.webm")]
        );
        assert_eq!(
            fs::read(clip_options_path(&imported[0])).unwrap(),
            SPLIT_OPTIONS
        );
        assert!(!clip_options_path(&imported[1]).exists());

        // Opening another volume of an imported batch adds no new clips.
        assert!(import(&second, &library).unwrap().is_empty());
        assert_eq!(fs::read_dir(&library).unwrap().count(), 3);
    }

    #[test]
    fn action_pack_retry_keeps_published_clips_and_finishes_the_batch() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let options = br#"{"label":"First","next":"imported:Second"}"#;
        fs::write(clip_options_path(&first), options).unwrap();
        let pack = temp.0.join("Resume.tbjactions");
        export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap();

        let library = temp.0.join("library");
        fs::create_dir(&library).unwrap();
        let published = source(&library, "First.webm");
        fs::write(clip_options_path(&published), options).unwrap();
        let mut catalog = bundled_catalog();
        catalog.load_imported(&library).unwrap();
        let missing = library.join("Second.webm");
        let second_volume = temp.0.join("Resume-002.tbjactions");
        assert_eq!(
            super::import(&second_volume, &library, catalog, 1)
                .unwrap()
                .paths,
            [missing.clone()]
        );
        assert_eq!(fs::read(&missing).unwrap(), fs::read(idle()).unwrap());
        assert_eq!(fs::read(clip_options_path(&published)).unwrap(), options);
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
        assert!(second.exists());
        let library = temp.0.join("library");
        assert_eq!(import(&pack, &library).unwrap().len(), 3);
        assert_eq!(fs::read_dir(&library).unwrap().count(), 3);
    }

    #[test]
    fn action_pack_refuses_an_incomplete_batch_without_publishing() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "One.webm");
        let second = source(&temp.0, "Two.webm");
        let pack = temp.0.join("Incomplete.tbjactions");
        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        fs::remove_file(temp.0.join("Incomplete-002.tbjactions")).unwrap();

        let library = temp.0.join("library");
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("第 2 卷"), "{error}");
        assert!(!library.exists());
    }

    #[test]
    fn action_pack_refuses_duplicate_volumes_of_one_batch() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "One.webm");
        let second = source(&temp.0, "Two.webm");
        let pack = temp.0.join("Duplicate.tbjactions");
        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        fs::copy(
            temp.0.join("Duplicate-002.tbjactions"),
            temp.0.join("Duplicate-copy.tbjactions"),
        )
        .unwrap();

        let library = temp.0.join("library");
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("重复的第 2 卷"), "{error}");
        assert!(!library.exists());
    }

    #[test]
    fn action_pack_damage_in_one_volume_publishes_none_of_the_batch() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "One.webm");
        let second = source(&temp.0, "Two.webm");
        let pack = temp.0.join("Damaged.tbjactions");
        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        let volume = temp.0.join("Damaged-002.tbjactions");
        let mut bytes = fs::read(&volume).unwrap();
        let clip_offset = 8 + 8 + 4 + 4 + 4 + ENTRY_OVERHEAD as usize + "Two.webm".len();
        bytes[clip_offset] ^= 1;
        fs::write(&volume, &bytes).unwrap();

        let library = temp.0.join("library");
        let error = import(&pack, &library).unwrap_err();
        assert!(error.to_string().contains("校验失败"), "{error}");
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
    }

    #[test]
    fn action_pack_imports_volumes_of_other_batches_on_their_own() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "One.webm");
        let second = source(&temp.0, "Two.webm");
        let alpha = temp.0.join("Alpha.tbjactions");
        let beta = temp.0.join("Beta.tbjactions");
        assert_eq!(
            export_with_limits(&alpha, &[first], MAX_PACK_BYTES, MAX_CLIPS).unwrap(),
            1
        );
        assert_eq!(
            export_with_limits(&beta, &[second], MAX_PACK_BYTES, MAX_CLIPS).unwrap(),
            1
        );

        let library = temp.0.join("library");
        assert_eq!(
            import(&alpha, &library).unwrap(),
            [library.join("One.webm")]
        );
        assert_eq!(import(&beta, &library).unwrap(), [library.join("Two.webm")]);
    }

    #[test]
    fn action_pack_imports_a_legacy_volume_without_batch_metadata() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let pack = temp.0.join("Legacy.tbpack");
        let clip = fs::read(idle()).unwrap();
        fs::write(
            &pack,
            fixture(&[("Idle.webm", clip.len() as u64, clip.as_slice(), &[][..])]),
        )
        .unwrap();

        let library = temp.0.join("library");
        let imported = import(&pack, &library).unwrap();
        assert_eq!(imported, [library.join("Idle.webm")]);
        assert_eq!(fs::read(&imported[0]).unwrap(), clip);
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

        let error = super::import(&pack, &library, catalog, 1).unwrap_err();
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
        output.write_all(&MAGIC_V1).unwrap();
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

        let clip_offset = 8 + 8 + 4 + 4 + 4 + ENTRY_OVERHEAD as usize + "idle.webm".len();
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

    enum Interrupt {
        BeforePublish,
        // Publishes numbered volumes 2 through this index, leaving the base
        // pack as it was (absent or a previous export).
        Volumes(usize),
        AfterPublish,
    }

    // Lays down the on-disk state an interrupted export leaves, using the
    // production pack writer and journal encoding. It never runs the export
    // cleanup path, so the next export must recover from these files alone.
    fn interrupted_export(
        pack: &Path,
        files: &[PathBuf],
        max_clips: usize,
        interrupt: Interrupt,
    ) -> u64 {
        let prepared = prepare(files).unwrap();
        let packs = plan_packs(&prepared, MAX_PACK_BYTES, max_clips).unwrap();
        let targets = (1..=packs.len())
            .map(|index| volume_path(pack, index).unwrap())
            .collect::<Vec<_>>();
        let batch = batch_id().unwrap();
        let stage = Staging::path(parent_directory(pack)).unwrap();
        let record = JournalRecord {
            target: target_name(pack).unwrap().to_owned(),
            batch,
            planned: packs.len() as u32,
            stage: stage.file_name().unwrap().to_str().unwrap().to_owned(),
        };
        fs::write(journal_path(pack).unwrap(), record.encode().unwrap()).unwrap();
        fs::create_dir(&stage).unwrap();
        let mut staged = Vec::new();
        for (index, clips) in packs.iter().enumerate() {
            let file = stage.join(format!("pack-{index:03}.tmp"));
            write_pack(&file, clips, batch, index + 1, packs.len()).unwrap();
            staged.push(file);
        }
        match interrupt {
            Interrupt::BeforePublish => {}
            Interrupt::Volumes(last) => {
                for index in 1..last {
                    publish_new(&staged[index], &targets[index]).unwrap();
                }
            }
            Interrupt::AfterPublish => {
                for index in 1..staged.len() {
                    publish_new(&staged[index], &targets[index]).unwrap();
                }
                fs::rename(&staged[0], &targets[0]).unwrap();
            }
        }
        batch
    }

    fn staging_directories(root: &Path) -> Vec<PathBuf> {
        fs::read_dir(root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(STAGE_PREFIX)
            })
            .map(|entry| entry.path())
            .collect()
    }

    #[test]
    fn action_pack_retry_cleans_an_interrupted_staging_directory() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Resume.tbjactions");
        interrupted_export(
            &pack,
            &[first.clone(), second.clone()],
            1,
            Interrupt::BeforePublish,
        );
        assert!(!pack.exists());
        assert!(journal_path(&pack).unwrap().exists());
        assert_eq!(staging_directories(&temp.0).len(), 1);

        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        assert!(pack.exists());
        assert!(temp.0.join("Resume-002.tbjactions").exists());
        assert!(!journal_path(&pack).unwrap().exists());
        assert!(staging_directories(&temp.0).is_empty());
    }

    #[test]
    fn action_pack_retry_replaces_volumes_published_before_the_base() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Resume.tbjactions");
        let batch = interrupted_export(
            &pack,
            &[first.clone(), second.clone()],
            1,
            Interrupt::Volumes(2),
        );
        let volume = temp.0.join("Resume-002.tbjactions");
        assert_eq!(read_header(&volume).unwrap().batch, Some(batch));
        assert!(!pack.exists());
        let decoy = temp.0.join("Resume-copy.tbjactions");
        fs::write(&decoy, b"keep").unwrap();

        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        assert_eq!(read_header(&pack).unwrap().total, 2);
        assert_eq!(
            read_header(&volume).unwrap().batch,
            read_header(&pack).unwrap().batch
        );
        assert_eq!(fs::read(&decoy).unwrap(), b"keep");
        assert!(!journal_path(&pack).unwrap().exists());
    }

    #[test]
    fn action_pack_retry_keeps_a_previous_pack_until_the_base_is_replaced() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Resume.tbjactions");
        fs::write(&pack, b"previous pack").unwrap();
        interrupted_export(
            &pack,
            &[first.clone(), second.clone()],
            1,
            Interrupt::Volumes(2),
        );
        assert_eq!(fs::read(&pack).unwrap(), b"previous pack");
        assert!(temp.0.join("Resume-002.tbjactions").exists());

        assert_eq!(
            export_with_limits(&pack, &[first, second], MAX_PACK_BYTES, 1).unwrap(),
            2
        );
        assert_eq!(read_header(&pack).unwrap().index, 1);
        assert_eq!(read_header(&pack).unwrap().total, 2);
        assert!(!journal_path(&pack).unwrap().exists());
    }

    #[test]
    fn action_pack_retry_keeps_a_completed_pack_whose_journal_survives() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Resume.tbjactions");
        interrupted_export(
            &pack,
            &[first.clone(), second.clone()],
            1,
            Interrupt::AfterPublish,
        );
        let base = fs::read(&pack).unwrap();
        let volume = temp.0.join("Resume-002.tbjactions");
        let published = fs::read(&volume).unwrap();

        let error = export(&pack, &[first, second]).unwrap_err();
        assert!(error.to_string().contains("已存在编号卷"), "{error}");
        assert_eq!(fs::read(&pack).unwrap(), base);
        assert_eq!(fs::read(&volume).unwrap(), published);
        assert!(!journal_path(&pack).unwrap().exists());
    }

    #[test]
    fn action_pack_retry_leaves_an_unrelated_numbered_volume_untouched() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let first = source(&temp.0, "First.webm");
        let second = source(&temp.0, "Second.webm");
        let pack = temp.0.join("Resume.tbjactions");
        interrupted_export(
            &pack,
            &[first.clone(), second.clone()],
            1,
            Interrupt::Volumes(2),
        );
        let foreign = temp.0.join("Resume-003.tbjactions");
        fs::write(&foreign, b"foreign volume").unwrap();

        let error = export(&pack, &[first, second]).unwrap_err();
        assert!(error.to_string().contains("已存在编号卷"), "{error}");
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign volume");
        assert!(!temp.0.join("Resume-002.tbjactions").exists());
        assert!(!journal_path(&pack).unwrap().exists());
    }

    #[test]
    fn action_pack_export_refuses_while_another_export_holds_the_journal() {
        use std::os::windows::fs::OpenOptionsExt;

        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clip = source(&temp.0, "Only.webm");
        let pack = temp.0.join("Busy.tbjactions");
        let journal = journal_path(&pack).unwrap();
        let record = JournalRecord {
            target: target_name(&pack).unwrap().to_owned(),
            batch: 7,
            planned: 1,
            stage: format!("{STAGE_PREFIX}1-321000-0"),
        };
        fs::write(&journal, record.encode().unwrap()).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .open(&journal)
            .unwrap();

        let error = export(&pack, &[clip.clone()]).unwrap_err();
        assert!(error.to_string().contains("另一个导出正在进行"), "{error}");
        assert!(!pack.exists());
        assert!(journal.exists());

        drop(lock);
        assert_eq!(export(&pack, &[clip]).unwrap(), 1);
        assert!(!journal.exists());
    }

    #[test]
    fn action_pack_export_reports_an_invalid_journal_without_cleaning() {
        let temp = Staging::new(&std::env::temp_dir()).unwrap();
        let clip = source(&temp.0, "Only.webm");
        let pack = temp.0.join("Broken.tbjactions");
        let journal = journal_path(&pack).unwrap();
        fs::write(&journal, b"not a journal").unwrap();
        let stage = temp.0.join(format!("{STAGE_PREFIX}1-321000-0"));
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("pack-000.tmp"), b"staged").unwrap();

        let error = export(&pack, &[clip]).unwrap_err();
        assert!(error.to_string().contains("导出记录损坏"), "{error}");
        assert_eq!(fs::read(&journal).unwrap(), b"not a journal");
        assert_eq!(fs::read(stage.join("pack-000.tmp")).unwrap(), b"staged");
        assert!(!pack.exists());
    }
}
