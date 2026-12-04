use std::{
    io::{self, Read, Write},
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr,
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{
        LocalFree, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        ERROR_PIPE_NOT_CONNECTED, ERROR_SUCCESS, GENERIC_READ, HANDLE, HWND, INVALID_HANDLE_VALUE,
        WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        EqualSid, GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSID,
        SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
        FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT,
    },
    System::{
        Console::{AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
            WaitForMultipleObjects, WaitForSingleObject, INFINITE,
        },
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

use crate::{window::wide, Result};

pub(super) const READY: u32 = WM_APP + 30;
const MAX_REQUEST: usize = 4 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize)]
pub(super) enum Command {
    List,
    Play(String),
    Status(u64),
    Event(String),
}

pub(super) fn call(profile: &Path, command: Command) -> Result<String> {
    let request = encode(&command, MAX_REQUEST)?;
    let user = User::current()?;
    let endpoint = endpoint(profile, &user.sid_string()?)?;
    let deadline = Instant::now() + TIMEOUT;
    let handle = open_pipe(&endpoint, deadline).map_err(|error| {
        format!(
            "could not open action control for {}: {error}",
            profile.display()
        )
    })?;
    user.check_owner(&handle)?;
    let pipe = Pipe::new(handle)?;
    let mut stream = PipeStream {
        pipe: &pipe,
        stop: None,
        deadline,
    };
    stream.write_all(&request)?;
    let response = read_frame(&mut stream, MAX_RESPONSE)?;
    // Acknowledge consumption before the server disconnects and discards unread bytes.
    stream.write_all(&[0])?;
    serde_json::from_slice::<serde::de::IgnoredAny>(&response)?;
    Ok(String::from_utf8(response)?)
}

pub(super) fn write_stdout(json: &str) -> Result<()> {
    let stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if stdout.is_null() || stdout == INVALID_HANDLE_VALUE {
        checked(unsafe { AttachConsole(ATTACH_PARENT_PROCESS) })?;
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{json}")?;
    stdout.flush()?;
    Ok(())
}

struct Request {
    command: Command,
    reply: Sender<Value>,
    deadline: Instant,
}

pub(super) struct Server {
    requests: Receiver<Request>,
    stop: Arc<OwnedHandle>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub(super) fn start(profile: &Path, hwnd: HWND) -> Result<Self> {
        let user = User::current()?;
        let sid = user.sid_string()?;
        let endpoint = endpoint(profile, &sid)?;
        let pipe = Pipe::new(create_pipe(&endpoint, &sid)?)?;
        let stop = Arc::new(event()?);
        let worker_stop = Arc::clone(&stop);
        let (send, requests) = mpsc::sync_channel(1);
        let hwnd = hwnd as usize;
        let worker = thread::Builder::new()
            .name("action-ipc".into())
            .spawn(move || {
                if let Err(error) = serve(&pipe, &worker_stop, hwnd as HWND, &send) {
                    eprintln!("Action control server: {error}");
                }
            })?;
        Ok(Self {
            requests,
            stop,
            worker: Some(worker),
        })
    }

    pub(super) fn try_recv(&self) -> Option<(Command, Sender<Value>)> {
        while let Ok(request) = self.requests.try_recv() {
            if Instant::now() < request.deadline {
                return Some((request.command, request.reply));
            }
        }
        None
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(
    pipe: &Pipe,
    stop: &OwnedHandle,
    hwnd: HWND,
    send: &SyncSender<Request>,
) -> io::Result<()> {
    while !stopping(stop) {
        let connected = pipe.operation(Some(stop), None, |overlapped| unsafe {
            ConnectNamedPipe(pipe.handle.as_raw_handle(), overlapped)
        });
        match connected {
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => {}
            // A client can connect and close before ConnectNamedPipe runs.
            Err(error) if error.raw_os_error() == Some(ERROR_NO_DATA as i32) => {
                pipe.disconnect()?;
                continue;
            }
            Err(_) if stopping(stop) => return Ok(()),
            Err(error) => return Err(error),
        }
        let deadline = Instant::now() + TIMEOUT;
        let mut stream = PipeStream {
            pipe,
            stop: Some(stop),
            deadline,
        };
        // A failed exchange closes just this connection. The client receives a transport error.
        let _ = exchange(&mut stream, stop, hwnd, send);
        pipe.disconnect()?;
    }
    Ok(())
}

fn exchange(
    stream: &mut PipeStream<'_>,
    stop: &OwnedHandle,
    hwnd: HWND,
    send: &SyncSender<Request>,
) -> Result<()> {
    let command = serde_json::from_slice(&read_frame(stream, MAX_REQUEST)?)?;
    let (reply, response) = mpsc::channel();
    send.try_send(Request {
        command,
        reply,
        deadline: stream.deadline,
    })
    .map_err(|error| format!("action control queue: {error}"))?;
    checked(unsafe { PostMessageW(hwnd, READY, 0, 0) })?;
    let response = loop {
        if stopping(stop) {
            return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
        }
        let remaining = remaining(stream.deadline)?;
        // The UI replies with a standard channel, so poll shutdown only while a reply is pending.
        match response.recv_timeout(remaining.min(Duration::from_millis(20))) {
            Ok(value) => break value,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(error) => return Err(error.into()),
        }
    };
    stream.write_all(&encode(&response, MAX_RESPONSE)?)?;
    stream.read_exact(&mut [0])?;
    Ok(())
}

fn read_frame(stream: &mut PipeStream<'_>, limit: usize) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "action control frame is too large",
        ));
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn encode(value: &impl Serialize, limit: usize) -> serde_json::Result<Vec<u8>> {
    struct Bounded {
        bytes: Vec<u8>,
        max: usize,
    }
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.max - self.bytes.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "action control frame is too large",
                ));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded {
        bytes: vec![0; 4],
        max: limit + 4,
    };
    serde_json::to_writer(&mut output, value)?;
    let length = (output.bytes.len() - 4) as u32;
    output.bytes[..4].copy_from_slice(&length.to_le_bytes());
    Ok(output.bytes)
}

