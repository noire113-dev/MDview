use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::local_app_data_dir;

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const MAX_ACK_BYTES: u64 = 64;
const CONN_DEADLINE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstanceInfo {
    port: u16,
    token: String,
    pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ForwardRequest {
    token: String,
    files: Vec<String>,
    fragment: Option<String>,
}

fn current_session_id() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
        }
        let mut sid: u32 = 0;
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut sid) } != 0 {
            return sid;
        }
    }
    0
}

fn instance_file_path() -> Option<PathBuf> {
    let sid = current_session_id();
    Some(
        local_app_data_dir()?
            .join("mdview")
            .join(format!("instance-s{sid}.json")),
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_csprng_token() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
        };
        let mut buf = [0u8; 32];
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status == 0 {
            let mut hex = String::with_capacity(64);
            for b in buf {
                use std::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
            }
            return Some(hex);
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn absolutize_paths(files: &[PathBuf]) -> Vec<String> {
    let cwd = std::env::current_dir().ok();
    files
        .iter()
        .map(|p| {
            // `std::path::absolute` uses Win32 GetFullPathNameW, resolving drive-relative
            // paths like `C:notes.md` against the launching process's working directory.
            let abs = std::path::absolute(p).unwrap_or_else(|_| {
                if p.is_absolute() {
                    p.clone()
                } else if let Some(ref c) = cwd {
                    c.join(p)
                } else {
                    p.clone()
                }
            });
            abs.display().to_string()
        })
        .collect()
}

fn write_atomic_json(path: &PathBuf, json: &str) -> bool {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let Some(parent) = path.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    let pid = std::process::id();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!("instance.{pid}.{seq}.tmp"));
    let Ok(mut f) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
    else {
        return false;
    };
    if f.write_all(json.as_bytes()).is_err() || f.sync_all().is_err() {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    drop(f);
    for _ in 0..3 {
        if std::fs::rename(&tmp, path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

fn read_bounded_line(stream: &TcpStream, max_bytes: u64, deadline: Instant) -> Option<String> {
    let mut reader = BufReader::new(stream.take(max_bytes));
    let mut buf = Vec::with_capacity(256);
    loop {
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let rem = deadline - now;
        let _ = stream.set_read_timeout(Some(rem));
        let available = match reader.fill_buf() {
            Ok(slice) => slice,
            Err(_) => return None,
        };
        if available.is_empty() {
            break;
        }
        if let Some(nl) = available.iter().position(|&b| b == b'\n') {
            buf.extend_from_slice(&available[..=nl]);
            reader.consume(nl + 1);
            return String::from_utf8(buf).ok();
        }
        let len = available.len();
        buf.extend_from_slice(available);
        reader.consume(len);
        if buf.len() as u64 >= max_bytes {
            return None;
        }
    }
    None
}

enum ForwardOutcome {
    Forwarded,
    Retry,
    Fatal,
}

fn send_forward_once(files: &[String], fragment: Option<&str>) -> ForwardOutcome {
    let Some(path) = instance_file_path() else {
        return ForwardOutcome::Fatal;
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return ForwardOutcome::Retry;
    };
    let Ok(info) = serde_json::from_str::<InstanceInfo>(&raw) else {
        return ForwardOutcome::Retry;
    };
    if info.port == 0 || info.token.is_empty() {
        return ForwardOutcome::Retry;
    }

    let req = ForwardRequest {
        token: info.token,
        files: files.to_vec(),
        fragment: fragment.map(|s| s.to_owned()),
    };
    let Ok(mut line) = serde_json::to_string(&req) else {
        return ForwardOutcome::Fatal;
    };
    line.push('\n');
    if line.len() as u64 >= MAX_REQUEST_BYTES {
        return ForwardOutcome::Fatal;
    }

    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
        let _ = AllowSetForegroundWindow(info.pid);
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(180)) else {
        return ForwardOutcome::Retry;
    };
    let deadline = Instant::now() + CONN_DEADLINE;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));

    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return ForwardOutcome::Retry;
    }

    match read_bounded_line(&stream, MAX_ACK_BYTES, deadline).as_deref().map(str::trim) {
        Some("OK") => ForwardOutcome::Forwarded,
        Some("ERR") => ForwardOutcome::Fatal,
        _ => ForwardOutcome::Retry,
    }
}

pub enum SingleInstance {
    Forwarded,
    Primary(PrimaryGuard),
    Standalone,
}

pub struct PrimaryGuard {
    pid: u32,
    token: String,
    shutting_down: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(windows)]
    mutex_handle: isize,
}

