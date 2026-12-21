use std::{
    cmp::Ordering,
    ffi::c_void,
    ptr,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use windows_sys::Win32::{
    Foundation::GetLastError,
    Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP},
    },
};

use crate::{dialog::Form, window, Pet, Result};

pub(super) const READY: u32 = WM_APP + 34;

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/2006sila/tb-ji/releases/latest";
const RELEASE_PAGE: &str = "https://github.com/2006sila/tb-ji/releases/latest";
const MAX_RESPONSE: usize = 256 * 1024;
const CHECK_DEADLINE: Duration = Duration::from_secs(12);

type CheckOutcome = std::result::Result<Release, String>;

/// No background job exists until the user explicitly clicks check-for-updates.
#[derive(Default)]
pub(crate) struct State {
    job: Option<mpsc::Receiver<CheckOutcome>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    tag: String,
    version: Version,
    notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    core: Vec<u64>,
    pre: Vec<PreId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Number(u64),
    Text(String),
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(left: &[PreId], right: &[PreId]) -> Ordering {
    for (a, b) in left.iter().zip(right) {
        let order = match (a, b) {
            (PreId::Number(a), PreId::Number(b)) => a.cmp(b),
            (PreId::Number(_), PreId::Text(_)) => Ordering::Less,
            (PreId::Text(_), PreId::Number(_)) => Ordering::Greater,
            (PreId::Text(a), PreId::Text(b)) => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim();
    let text = text
        .strip_prefix('v')
        .or_else(|| text.strip_prefix('V'))
        .unwrap_or(text);
    if text.is_empty() {
        return None;
    }
    let text = match text.split_once('+') {
        Some((core, build)) => {
            if build.is_empty()
                || !build
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
            {
                return None;
            }
            core
        }
        None => text,
    };
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    if core.is_empty() {
        return None;
    }
    let mut numbers = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        numbers.push(part.parse::<u64>().ok()?);
    }
    let mut identifiers = Vec::new();
    if let Some(pre) = pre {
        if pre.is_empty() {
            return None;
        }
        for part in pre.split('.') {
            if part.is_empty() {
                return None;
            }
            if part.bytes().all(|byte| byte.is_ascii_digit()) {
                identifiers.push(PreId::Number(part.parse::<u64>().ok()?));
            } else if part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                identifiers.push(PreId::Text(part.to_string()));
            } else {
                return None;
            }
        }
    }
    // Treat omitted trailing zeroes as equivalent (v1.0 and v1.0.0).
    while numbers.len() > 1 && numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(Version {
        core: numbers,
        pre: identifiers,
    })
}

#[derive(Deserialize)]
struct ReleasePayload {
    #[serde(default)]
    tag_name: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

fn check_response_size(len: usize) -> std::result::Result<(), String> {
    if len > MAX_RESPONSE {
        Err(format!(
            "GitHub 响应过大（超过 {} KiB）。",
            MAX_RESPONSE / 1024
        ))
    } else {
        Ok(())
    }
}

fn parse_release_response(status: u32, body: &[u8]) -> std::result::Result<Release, String> {
    if status != 200 {
        return Err(match status {
            403 => "GitHub 拒绝了请求（HTTP 403，可能已达到访问频率限制）。".into(),
            404 => "没有找到发布信息（HTTP 404）。".into(),
            _ => format!("GitHub 返回 HTTP {status}。"),
        });
    }
    check_response_size(body.len())?;
    // Serde also accepts positional arrays for structs. GitHub returns an object.
    if !body.trim_ascii_start().starts_with(b"{") {
        return Err("无法解析 GitHub 响应，预期为发布信息对象。".into());
    }
    let payload: ReleasePayload =
        serde_json::from_slice(body).map_err(|error| format!("无法解析 GitHub 响应：{error}"))?;
    let tag = payload
        .tag_name
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if tag.is_empty() {
        return Err("GitHub 响应缺少版本号。".into());
    }
    let version = parse_version(&tag).ok_or_else(|| format!("无法识别的版本号：{tag}"))?;
    Ok(Release {
        tag,
        version,
        notes: payload.body.unwrap_or_default(),
    })
}

fn display_notes(body: &str) -> String {
    let cleaned = body.trim().replace("\r\n", "\n").replace('\r', "\n");
    if cleaned.is_empty() {
        return "（此版本未附带更新说明）".into();
    }
    cleaned
}

struct InternetHandle(*mut c_void);

impl Drop for InternetHandle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn net_error(stage: &str) -> String {
    let code = unsafe { GetLastError() };
    format!("网络请求失败（{stage}，WinHTTP 错误 {code}）。请确认设备已联网后重试。")
}

fn owned(handle: *mut c_void, stage: &str) -> std::result::Result<InternetHandle, String> {
    if handle.is_null() {
        Err(net_error(stage))
    } else {
        Ok(InternetHandle(handle))
    }
}

fn fetch_latest() -> CheckOutcome {
    let deadline = Instant::now() + CHECK_DEADLINE;
    let agent = window::wide(&format!("TBJi-Native/{CURRENT_VERSION}"));
    let session = owned(
        unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        },
        "初始化网络",
    )?;
    if unsafe { WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 6000) } == 0 {
        return Err(net_error("设置超时"));
    }
    let host = window::wide(API_HOST);
    let connect = owned(
        unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) },
        "连接 GitHub",
    )?;
    let verb = window::wide("GET");
    let path = window::wide(API_PATH);
    let request = owned(
        unsafe {
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                path.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        },
        "创建请求",
    )?;
    let headers = window::wide(&format!(
        "User-Agent: TBJi-Native/{CURRENT_VERSION}\r\nAccept: application/vnd.github+json\r\n"
    ));
    if unsafe { WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, ptr::null(), 0, 0, 0) }
        == 0
    {
        return Err(net_error("发送请求"));
    }
    if unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0 {
        return Err(net_error("等待响应"));
    }
    let mut status = 0u32;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast::<c_void>(),
            &mut status_len,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(net_error("读取状态码"));
    }
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if Instant::now() >= deadline {
            return Err("检查更新超时，请确认网络连接后重试。".into());
        }
        let mut read = 0u32;
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as u32,
                &mut read,
            )
        } == 0
        {
            return Err(net_error("读取响应"));
        }
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
        check_response_size(body.len())?;
    }
    parse_release_response(status, &body)
}

