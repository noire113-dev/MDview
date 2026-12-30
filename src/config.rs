use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    pub custom_editor: Option<String>,
    #[serde(default)]
    pub window_bounds: Option<WindowBounds>,
    #[serde(default)]
    pub recent_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecentFileItem {
    pub title: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedEditor {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EditorInfo {
    pub custom_path: Option<String>,
    pub custom_name: Option<String>,
    pub custom_exists: bool,
    pub detected: Vec<DetectedEditor>,
}

const MAX_RECENT_FILES: usize = 8;

#[cfg(windows)]
pub(crate) fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    let mut ptr = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut ptr) };
    if ptr.is_null() {
        return None;
    }
    // The shell owns the allocation contract even on a failed lookup.
    let path = (hr >= 0).then(|| unsafe {
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let wide = std::slice::from_raw_parts(ptr, len);
        PathBuf::from(std::ffi::OsString::from_wide(wide))
    });
    unsafe { CoTaskMemFree(ptr.cast()) };
    path.filter(|p| p.is_absolute())
}

/// Resolve the per-user LocalAppData directory via Win32, then the environment.
pub fn local_app_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData) {
        return Some(path);
    }
    local_app_data_from_env(std::env::var_os("LOCALAPPDATA"))
}

fn local_app_data_from_env(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

/// Detect UNC paths (`\\...`, `//...`) and mapped network/removable drives so the UI thread
/// never blocks for 20-45s on offline SMB shares.
pub fn is_potentially_remote_path(path: &str) -> bool {
    // Keep the drive letter for GetDriveTypeW, including mapped drives.
    let path = strip_verbatim_drive_prefix(path);
    if path.starts_with(r"\\") || path.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
            const DRIVE_UNKNOWN: u32 = 0;
            const DRIVE_NO_ROOT_DIR: u32 = 1;
            const DRIVE_REMOTE: u32 = 4;
            const DRIVE_CDROM: u32 = 5;
            let root = [bytes[0] as u16, b':' as u16, b'\\' as u16, 0u16];
            let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
            return matches!(
                kind,
                DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR | DRIVE_REMOTE | DRIVE_CDROM
            );
        }
    }
    false
}