impl Drop for PrimaryGuard {
    fn drop(&mut self) {
        // Immediately reject any in-flight TCP forwards before removing the instance file.
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(path) = instance_file_path() {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(info) = serde_json::from_str::<InstanceInfo>(&raw) {
                    if info.pid == self.pid
                        && constant_time_eq(info.token.as_bytes(), self.token.as_bytes())
                    {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }
        #[cfg(windows)]
        if self.mutex_handle != 0 {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(
                    self.mutex_handle as windows_sys::Win32::Foundation::HANDLE,
                );
            }
        }
    }
}

/// Atomically elect the primary instance using a per-user Win32 mutex.
/// If another primary already holds the mutex, retries forwarding with short backoff.
pub fn acquire_or_forward<F>(
    files: &[PathBuf],
    fragment: Option<&str>,
    on_request: F,
) -> SingleInstance
where
    F: Fn(Vec<PathBuf>, Option<String>) -> bool + Send + 'static,
{
    let abs_files = absolutize_paths(files);

    #[cfg(windows)]
    let try_acquire_mutex = || -> Option<(isize, bool)> {
        use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;

        let name: Vec<u16> = "Local\\mdview_single_instance_v1"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if h.is_null() {
            return None;
        }
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        Some((h as isize, existed))
    };

    #[cfg(windows)]
    let (mut mutex_handle, mut already_exists) = match try_acquire_mutex() {
        Some(pair) => pair,
        None => return SingleInstance::Standalone,
    };
    #[cfg(not(windows))]
    let already_exists = false;

    if already_exists {
        // Close our handle immediately so we do NOT keep the named mutex alive if the primary exits mid-retry.
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
            mutex_handle = 0;
        }
        let mut election_retries = 0;
        for delay in [0u64, 50, 100, 150, 200, 250, 300] {
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            match send_forward_once(&abs_files, fragment) {
                ForwardOutcome::Forwarded => return SingleInstance::Forwarded,
                ForwardOutcome::Fatal => {
                    // A shutting-down primary can reply ERR before dropping its handle.
                    // Retry only the election, never the rejected request.
                    election_retries = 5;
                    break;
                }
                ForwardOutcome::Retry => {}
            }
        }
        #[cfg(windows)]
        for attempt in 0..=election_retries {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Some((h, existed)) = try_acquire_mutex() {
                if !existed {
                    mutex_handle = h;
                    already_exists = false;
                    break;
                }
                unsafe {
                    windows_sys::Win32::Foundation::CloseHandle(
                        h as windows_sys::Win32::Foundation::HANDLE,
                    );
                }
            }
        }
        if already_exists {
            return SingleInstance::Standalone;
        }
    }

    // We own the primary mutex — remove any stale instance file before binding loopback server.
    let Some(path) = instance_file_path() else {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
        return SingleInstance::Standalone;
    };
    let _ = std::fs::remove_file(&path);
    let Some(token) = generate_csprng_token() else {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
        return SingleInstance::Standalone;
    };
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
        return SingleInstance::Standalone;
    };
    let Ok(addr) = listener.local_addr() else {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
        return SingleInstance::Standalone;
    };

    let pid = std::process::id();
    let info = InstanceInfo {
        port: addr.port(),
        token: token.clone(),
        pid,
    };
    let published = serde_json::to_string(&info)
        .ok()
        .is_some_and(|json| write_atomic_json(&path, &json));
    if !published {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                mutex_handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
        return SingleInstance::Standalone;
    }

    let server_token = token.clone();
    let shutting_down = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_shutdown = shutting_down.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            if server_shutdown.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(150)));
                let _ = stream.write_all(b"ERR\n");
                let _ = stream.flush();
                continue;
            }
            let deadline = Instant::now() + CONN_DEADLINE;
            if let Some(line) = read_bounded_line(&stream, MAX_REQUEST_BYTES, deadline) {
                if let Ok(req) = serde_json::from_str::<ForwardRequest>(line.trim()) {
                    if constant_time_eq(req.token.as_bytes(), server_token.as_bytes()) {
                        let accepted = !server_shutdown.load(std::sync::atomic::Ordering::SeqCst)
                            && {
                                let paths: Vec<PathBuf> =
                                    req.files.into_iter().map(PathBuf::from).collect();
                                on_request(paths, req.fragment)
                            };
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                        let _ = stream.write_all(if accepted { b"OK\n" } else { b"ERR\n" });
                        let _ = stream.flush();
                    }
                }
            }
        }
    });

    SingleInstance::Primary(PrimaryGuard {
        pid,
        token,
        shutting_down,
        #[cfg(windows)]
        mutex_handle,
    })
}
