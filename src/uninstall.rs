#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
};
#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SAM_FLAGS, RRF_NOEXPAND,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCloseKey, RegDeleteTreeW, RegDeleteValueW,
    RegGetValueW, RegOpenKeyExW,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO,
    MESSAGEBOX_STYLE, MessageBoxW,
};

#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\mdview";
#[cfg(windows)]
const PROG_ID: &str = "mdview.Markdown";

#[cfg(windows)]
struct SetupMutexGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SetupMutexGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn acquire_setup_mutex() -> Option<SetupMutexGuard> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let name = to_wide(r"Local\mdview_setup_mutex");
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    match unsafe { WaitForSingleObject(handle, 3000) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Some(SetupMutexGuard(handle)),
        _ => {
            unsafe { CloseHandle(handle) };
            None
        }
    }
}

#[cfg(windows)]
fn abort_uninstall(quiet: bool, reason: &str) -> ! {
    if !quiet {
        message("mdview 제거 중단", reason, MB_OK | MB_ICONWARNING);
    }
    std::process::exit(1);
}

#[cfg(windows)]
pub fn run(quiet: bool) {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    let Some(local) = crate::config::local_app_data_dir().filter(|p| p.is_absolute()) else {
        if quiet {
            std::process::exit(1);
        }
        return;
    };
    let Ok(exe) = std::env::current_exe() else {
        if quiet {
            std::process::exit(1);
        }
        return;
    };
    // A reinstall can replace this path while the confirmation dialog is open.
    let orig_exe_identity = exe_file_identity(&exe);
    let install_dir = local.join(r"Programs\mdview");
    let installed_here = is_installed_exe(&exe, &install_dir);
    if !installed_here && !is_registered_exe(&exe) {
        if !quiet {
            message(
                "mdview 제거",
                "현재 실행 파일이 mdview 설치 정보와 일치하지 않습니다. 제거를 중단했습니다.",
                MB_OK | MB_ICONWARNING,
            );
        } else {
            std::process::exit(1);
        }
        return;
    }

    if !quiet
        && message(
            "mdview 제거",
            "mdview와 함께 Markdown 파일 연결, 시작 메뉴 바로 가기, 캐시 및 설정을 모두 제거하시겠습니까?",
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) != IDYES
    {
        return;
    }

    // Never unregister or delete files while another mdview window is still running.
    // Politely request WM_CLOSE on other running instances and wait briefly before aborting.
    let scan = || {
        find_other_mdview_pids(&exe).unwrap_or_else(|e| {
            abort_uninstall(
                quiet,
                &format!("실행 중인 mdview 프로세스를 확인할 수 없습니다: {e}"),
            )
        })
    };
    let mut running = scan();
    if !running.is_empty() {
        close_pids_politely(&running);
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            running = scan();
            if running.is_empty() {
                break;
            }
        }
        if !running.is_empty() {
            abort_uninstall(
                quiet,
                "mdview 창이 아직 열려 있습니다. 모든 mdview 창을 닫고 다시 시도하세요.",
            );
        }
    }

    let Some(setup_lock) = acquire_setup_mutex() else {
        abort_uninstall(
            quiet,
            "설치 잠금을 획득할 수 없습니다. 다른 설치 또는 제거 작업이 끝나면 다시 시도하세요.",
        );
    };
    if orig_exe_identity == (0, 0) || exe_file_identity(&exe) != orig_exe_identity {
        drop(setup_lock);
        abort_uninstall(
            quiet,
            "설치 파일이 변경되었거나 확인할 수 없습니다. 다시 시도하세요.",
        );
    }
    let mut warnings: Vec<String> = Vec::new();
    remove_registration(&mut warnings);
    let programs = crate::config::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Programs)
        .or_else(|| {
            absolute_env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs"))
        });
    if let Some(dir) = programs {
        if let Err(e) = std::fs::remove_file(dir.join("mdview.lnk"))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            warnings.push(format!("시작 메뉴 바로 가기를 삭제할 수 없습니다: {e}"));
        }
    } else {
        warnings.push("시작 메뉴 폴더를 찾을 수 없습니다.".to_owned());
    }
    let cache = local.join("mdview");
    if ordinary_directory(&cache) {
        let mut last_err: Option<String> = None;
        for attempt in 0..15 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            match clean_mdview_cache_dir(&cache) {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        if let Some(e) = last_err {
            warnings.push(format!("캐시/설정 폴더 일부 삭제 실패: {e}"));
        }
    }
    drop(setup_lock);
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }

    // A modal dialog must not keep the executable locked during cleanup.
    if !quiet {
        let text = if !warnings.is_empty() {
            format!(
                "mdview 제거 중 일부 항목을 정리하지 못했습니다.\n{}",
                warnings.join("\n")
            )
        } else if installed_here {
            "mdview 제거가 완료되었습니다. 이 창을 닫으면 설치 파일이 정리됩니다.".to_owned()
        } else {
            "mdview 등록 정보, 캐시 및 설정을 제거했습니다.".to_owned()
        };
        let icon = if warnings.is_empty() {
            MB_OK | MB_ICONINFORMATION
        } else {
            MB_OK | MB_ICONWARNING
        };
        message("mdview 제거", &text, icon);
    }

    // Never use a directory supplied by the registry as a deletion target.
    if installed_here {
        let mut spawn_err: Option<String> = None;
        match cleanup_command_with_identity(&install_dir, orig_exe_identity) {
            Some(mut cleanup) => {
                if let Err(e) = cleanup.spawn() {
                    spawn_err = Some(format!("설치 파일 정리 작업 시작 실패: {e}"));
                }
            }
            None => spawn_err = Some("설치 파일 정리 명령을 준비할 수 없습니다.".to_owned()),
        }
        if let Some(err) = spawn_err {
            if !quiet {
                message("mdview 제거 경고", &err, MB_OK | MB_ICONWARNING);
            }
            warnings.push(err);
        }
    }
    if quiet && !warnings.is_empty() {
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn is_known_mdview_cache_file(name: &str) -> bool {
    if name == "config.json" || name == "config.json.corrupt" || name == "instance.json" {
        return true;
    }
    if let Some(rest) = name.strip_prefix("config.json.corrupt.") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(rest) = name
        .strip_prefix("config.")
        .or_else(|| name.strip_prefix("instance."))
        .and_then(|s| s.strip_suffix(".tmp"))
    {
        let mut parts = rest.split('.');
        return matches!(
            (parts.next(), parts.next(), parts.next()),
            (Some(a), Some(b), None)
                if !a.is_empty()
                    && !b.is_empty()
                    && a.bytes().all(|c| c.is_ascii_digit())
                    && b.bytes().all(|c| c.is_ascii_digit())
        );
    }
    if let Some(rest) = name.strip_prefix("instance-s") {
        if let Some(sid) = rest.strip_suffix(".json") {
            return !sid.is_empty() && sid.bytes().all(|b| b.is_ascii_digit());
        }
        if let Some(mid) = rest.strip_suffix(".tmp") {
            if let Some((sid, pid)) = mid.split_once(".json.") {
                return !sid.is_empty()
                    && !pid.is_empty()
                    && sid.bytes().all(|b| b.is_ascii_digit())
                    && pid.bytes().all(|b| b.is_ascii_digit());
            }
        }
    }
    false
}

#[cfg(windows)]
fn is_known_mdview_cache_dir(name: &str) -> bool {
    matches!(
        name,
        "webview2-x86_64" | "webview2-aarch64" | "webview2-x86" | "webview2-x64" | "webview2-arm64"
    )
}

#[cfg(windows)]
fn clean_mdview_cache_dir(cache: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(cache).map_err(|e| e.to_string())?;
    let mut first_err: Option<String> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let is_known_dir = is_known_mdview_cache_dir(&name);
        let is_known_file = is_known_mdview_cache_file(&name);
        if is_known_dir && ordinary_directory(&p) {
            if let Err(e) = std::fs::remove_dir_all(&p) {
                first_err.get_or_insert_with(|| e.to_string());
            }
        } else if is_known_file {
            if let Err(e) = std::fs::remove_file(&p) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    first_err.get_or_insert_with(|| e.to_string());
                }
            }
        }
    }
    if let Some(err) = first_err {
        return Err(err);
    }
    // Remove directory only when empty (preserves any unrelated user files).
    let _ = std::fs::remove_dir(cache);
    Ok(())
}