fn open_release_page() -> std::result::Result<(), String> {
    let verb = window::wide("open");
    let url = window::wide(RELEASE_PAGE);
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(format!(
            "无法调用系统浏览器（错误码 {}）。",
            result as isize
        ))
    } else {
        Ok(())
    }
}

impl Pet {
    /// Starts a single background check against the official GitHub release
    /// feed. Called only from the explicit button; never from startup.
    pub(super) fn check_updates(&mut self) -> Result<()> {
        if self.update_check.job.is_some() {
            self.system_status = Some("正在检查更新，请稍候…".into());
            self.refresh_system();
            return Ok(());
        }
        let (sender, receiver) = mpsc::channel();
        let wake = self.hwnd as usize;
        match thread::Builder::new()
            .name("tbji-update".into())
            .spawn(move || {
                let outcome = fetch_latest();
                if sender.send(outcome).is_ok() {
                    unsafe { PostMessageW(wake as _, READY, 0, 0) };
                }
            }) {
            Ok(_) => {
                self.update_check.job = Some(receiver);
                self.system_status = Some("正在检查更新…".into());
            }
            Err(error) => {
                self.system_status = Some(format!("无法启动更新检查：{error}"));
            }
        }
        self.refresh_system();
        Ok(())
    }

    /// Drains the background result without blocking; the main loop also calls
    /// this every iteration so a swallowed wake message cannot lose a result.
    pub(super) fn update_ready(&mut self) -> Result<()> {
        let Some(job) = &self.update_check.job else {
            return Ok(());
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err("后台检查任务意外结束。".to_owned()),
        };
        self.update_check.job = None;
        match result {
            Ok(release) => self.show_update(release),
            Err(error) => self.fail_update(format!("检查更新失败：{error}")),
        }
        Ok(())
    }