struct Pipe {
    handle: OwnedHandle,
    ready: OwnedHandle,
}

impl Pipe {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        Ok(Self {
            handle,
            ready: event()?,
        })
    }

    fn disconnect(&self) -> io::Result<()> {
        match checked(unsafe { DisconnectNamedPipe(self.handle.as_raw_handle()) }) {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED as i32) => Ok(()),
            result => result,
        }
    }

    fn operation(
        &self,
        stop: Option<&OwnedHandle>,
        deadline: Option<Instant>,
        start: impl FnOnce(*mut OVERLAPPED) -> BOOL,
    ) -> io::Result<u32> {
        if stop.is_some_and(stopping) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let timeout = deadline.map_or(Ok(INFINITE), wait_millis)?;
        let ready = self.ready.as_raw_handle();
        checked(unsafe { ResetEvent(ready) })?;
        let mut overlapped = OVERLAPPED {
            hEvent: ready,
            ..Default::default()
        };
        let mut len = 0;
        let handle = self.handle.as_raw_handle();
        if start(&mut overlapped) != 0 {
            checked(unsafe { GetOverlappedResult(handle, &overlapped, &mut len, 0) })?;
            return Ok(len);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        let wait = match stop {
            Some(stop) => {
                let handles = [ready, stop.as_raw_handle()];
                unsafe {
                    WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, timeout)
                }
            }
            None => unsafe { WaitForSingleObject(ready, timeout) },
        };
        let error = match wait {
            WAIT_OBJECT_0 => {
                checked(unsafe { GetOverlappedResult(handle, &overlapped, &mut len, 0) })?;
                return Ok(len);
            }
            WAIT_TIMEOUT => timed_out(),
            WAIT_FAILED => io::Error::last_os_error(),
            _ => io::ErrorKind::ConnectionAborted.into(),
        };
        // A canceled operation still owns the stack OVERLAPPED and I/O buffer until completion.
        unsafe {
            CancelIoEx(handle, &overlapped);
            GetOverlappedResult(handle, &overlapped, &mut len, 1);
        }
        Err(error)
    }
}