#[cfg(windows)]
fn is_mdview_install_binary_name(file_name_lower: &str) -> bool {
    if file_name_lower == "mdview.exe" {
        return true;
    }
    if let Some(mid) = file_name_lower
        .strip_prefix("mdview.exe.")
        .and_then(|s| s.strip_suffix(".bak"))
    {
        return !mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

#[cfg(windows)]
fn find_other_mdview_pids(self_exe: &Path) -> Result<Vec<u32>, String> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let self_pid = std::process::id();
    let target_canon = self_exe
        .canonicalize()
        .unwrap_or_else(|_| self_exe.to_path_buf());
    let target_norm = target_canon
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&target_canon.to_string_lossy())
        .to_ascii_lowercase();
    let target_dir_norm = Path::new(&target_norm)
        .parent()
        .map(|p| p.to_string_lossy().to_string());

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE || snap.is_null() {
        return Err("CreateToolhelp32Snapshot 실패".to_owned());
    }
    let mut pids = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let has_first = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    if has_first {
        loop {
            let pid = entry.th32ProcessID;
            if pid != 0 && pid != self_pid {
                let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
                if !h.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) };
                    unsafe {
                        CloseHandle(h);
                    }
                    if ok != 0 && len > 0 {
                        let p = String::from_utf16_lossy(&buf[..len as usize]);
                        let norm = p.strip_prefix(r"\\?\").unwrap_or(&p).to_ascii_lowercase();
                        let same_dir_bak = target_dir_norm.as_deref().is_some_and(|dir| {
                            let np = Path::new(&norm);
                            np.parent().is_some_and(|par| par.to_string_lossy() == dir)
                                && np
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(is_mdview_install_binary_name)
                        });
                        if norm == target_norm || same_dir_bak {
                            pids.push(pid);
                        }
                    }
                }
            }
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }
    // Both Process32FirstW and Process32NextW return zero on enumeration errors.
    let status = unsafe { GetLastError() };
    unsafe { CloseHandle(snap) };
    if !has_first || status != ERROR_NO_MORE_FILES {
        return Err(format!("프로세스 목록을 읽을 수 없습니다 (오류 {status})."));
    }
    Ok(pids)
}