    fn fail_update(&mut self, message: String) {
        let owner = self.tool_owner();
        self.system_status = Some(message.clone());
        self.refresh_system();
        crate::dialog::error(owner, &message);
    }

    fn show_update(&mut self, release: Release) {
        let owner = self.tool_owner();
        let Some(current) = parse_version(CURRENT_VERSION) else {
            self.fail_update("内置版本号格式无效。".into());
            return;
        };
        let newer = release.version > current;
        let dark = self.store.settings.settings_studio;
        let mut form = Form::styled(
            if newer {
                "发现新版本"
            } else {
                "检查更新"
            },
            348,
            258,
            dark,
        );
        form.heading(
            if newer {
                "发现新版本"
            } else {
                "已是最新版本"
            },
            16,
            16,
            316,
            22,
        );
        form.caption(
            &format!("官方最新 {} · 当前 v{CURRENT_VERSION}", release.tag),
            16,
            42,
            316,
            14,
        );
        form.heading("更新说明", 16, 59, 316, 14);
        // Focus Close first so opening the dialog leaves the notes unselected;
        // Enter activates this button, never the release page.
        form.button(2, "关闭", 166, 222, 62, 20);
        form.notes(100, &display_notes(&release.notes), 16, 77, 316, 118);
        form.caption(
            "用默认浏览器打开官方 GitHub 发布页，不会自动下载或安装。",
            16,
            202,
            316,
            16,
        );
        form.primary(3, "打开官方发布页", 236, 222, 96, 20);
        let open = match form.run(owner, |_, id| id == 3) {
            Ok(open) => open,
            Err(error) => {
                self.fail_update(format!("无法显示更新窗口：{error}"));
                return;
            }
        };
        if open {
            match open_release_page() {
                Ok(()) => {
                    self.system_status = Some(format!(
                        "已在浏览器打开官方发布页（最新版本 {}）。",
                        release.tag
                    ));
                }
                Err(error) => {
                    let owner = self.tool_owner();
                    self.system_status = Some(format!("无法打开浏览器：{error}"));
                    self.refresh_system();
                    crate::dialog::error(owner, &format!("无法打开浏览器：{error}"));
                    return;
                }
            }
        } else if newer {
            self.system_status = Some(format!("发现新版本 {}，已暂不更新。", release.tag));
        } else {
            self.system_status = Some(format!("当前已是最新版本（v{CURRENT_VERSION}）。"));
        }
        self.refresh_system();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        parse_version(text).unwrap_or_else(|| panic!("expected valid version: {text}"))
    }

    #[test]
    fn parses_release_tags_and_build_metadata() {
        assert_eq!(version("0.5.9"), version("v0.5.9"));
        assert_eq!(version(" V2.0 "), version("2.0"));
        assert_eq!(version("1.2.3+build.7"), version("v1.2.3"));
        assert_eq!(version("1.2.3-rc.1+sha.abc"), version("1.2.3-rc.1"));
        assert!(parse_version("1.2.3+build").is_some());
    }

    #[test]
    fn rejects_malformed_versions() {
        for text in [
            "",
            "v",
            "V",
            "1..2",
            ".1",
            "1.",
            "1.2.x",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-+build",
            "1.2.3-alpha..1",
            "1.2.3-alpha_1",
            "1.2.3+build+meta",
            "1.2.3+build space",
            "１.２.３",
            "99999999999999999999.0.0",
        ] {
            assert!(parse_version(text).is_none(), "{text:?} should be rejected");
        }
    }

    #[test]
    fn compares_numeric_segments_not_lexicographically() {
        assert!(version("0.5.10") > version("0.5.9"));
        assert!(version("0.6.0") > version("0.5.99"));
        assert!(version("1.0.0.1") > version("1.0.0"));
        assert!(version("v1.0.0") < version("2.0"));
        assert_eq!(version("1.0").cmp(&version("v1.0.0")), Ordering::Equal);
    }