pub(crate) fn strip_verbatim_drive_prefix(path: &str) -> &str {
    path.strip_prefix(r"\\?\")
        .filter(|rest| {
            matches!(rest.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
        })
        .unwrap_or(path)
}

fn normalize_recent_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

#[cfg(windows)]
struct ConfigLockGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ConfigLockGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn acquire_config_lock() -> Option<ConfigLockGuard> {
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let name: Vec<u16> = "Local\\mdview_config_lock_v1"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if h.is_null() {
        return None;
    }
    let wait = unsafe { WaitForSingleObject(h, 2000) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
        Some(ConfigLockGuard(h))
    } else {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(h);
        }
        None
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        Some(local_app_data_dir()?.join("mdview").join("config.json"))
    }

    fn load_checked(backup_corrupt: bool) -> Result<Self, String> {
        let Some(path) = Self::config_path() else {
            return Ok(Self::default());
        };
        Self::load_from_path(&path, backup_corrupt)
    }

    fn load_from_path(path: &Path, backup_corrupt: bool) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("설정 파일 읽기 실패: {e}")),
        };
        let parsed = std::str::from_utf8(&bytes).ok().and_then(|s| {
            let clean = s.strip_prefix('\u{feff}').unwrap_or(s);
            serde_json::from_str::<Self>(clean).ok()
        });
        if parsed.is_none() && backup_corrupt {
            // Only the writer holding the config lock backs up the bytes it actually read.
            backup_corrupt_config(path, &bytes)
                .map_err(|e| format!("손상된 설정 백업 실패(덮어쓰기 중단): {e}"))?;
        }
        Ok(parsed.unwrap_or_default())
    }

    pub fn load() -> Self {
        Self::load_checked(false).unwrap_or_default()
    }

    fn update_on_disk<F>(&mut self, mutate: F) -> Result<(), String>
    where
        F: FnOnce(&mut AppConfig),
    {
        #[cfg(windows)]
        let _lock = acquire_config_lock()
            .ok_or_else(|| "설정 잠금을 획득할 수 없습니다.".to_owned())?;
        // Reload latest config from disk so concurrent windows never clobber each other's changes;
        // abort if an existing config cannot be read (e.g. sharing violation) rather than overwriting it.
        let mut latest = Self::load_checked(true)?;
        mutate(&mut latest);
        latest.save()?;
        *self = latest;
        Ok(())
    }

    pub fn save(&self) -> Result<(), String> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let path = Self::config_path()
            .ok_or_else(|| "LOCALAPPDATA 경로를 확인할 수 없습니다.".to_owned())?;
        let parent = path
            .parent()
            .ok_or_else(|| "설정 경로가 올바르지 않습니다.".to_owned())?;
        std::fs::create_dir_all(parent).map_err(|e| format!("설정 폴더 생성 실패: {e}"))?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("설정 직렬화 실패: {e}"))?;

        let pid = std::process::id();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!("config.{pid}.{seq}.tmp"));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("임시 설정 파일 생성 실패: {e}"))?;
        if let Err(e) = f.write_all(json.as_bytes()).and_then(|_| f.sync_all()) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("설정 저장 실패: {e}"));
        }
        drop(f);

        let mut last_err = None;
        for _ in 0..3 {
            match std::fs::rename(&tmp, &path) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
        }
        let _ = std::fs::remove_file(&tmp);
        Err(format!(
            "설정 교체 실패: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown".to_owned())
        ))
    }

    pub fn set_custom_editor(&mut self, editor_path: String) -> Result<(), String> {
        self.update_on_disk(|cfg| {
            cfg.custom_editor = Some(editor_path);
        })
    }

    pub fn clear_custom_editor(&mut self) -> Result<(), String> {
        self.update_on_disk(|cfg| {
            cfg.custom_editor = None;
        })
    }

    pub fn has_recent_file(&self, path: &str) -> bool {
        let key = normalize_recent_key(path);
        self.recent_files
            .iter()
            .any(|p| normalize_recent_key(p) == key)
    }

    pub fn set_window_bounds(&mut self, bounds: WindowBounds) {
        if !(400..=16384).contains(&bounds.width) || !(300..=16384).contains(&bounds.height) {
            return;
        }
        if bounds.x <= -30000 || bounds.y <= -30000 {
            return;
        }
        let _ = self.update_on_disk(|cfg| {
            cfg.window_bounds = Some(bounds);
        });
    }

    pub fn validated_window_bounds(
        &self,
        monitors: impl Iterator<Item = tao::monitor::MonitorHandle>,
    ) -> Option<WindowBounds> {
        let b = self.window_bounds.as_ref()?;
        crate::win_snap::validate_bounds_on_monitors(b, monitors)
    }

    pub fn record_recent_file(&mut self, path: &Path) {
        let clean = crate::strip_verbatim_prefix(path)
            .to_string_lossy()
            .replace('/', "\\");
        let key = normalize_recent_key(&clean);
        let _ = self.update_on_disk(|cfg| {
            cfg.recent_files
                .retain(|p| normalize_recent_key(p) != key);
            cfg.recent_files.insert(0, clean);
            cfg.recent_files.truncate(MAX_RECENT_FILES);
        });
    }

    pub fn remove_recent_file(&mut self, path: &str) -> Result<(), String> {
        let key = normalize_recent_key(path);
        self.update_on_disk(|cfg| {
            cfg.recent_files
                .retain(|p| normalize_recent_key(p) != key);
        })
    }

    pub fn recent_items(&self) -> Vec<RecentFileItem> {
        self.recent_files
            .iter()
            .filter(|p| is_potentially_remote_path(p) || Path::new(p).is_file())
            .take(MAX_RECENT_FILES)
            .map(|p| {
                let title = Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(p)
                    .to_owned();
                RecentFileItem {
                    title,
                    path: p.clone(),
                }
            })
            .collect()
    }

    pub fn editor_info(&self) -> EditorInfo {
        let custom_path = self.custom_editor.clone().filter(|s| !s.trim().is_empty());
        let custom_name = custom_path.as_deref().map(editor_display_name);
        let custom_exists = custom_path
            .as_deref()
            .is_some_and(|p| is_potentially_remote_path(p) || Path::new(p).is_file());
        EditorInfo {
            custom_path,
            custom_name,
            custom_exists,
            detected: detect_installed_editors().to_vec(),
        }
    }
}