#[cfg(windows)]
fn close_pids_politely(pids: &[u32]) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        let targets = unsafe { &*(lparam as *const Vec<u32>) };
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if targets.contains(&pid) {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }

    let list = pids.to_vec();
    unsafe {
        EnumWindows(Some(enum_cb), (&list as *const Vec<u32>) as LPARAM);
    }
}

#[cfg(windows)]
fn absolute_env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(windows)]
fn ordinary_directory(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    })
}

#[cfg(windows)]
fn is_installed_exe(exe: &Path, install_dir: &Path) -> bool {
    if !ordinary_directory(install_dir) || !install_dir.parent().is_some_and(ordinary_directory) {
        return false;
    }
    let (Ok(exe), Ok(dir)) = (exe.canonicalize(), install_dir.canonicalize()) else {
        return false;
    };
    exe.as_os_str()
        .eq_ignore_ascii_case(dir.join("mdview.exe").as_os_str())
}

#[cfg(windows)]
fn is_registered_exe(exe: &Path) -> bool {
    let Ok(key) = UserKey::open(UNINSTALL_KEY, KEY_QUERY_VALUE) else {
        return false;
    };
    match key.string("UninstallString") {
        Ok(command) => registration_matches(exe, Some(&command), None),
        Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => {
            registration_matches(exe, None, key.string("InstallLocation").ok().as_deref())
        }
        Err(_) => false,
    }
}