struct PipeStream<'a> {
    pipe: &'a Pipe,
    stop: Option<&'a OwnedHandle>,
    deadline: Instant,
}

impl Read for PipeStream<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.pipe
            .operation(self.stop, Some(self.deadline), |overlapped| unsafe {
                ReadFile(
                    self.pipe.handle.as_raw_handle(),
                    bytes.as_mut_ptr(),
                    bytes.len() as u32,
                    ptr::null_mut(),
                    overlapped,
                )
            })
            .map(|len| len as usize)
    }
}

impl Write for PipeStream<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pipe
            .operation(self.stop, Some(self.deadline), |overlapped| unsafe {
                WriteFile(
                    self.pipe.handle.as_raw_handle(),
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    ptr::null_mut(),
                    overlapped,
                )
            })
            .map(|len| len as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct LocalMem<T>(*mut T);

impl<T> Drop for LocalMem<T> {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0.cast()) };
    }
}

struct User(Vec<usize>);

impl User {
    fn current() -> io::Result<Self> {
        let mut token = ptr::null_mut();
        checked(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
        let token = owned(token)?;
        // TOKEN_USER contains a pointer into the returned buffer. Keep it heap allocated and aligned.
        let max = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
        let mut data = vec![0usize; max.div_ceil(size_of::<usize>())];
        let mut used = 0;
        checked(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                data.as_mut_ptr().cast(),
                max as u32,
                &mut used,
            )
        })?;
        Ok(Self(data))
    }

    fn sid(&self) -> PSID {
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    fn sid_string(&self) -> io::Result<String> {
        let mut text = ptr::null_mut();
        checked(unsafe { ConvertSidToStringSidW(self.sid(), &mut text) })?;
        let text = LocalMem(text);
        let length = (0..)
            .take_while(|&i| unsafe { *text.0.add(i) != 0 })
            .count();
        let units = unsafe { std::slice::from_raw_parts(text.0, length) };
        Ok(String::from_utf16_lossy(units))
    }

    fn check_owner(&self, handle: &OwnedHandle) -> io::Result<()> {
        let mut owner = ptr::null_mut();
        let mut descriptor = ptr::null_mut();
        let status = unsafe {
            GetSecurityInfo(
                handle.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let _descriptor = LocalMem(descriptor);
        if unsafe { EqualSid(owner, self.sid()) } == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "action control pipe belongs to another user",
            ));
        }
        Ok(())
    }
}

fn endpoint(profile: &Path, sid: &str) -> io::Result<Vec<u16>> {
    // Hash path spelling so first-run settings creation and atomic saves leave the name stable.
    let path = std::path::absolute(profile)?;
    let path = path.to_string_lossy().to_lowercase();
    let hash = path.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        let byte = if byte == b'/' { b'\\' } else { byte };
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    Ok(wide(&format!(r"\\.\pipe\TBJi-action-v1-{sid}-{hash:016x}")))
}

fn create_pipe(name: &[u16], sid: &str) -> io::Result<OwnedHandle> {
    let sddl = wide(&format!("O:{sid}D:P(A;;GA;;;{sid})"));
    let mut descriptor = ptr::null_mut();
    checked(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    })?;
    let descriptor = LocalMem(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    owned(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            16 * 1024,
            MAX_REQUEST as u32 + 4,
            TIMEOUT.as_millis() as u32,
            &attributes,
        )
    })
}

fn open_pipe(name: &[u16], deadline: Instant) -> io::Result<OwnedHandle> {
    loop {
        let pipe = owned(unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | FILE_WRITE_DATA,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        });
        match pipe {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                checked(unsafe { WaitNamedPipeW(name.as_ptr(), wait_millis(deadline)?) })?;
            }
            result => return result,
        }
    }
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn event() -> io::Result<OwnedHandle> {
    owned(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })
}

fn stopping(stop: &OwnedHandle) -> bool {
    unsafe { WaitForSingleObject(stop.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

fn checked(result: BOOL) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .ok_or_else(timed_out)
}

fn wait_millis(deadline: Instant) -> io::Result<u32> {
    Ok((remaining(deadline)?.as_millis() as u32).max(1))
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "action control timed out")
}
