use serde::Serialize;
#[cfg(windows)]
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    PROCESS_MEMORY_COUNTERS_EX2,
};

#[derive(Debug, Clone, Serialize)]
pub struct MemReport {
    pub label: String,
    pub tooltip: String,
}

#[cfg(windows)]
enum PrivateMemory {
    WorkingSet(usize),
    Commit(usize),
}

#[cfg(windows)]
fn query_private_memory(
    mut query: impl FnMut(*mut PROCESS_MEMORY_COUNTERS, u32) -> bool,
) -> Option<PrivateMemory> {
    let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    if query((&raw mut ex2).cast(), ex2.cb) {
        return Some(if ex2.PrivateWorkingSetSize > 0 {
            PrivateMemory::WorkingSet(ex2.PrivateWorkingSetSize)
        } else {
            PrivateMemory::Commit(ex2.PrivateUsage)
        });
    }

    // Older Windows versions may reject the larger EX2 buffer.
    let mut ex = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    query((&raw mut ex).cast(), ex.cb).then_some(PrivateMemory::Commit(ex.PrivateUsage))
}

#[cfg(windows)]
pub fn measure_app_memory(webview_browser_pid: Option<u32>) -> MemReport {
    use std::collections::{HashMap, HashSet};
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let self_pid = unsafe { GetCurrentProcessId() };
    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut wv_pids = HashSet::new();

    let snap_failed;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut entry: PROCESSENTRY32W = zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    let pid = entry.th32ProcessID;
                    // BrowserProcessId can outlive its process and be reused.
                    if pid != 0 && name.eq_ignore_ascii_case("msedgewebview2.exe") {
                        if Some(pid) == webview_browser_pid {
                            wv_pids.insert(pid);
                        }
                        children_map
                            .entry(entry.th32ParentProcessID)
                            .or_default()
                            .push(pid);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        snap_failed = GetLastError() != ERROR_NO_MORE_FILES;
                        break;
                    }
                }
            } else {
                snap_failed = GetLastError() != ERROR_NO_MORE_FILES;
            }
            CloseHandle(snap);
        } else {
            snap_failed = true;
        }
    }

    // Include direct descendants even before BrowserProcessId is available.
    let mut pending = vec![self_pid];
    pending.extend(wv_pids.iter().copied());
    while let Some(pid) = pending.pop() {
        if let Some(kids) = children_map.get(&pid) {
            for &kid in kids {
                if wv_pids.insert(kid) {
                    pending.push(kid);
                }
            }
        }
    }

    let mut used_commit = false;
    let mut failed_samples: usize = 0;
    let mut read_private_bytes = |pid: u32| -> u64 {
        let sample = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                failed_samples += 1;
                return 0;
            }
            let sample = query_private_memory(|counters, size| {
                K32GetProcessMemoryInfo(h, counters, size) != 0
            });
            CloseHandle(h);
            sample
        };
        match sample {
            Some(PrivateMemory::WorkingSet(bytes)) => bytes as u64,
            Some(PrivateMemory::Commit(bytes)) => {
                used_commit = true;
                bytes as u64
            }
            None => {
                failed_samples += 1;
                0
            }
        }
    };

    let host_bytes = read_private_bytes(self_pid);
    let wv_bytes: u64 = wv_pids.iter().copied().map(read_private_bytes).sum();
    let total_bytes = host_bytes + wv_bytes;

    let host_mb = host_bytes as f64 / (1024.0 * 1024.0);
    let wv_mb = wv_bytes as f64 / (1024.0 * 1024.0);
    let total_mb = total_bytes as f64 / (1024.0 * 1024.0);

    let label = if total_mb >= 100.0 {
        format!("RAM {:.0} MB", total_mb)
    } else {
        format!("RAM {:.1} MB", total_mb)
    };

    let basis = if used_commit {
        "Private WS 대신 PrivateUsage(커밋)를 사용한 값 포함"
    } else {
        "작업 관리자 Private WS 기준"
    };
    let partial_note = if snap_failed {
        "\nWebView2 프로세스 목록을 모두 확인하지 못했습니다.".to_owned()
    } else if failed_samples > 0 {
        format!("\n일부 프로세스({failed_samples}개) 메모리 조회 불가")
    } else {
        String::new()
    };
    let tooltip = format!(
        "메모리 ({basis})\n본체(mdview.exe): {:.1} MB\nWebView2 ({}개): {:.1} MB\n합계: {:.1} MB{partial_note}\nWebView2 프로세스는 여러 창에서 공유될 수 있음",
        host_mb,
        wv_pids.len(),
        wv_mb,
        total_mb
    );

    MemReport { label, tooltip }
}

#[cfg(not(windows))]
pub fn measure_app_memory(_webview_browser_pid: Option<u32>) -> MemReport {
    MemReport {
        label: "RAM --".to_owned(),
        tooltip: String::new(),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn older_windows_retries_with_ex_and_reports_commit() {
        let mut calls = 0;
        let sample = query_private_memory(|ptr, size| {
            calls += 1;
            if calls == 1 {
                assert_eq!(size as usize, size_of::<PROCESS_MEMORY_COUNTERS_EX2>());
                return false;
            }
            assert_eq!(size as usize, size_of::<PROCESS_MEMORY_COUNTERS_EX>());
            let ex = unsafe { &mut *ptr.cast::<PROCESS_MEMORY_COUNTERS_EX>() };
            assert_eq!(ex.cb, size);
            ex.PrivateUsage = 1234;
            true
        });
        assert_eq!(calls, 2);
        assert!(matches!(sample, Some(PrivateMemory::Commit(1234))));
    }

    #[test]
    fn ex2_prefers_working_set_over_commit() {
        let sample = query_private_memory(|ptr, size| {
            assert_eq!(size as usize, size_of::<PROCESS_MEMORY_COUNTERS_EX2>());
            let ex2 = unsafe { &mut *ptr.cast::<PROCESS_MEMORY_COUNTERS_EX2>() };
            ex2.PrivateWorkingSetSize = 123;
            ex2.PrivateUsage = 456;
            true
        });
        assert!(matches!(sample, Some(PrivateMemory::WorkingSet(123))));
    }

    #[test]
    fn host_pid_is_not_a_webview_browser() {
        let report = measure_app_memory(Some(std::process::id()));
        assert!(report.tooltip.contains("WebView2 (0개)"));
        assert!(report.tooltip.contains("공유"));
    }
}