#[cfg(windows)]
fn registration_matches(exe: &Path, command: Option<&str>, location: Option<&str>) -> bool {
    // Compare complete paths without resolving untrusted registry paths on disk.
    fn matches_path(value: &str, expected: &Path) -> bool {
        let Some(expected) = expected.to_str() else {
            return false;
        };
        let value = value.strip_prefix(r"\\?\").unwrap_or(value);
        let expected = expected.strip_prefix(r"\\?\").unwrap_or(expected);
        Path::new(value).is_absolute()
            && Path::new(&value.to_ascii_lowercase()) == Path::new(&expected.to_ascii_lowercase())
    }

    let program = command.and_then(|cmd| {
        let cmd = cmd.trim();
        if let Some(quoted) = cmd.strip_prefix('"') {
            let (path, args) = quoted.split_once('"')?;
            (args.is_empty() || args.starts_with(char::is_whitespace)).then_some(path)
        } else {
            cmd.split_whitespace().next()
        }
    });
    if command.is_some() {
        return program.is_some_and(|p| matches_path(p, exe));
    }
    location.is_some_and(|dir| {
        exe.parent()
            .is_some_and(|parent| matches_path(dir.trim().trim_matches('"'), parent))
    })
}

#[cfg(windows)]
fn record_registry_error(warnings: &mut Vec<String>, target: &str, status: WIN32_ERROR) {
    if !matches!(status, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        let error = std::io::Error::from_raw_os_error(status as i32);
        warnings.push(format!("등록 정보를 정리할 수 없습니다 ({target}): {error}"));
    }
}

#[cfg(windows)]
fn remove_registration(warnings: &mut Vec<String>) {
    fn delete_tree(subkey: &str, warnings: &mut Vec<String>) {
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, to_wide(subkey).as_ptr()) };
        record_registry_error(warnings, subkey, status);
    }

    fn delete_value(subkey: &str, name: &str, warnings: &mut Vec<String>) {
        let access = if name.is_empty() { KEY_QUERY_VALUE | KEY_SET_VALUE } else { KEY_SET_VALUE };
        let key = match UserKey::open(subkey, access) {
            Ok(key) => key,
            Err(status) => return record_registry_error(warnings, subkey, status),
        };
        // Leave another application's default and all other values intact.
        if name.is_empty() {
            match key.string("") {
                Ok(value) if value == PROG_ID => {}
                Ok(_) => return,
                Err(status) => return record_registry_error(warnings, subkey, status),
            }
        }
        let status = unsafe { RegDeleteValueW(key.0, to_wide(name).as_ptr()) };
        record_registry_error(warnings, subkey, status);
    }

    for subkey in [
        r"Software\Classes\mdview.Markdown",
        r"Software\Classes\Applications\mdview.exe",
        r"Software\mdview",
        UNINSTALL_KEY,
    ] {
        delete_tree(subkey, warnings);
    }

    for ext in [".md", ".markdown", ".mdown", ".mkd"] {
        delete_tree(
            &format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\mdview"),
            warnings,
        );
        let class = format!(r"Software\Classes\{ext}");
        delete_value(&format!(r"{class}\OpenWithProgids"), PROG_ID, warnings);
        delete_value(&class, "", warnings);
    }
    delete_value(r"Software\RegisteredApplications", "mdview", warnings);
}

#[cfg(windows)]
struct UserKey(HKEY);

#[cfg(windows)]
impl UserKey {
    fn open(subkey: &str, access: REG_SAM_FLAGS) -> Result<Self, WIN32_ERROR> {
        let mut key = std::ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                to_wide(subkey).as_ptr(),
                0,
                access,
                &mut key,
            )
        };
        if status == ERROR_SUCCESS { Ok(Self(key)) } else { Err(status) }
    }

    fn string(&self, name: &str) -> Result<String, WIN32_ERROR> {
        // Registry commands and paths are bounded by the Windows command-line limit.
        let mut buf = vec![0u16; 32768];
        let mut bytes = (buf.len() * size_of::<u16>()) as u32;
        let flags = if name.is_empty() {
            // Require a literal match for an extension's unnamed default.
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND
        } else {
            RRF_RT_REG_SZ
        };
        let status = unsafe {
            RegGetValueW(
                self.0,
                std::ptr::null(),
                to_wide(name).as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(status);
        }
        let text = buf.get(..bytes as usize / 2)
            .and_then(|s| s.strip_suffix(&[0]))
            .ok_or(ERROR_INVALID_DATA)?;
        if !bytes.is_multiple_of(2) || text.contains(&0) {
            return Err(ERROR_INVALID_DATA);
        }
        String::from_utf16(text).map_err(|_| ERROR_INVALID_DATA)
    }
}

#[cfg(windows)]
impl Drop for UserKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

#[cfg(windows)]
fn exe_file_identity(exe: &Path) -> (u64, u64) {
    use std::os::windows::fs::MetadataExt;

    let Ok(meta) = std::fs::metadata(exe) else {
        return (0, 0);
    };
    // Keep FILETIME precision for same-size reinstalls within a single second.
    (meta.last_write_time(), meta.len())
}

#[cfg(all(windows, test))]
fn cleanup_command(install_dir: &Path, exe: &Path) -> Option<std::process::Command> {
    cleanup_command_with_identity(install_dir, exe_file_identity(exe))
}