fn backup_corrupt_config(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut backup = path.with_file_name("config.json.corrupt");
    let mut suffix = 0u64;
    let mut file = loop {
        match std::fs::File::create_new(&backup) {
            Ok(file) => break file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix += 1;
                backup.set_file_name(format!("config.json.corrupt.{suffix}"));
            }
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(backup);
        return Err(e);
    }
    Ok(())
}

pub fn editor_display_name(path: &str) -> String {
    let p = Path::new(path);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("편집기");
    match stem.to_ascii_lowercase().as_str() {
        "code" => "VS Code".to_owned(),
        "code - insiders" => "VS Code Insiders".to_owned(),
        "cursor" => "Cursor".to_owned(),
        "notepad++" => "Notepad++".to_owned(),
        "notepad" => "메모장".to_owned(),
        "sublime_text" => "Sublime Text".to_owned(),
        "zed" => "Zed".to_owned(),
        "antigravity" => "Antigravity".to_owned(),
        "windsurf" => "Windsurf".to_owned(),
        _ => stem.to_owned(),
    }
}

static DETECTED_EDITORS: OnceLock<Vec<DetectedEditor>> = OnceLock::new();

pub fn detect_installed_editors() -> &'static [DetectedEditor] {
    DETECTED_EDITORS.get_or_init(|| {
        let mut candidates: Vec<(&str, PathBuf)> = Vec::new();
        if let Some(local) = local_app_data_dir() {
            candidates.push((
                "VS Code",
                local.join(r"Programs\Microsoft VS Code\Code.exe"),
            ));
            candidates.push(("Cursor", local.join(r"Programs\cursor\Cursor.exe")));
            candidates.push(("Zed", local.join(r"Programs\Zed\Zed.exe")));
            candidates.push((
                "Antigravity",
                local.join(r"Programs\Antigravity\Antigravity.exe"),
            ));
            candidates.push(("Windsurf", local.join(r"Programs\Windsurf\Windsurf.exe")));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            candidates.push(("VS Code", pf.join(r"Microsoft VS Code\Code.exe")));
            candidates.push(("Notepad++", pf.join(r"Notepad++\notepad++.exe")));
            candidates.push(("Sublime Text", pf.join(r"Sublime Text\sublime_text.exe")));
        }
        if let Some(pf86) = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from) {
            candidates.push(("Notepad++", pf86.join(r"Notepad++\notepad++.exe")));
        }

        let mut found = Vec::new();
        let mut seen_names = std::collections::HashSet::new();
        for (name, path) in candidates {
            if path.is_file() && seen_names.insert(name) {
                found.push(DetectedEditor {
                    name: name.to_owned(),
                    path: path.display().to_string(),
                });
            }
        }
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn local_app_data_fallback_requires_an_absolute_path() {
        assert!(local_app_data_from_env(None).is_none());
        for relative in ["", ".", "some/folder", r"C:relative", r"\rooted"] {
            assert!(local_app_data_from_env(Some(relative.into())).is_none());
        }
        let absolute = std::env::temp_dir();
        assert_eq!(
            local_app_data_from_env(Some(absolute.clone().into())),
            Some(absolute)
        );
    }

    #[test]
    fn verbatim_drives_use_the_same_remote_check_as_ordinary_drives() {
        assert_eq!(
            is_potentially_remote_path(r"\\?\C:\notes.md"),
            is_potentially_remote_path(r"C:\notes.md")
        );
        assert!(is_potentially_remote_path(r"\\?\unc\server\share\notes.md"));
        assert!(is_potentially_remote_path(r"\\server\share\notes.md"));
    }

    #[test]
    fn corrupt_config_is_backed_up_only_before_writing_and_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("mdview-config-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("config.json");
        let first = dir.join("config.json.corrupt");
        let second = dir.join("config.json.corrupt.1");
        fs::write(&path, b"bad json").unwrap();
        AppConfig::load_from_path(&path, false).unwrap();
        assert!(!first.exists());
        AppConfig::load_from_path(&path, true).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"bad json");
        assert!(!second.exists());
        fs::write(&path, b"\xff").unwrap();
        AppConfig::load_from_path(&path, true).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"bad json");
        assert_eq!(fs::read(&second).unwrap(), b"\xff");
        fs::write(&path, b"{}").unwrap();
        AppConfig::load_from_path(&path, true).unwrap();
        assert!(!dir.join("config.json.corrupt.2").exists());
        fs::remove_file(path).unwrap();
        fs::remove_file(first).unwrap();
        fs::remove_file(second).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