    #[test]
    fn prereleases_sort_before_their_release_in_semver_order() {
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(
                version(pair[0]) < version(pair[1]),
                "{} should be less than {}",
                pair[0],
                pair[1]
            );
        }
        assert!(version("1.0.0-2") < version("1.0.0-alpha"));
        assert!(version("1.0.0-alpha") > version("0.9.9"));
    }

    #[test]
    fn parses_github_release_response() {
        let body = r#"{"tag_name":"v0.6.0","name":"TB 姬 0.6","body":"- 修复若干问题\r\n- 新增功能","draft":false}"#.as_bytes();
        let release = parse_release_response(200, body).unwrap();
        assert_eq!(release.tag, "v0.6.0");
        assert_eq!(release.version, version("0.6.0"));
        assert_eq!(release.notes, "- 修复若干问题\r\n- 新增功能");
        assert_eq!(display_notes(&release.notes), "- 修复若干问题\n- 新增功能");
    }

    #[test]
    fn accepts_missing_or_null_release_body() {
        let missing = parse_release_response(200, br#"{"tag_name":"v0.6.0"}"#).unwrap();
        assert_eq!(missing.notes, "");
        assert_eq!(display_notes(&missing.notes), "（此版本未附带更新说明）");
        let null = parse_release_response(200, br#"{"tag_name":" 0.6.0 ","body":null}"#).unwrap();
        assert_eq!(null.tag, "0.6.0");
        assert_eq!(null.notes, "");
        assert_eq!(display_notes("  \r\n "), "（此版本未附带更新说明）");
    }

    #[test]
    fn rejects_bad_release_payloads_and_statuses() {
        for (status, body, expected) in [
            (403, br#"{"message":"rate limit"}"#.as_slice(), "403"),
            (404, b"{}".as_slice(), "404"),
            (500, b"".as_slice(), "500"),
            (200, b"".as_slice(), "解析"),
            (200, b"not json".as_slice(), "解析"),
            (200, b"[]".as_slice(), "解析"),
            (200, br#"["v99.0.0"]"#.as_slice(), "解析"),
            (200, br#"{}"#.as_slice(), "缺少版本号"),
            (200, br#"{"tag_name":null}"#.as_slice(), "缺少版本号"),
            (200, br#"{"tag_name":"   "}"#.as_slice(), "缺少版本号"),
            (200, br#"{"tag_name":123}"#.as_slice(), "解析"),
            (
                200,
                br#"{"tag_name":"v0.6.0","body":123}"#.as_slice(),
                "解析",
            ),
            (200, br#"{"tag_name":"nightly"}"#.as_slice(), "无法识别"),
        ] {
            let error = parse_release_response(status, body).unwrap_err();
            assert!(
                error.contains(expected),
                "status {status}, body {:?}: {error}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn rejects_oversized_release_response() {
        let mut body = br#"{"tag_name":"v0.6.0","body":""#.to_vec();
        body.resize(MAX_RESPONSE, b' ');
        body.extend_from_slice(br#""}"#);
        let error = parse_release_response(200, &body).unwrap_err();
        assert!(error.contains("响应过大"), "{error}");
        assert!(check_response_size(MAX_RESPONSE).is_ok());
    }

    #[test]
    fn keeps_full_release_notes_without_truncation() {
        let long = format!("{}\n{}", "更".repeat(3000), "新增功能");
        let notes = display_notes(&long);
        assert_eq!(notes.chars().count(), 3000 + 1 + 4);
        assert!(notes.ends_with("\n新增功能"));
        assert_eq!(
            display_notes("  first\r\nsecond\rthird  "),
            "first\nsecond\nthird"
        );
    }

    #[test]
    fn release_older_or_equal_to_current_is_not_an_update() {
        let current = version(CURRENT_VERSION);
        let same = parse_release_response(200, br#"{"tag_name":"0.5.9"}"#).unwrap();
        assert!(same.version <= current);
        let newer = parse_release_response(
            200,
            format!(r#"{{"tag_name":"v{}"}}"#, newer_than_current()).as_bytes(),
        )
        .unwrap();
        assert!(newer.version > current);
    }

    fn newer_than_current() -> String {
        let mut parts: Vec<u64> = CURRENT_VERSION
            .split('.')
            .filter_map(|part| part.parse().ok())
            .collect();
        *parts.last_mut().unwrap() += 1;
        parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }
}