#[cfg(windows)]
fn cleanup_command_with_identity(
    install_dir: &Path,
    (orig_filetime, orig_size): (u64, u64),
) -> Option<std::process::Command> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    // Keep the path out of shell syntax. Serialize each pass with setup via
    // Local\mdview_setup_mutex (releasing before sleep), verify original mdview.exe
    // identity FIRST, and abort immediately before touching any .tmp/.bak if reinstalled.
    const CLEANUP: &str = r#"
$dir = $env:MDVIEW_RM_DIR
$origFileTime = [int64]$env:MDVIEW_RM_FILETIME
$origSize = [int64]$env:MDVIEW_RM_SIZE
$mtx = [System.Threading.Mutex]::new($false, 'Local\mdview_setup_mutex')
try {
    for ($attempt = 0; $attempt -le 10; $attempt++) {
        if ($attempt) { Start-Sleep -Milliseconds 500 }
        $held = $false
        $done = $false
        try {
            try { $held = $mtx.WaitOne(2000) } catch [System.Threading.AbandonedMutexException] { $held = $true }
            if (-not $held) { break }
            try {
                $parent = [IO.Path]::GetDirectoryName($dir)
                $attributes = [IO.File]::GetAttributes($dir) -bor [IO.File]::GetAttributes($parent)
                if ($attributes -band [IO.FileAttributes]::ReparsePoint) { $done = $true; break }
                $exePath = [IO.Path]::Combine($dir, 'mdview.exe')
                if ([IO.File]::Exists($exePath) -and ($origFileTime -gt 0 -or $origSize -gt 0)) {
                    $fi = [IO.FileInfo]::new($exePath)
                    $curFileTime = $fi.LastWriteTimeUtc.ToFileTimeUtc()
                    if (($origFileTime -gt 0 -and $curFileTime -ne $origFileTime) -or ($origSize -gt 0 -and $fi.Length -ne $origSize)) {
                        $done = $true
                        break
                    }
                }
                $names = @('mdview.exe', 'mdview.exe.tmp', 'mdview.exe.old')
                foreach ($extra in [IO.Directory]::GetFiles($dir, 'mdview.exe.*')) {
                    $leaf = [IO.Path]::GetFileName($extra)
                    if ($leaf -match '^mdview\.exe\.[0-9]+\.(tmp|bak)$') {
                        $names += $leaf
                    }
                }
                $stillLocked = $false
                foreach ($name in ($names | Select-Object -Unique)) {
                    $p = [IO.Path]::Combine($dir, $name)
                    if ([IO.File]::Exists($p)) {
                        try { [IO.File]::Delete($p) } catch { $stillLocked = $true }
                    }
                }
                if (-not $stillLocked) {
                    try { [IO.Directory]::Delete($dir, $false) } catch {}
                    $done = $true
                }
            } catch [IO.DirectoryNotFoundException] { $done = $true } catch {}
        } finally {
            if ($held) { try { $mtx.ReleaseMutex() } catch {} }
        }
        if ($done) { break }
    }
} finally {
    $mtx.Dispose()
}
"#;
    let system = absolute_env_dir("SystemRoot")?.join("System32");
    let mut command =
        std::process::Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    command
        .current_dir(system)
        .env("MDVIEW_RM_DIR", install_dir)
        .env("MDVIEW_RM_FILETIME", orig_filetime.to_string())
        .env("MDVIEW_RM_SIZE", orig_size.to_string())
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            CLEANUP,
        ])
        .creation_flags(CREATE_NO_WINDOW);
    Some(command)
}

#[cfg(windows)]
fn message(title: &str, text: &str, flags: MESSAGEBOX_STYLE) -> i32 {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            to_wide(text).as_ptr(),
            to_wide(title).as_ptr(),
            flags,
        )
    }
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(not(windows))]
pub fn run(_quiet: bool) {}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    #[test]
    fn registration_requires_an_exact_program_or_parent_path() {
        let exe = Path::new(r"C:\User Name\mdview\mdview.exe");
        let matches = |cmd, dir| registration_matches(exe, cmd, dir);
        assert!(matches(
            Some(r#""c:\User Name\mdview\MDVIEW.EXE" --uninstall"#),
            None
        ));
        assert!(matches(None, Some(r"C:\User Name\mdview\")));
        for conflicting in [r#""C:\other.exe" --uninstall"#, r#""unterminated"#, ""] {
            assert!(!matches(Some(conflicting), Some(r"C:\User Name\mdview\")));
        }
        assert!(!matches(None, None));
        assert!(!matches(
            Some(r#""C:\other.exe" "C:\User Name\mdview\mdview.exe""#),
            None
        ));
        assert!(!matches(
            Some(r#""C:\User Name\mdview\mdview.exe.bak""#),
            Some(r"C:\User Name\mdview-old")
        ));
    }

    #[test]
    fn registry_cleanup_warns_only_about_unexpected_errors() {
        use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

        let mut warnings = Vec::new();
        for status in [ERROR_SUCCESS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND] {
            record_registry_error(&mut warnings, "mdview", status);
        }
        assert!(warnings.is_empty());
        record_registry_error(&mut warnings, "mdview", ERROR_ACCESS_DENIED);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("mdview"));
    }

    fn test_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mdview-{}-{label} %TEMP% ! [test] & '",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn cleanup_retries_locked_exe_and_removes_empty_directory() {
        let dir = test_dir("lock");
        let exe = dir.join("mdview.exe");
        let tmp = dir.join("mdview.exe.tmp");
        fs::write(&exe, b"test").unwrap();
        fs::write(&tmp, b"test").unwrap();
        assert!(is_installed_exe(&exe, &dir));
        assert!(!is_installed_exe(&std::env::current_exe().unwrap(), &dir));

        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&exe)
            .unwrap();
        let mut child = cleanup_command(&dir, &exe).unwrap().spawn().unwrap();
        // Wait for the first pass to encounter the lock, then let a retry succeed.
        for _ in 0..100 {
            if !tmp.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let first_pass = !tmp.exists() && exe.exists();
        drop(lock);
        assert!(child.wait().unwrap().success());
        assert!(first_pass);
        assert!(!dir.exists());
    }

    #[test]
    fn cleanup_preserves_unexpected_files_and_directories() {
        let dir = test_dir("mixed");
        let unrelated = dir.join("notes.md");
        let nested = dir.join("documents");
        fs::create_dir(&nested).unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        fs::write(nested.join("mdview.exe"), b"keep").unwrap();
        let old = dir.join("mdview.exe.old");
        fs::write(&old, b"test").unwrap();
        let _ = cleanup_command(&dir, &dir.join("mdview.exe"))
            .unwrap()
            .status()
            .unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep");
        assert_eq!(fs::read(nested.join("mdview.exe")).unwrap(), b"keep");
        fs::remove_file(unrelated).unwrap();
        fs::remove_file(nested.join("mdview.exe")).unwrap();
        fs::remove_dir(nested).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn cache_and_binary_matchers_are_strict() {
        for arch in ["x86_64", "aarch64", "x64", "arm64"] {
            assert!(is_known_mdview_cache_dir(&format!("webview2-{arch}")));
        }
        assert!(!is_known_mdview_cache_dir("webview2-x64-backup"));
        assert!(!is_known_mdview_cache_dir("webview2"));
        assert!(is_known_mdview_cache_file("config.json"));
        assert!(is_known_mdview_cache_file("config.json.corrupt"));
        assert!(is_known_mdview_cache_file("config.json.corrupt.1234"));
        assert!(is_known_mdview_cache_file("config.1234.1.tmp"));
        assert!(is_known_mdview_cache_file("instance.1234.1.tmp"));
        for other in [
            "instance.1.tmp",
            "instance..2.tmp",
            "instance.1..tmp",
            "instance.1.2.3.tmp",
            "instance.1.notes.tmp",
            "instance.1.2.tmp.bak",
        ] {
            assert!(!is_known_mdview_cache_file(other), "{other}");
        }
        assert!(is_known_mdview_cache_file("instance-s1.json"));
        assert!(is_known_mdview_cache_file("instance-s1.json.999.tmp"));
        assert!(!is_known_mdview_cache_file("instance-notes.json"));
        assert!(!is_known_mdview_cache_file("config.backup.tmp"));
        assert!(is_mdview_install_binary_name("mdview.exe"));
        assert!(is_mdview_install_binary_name("mdview.exe.4242.bak"));
        assert!(!is_mdview_install_binary_name("mdview.exe.bak"));
        assert!(!is_mdview_install_binary_name("other.exe"));
    }
}
