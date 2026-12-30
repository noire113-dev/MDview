#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use windows::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, HINSTANCE, HWND,
    LPARAM, LRESULT, RECT, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY,
    GetStockObject, HBRUSH, HDC, HFONT, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, SetBkMode,
    SetTextColor, TRANSPARENT, WHITE_BRUSH,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, IsWow64Process2, ReleaseMutex, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED,
    SHCNF_IDLIST, SHChangeNotify, ShellExecuteW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW,
    CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_STYLE,
    GWLP_USERDATA, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowLongW,
    HMENU, IDC_ARROW, IDCANCEL, IDOK, IDYES, IsDialogMessageW, IsWindow, LoadCursorW, LoadIconW,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MSG, MessageBoxW,
    PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_NOZORDER, SendMessageW, SetWindowLongPtrW, SetWindowLongW, SetWindowPos, ShowWindow,
    TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_ENABLE, WM_SETFONT, WNDCLASSW, WS_CAPTION,
    WS_CHILD, WS_DISABLED, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{Error, HSTRING, Interface, Owned, PCWSTR, w};

const PAYLOAD_ARM64_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mdview-arm64.exe.gz"));
const PAYLOAD_X64_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mdview-x64.exe.gz"));

const ID_CHK_ASSOC: usize = 101;
const ID_CHK_STARTMENU: usize = 102;
const ID_BTN_INSTALL: usize = IDOK.0 as usize;
const ID_BTN_CANCEL: usize = IDCANCEL.0 as usize;
const BST_CHECKED: usize = 1;
// WinUser.h static control styles. 0x4000 is SS_ENDELLIPSIS.
const SS_PATHELLIPSIS: WINDOW_STYLE = WINDOW_STYLE(0x00008000);
const SS_NOPREFIX: WINDOW_STYLE = WINDOW_STYLE(0x00000080);
const CLIENT_WIDTH: i32 = 500;
const CLIENT_HEIGHT: i32 = 284;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetArch {
    Arm64,
    X64,
}

impl TargetArch {
    fn label(self) -> &'static str {
        match self {
            TargetArch::Arm64 => "Windows ARM64 (네이티브 ARM64 설치)",
            TargetArch::X64 => "Windows x64 (네이티브 x64 설치)",
        }
    }

    fn payload_gz(self) -> &'static [u8] {
        match self {
            TargetArch::Arm64 => PAYLOAD_ARM64_GZ,
            TargetArch::X64 => PAYLOAD_X64_GZ,
        }
    }
}

struct InstallConfig {
    arch: TargetArch,
    install_dir: PathBuf,
    register_assoc: bool,
    create_shortcut: bool,
}

struct UiState {
    arch: TargetArch,
    install_dir: PathBuf,
    title: HWND,
    subtitle: HWND,
    path: HWND,
    chk_assoc: HWND,
    chk_shortcut: HWND,
    btn_install: HWND,
    btn_cancel: HWND,
    fonts: Cell<(Owned<HFONT>, Owned<HFONT>)>,
    installing: Cell<bool>,
}

static DETECTED_ARCH: OnceLock<TargetArch> = OnceLock::new();

fn detect_native_arch() -> TargetArch {
    *DETECTED_ARCH.get_or_init(|| unsafe {
        let mut proc_machine = IMAGE_FILE_MACHINE(0);
        let mut native_machine = IMAGE_FILE_MACHINE(0);
        let native_arm64 = IsWow64Process2(
            GetCurrentProcess(),
            &mut proc_machine,
            Some(&mut native_machine),
        )
        .is_ok()
            && native_machine == IMAGE_FILE_MACHINE_ARM64;
        if native_arm64 || cfg!(target_arch = "aarch64") {
            TargetArch::Arm64
        } else {
            TargetArch::X64
        }
    })
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::core::{GUID, HRESULT, PWSTR};
    // The Result wrapper discards the out-pointer on failure, but the shell
    // requires the caller to free any returned allocation even on failure.
    windows::core::link!("shell32.dll" "system" fn SHGetKnownFolderPath(
        id: *const GUID, flags: u32, token: HANDLE, path: *mut PWSTR
    ) -> HRESULT);
    let mut ptr = PWSTR::null();
    let hr =
        unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT.0 as u32, HANDLE::default(), &mut ptr) };
    if ptr.is_null() {
        return None;
    }
    let path = hr
        .is_ok()
        .then(|| unsafe { PathBuf::from(OsString::from_wide(ptr.as_wide())) });
    unsafe { CoTaskMemFree(Some(ptr.as_ptr().cast())) };
    path.filter(|path| path.is_absolute())
}

#[test]
fn known_folder_returns_only_valid_absolute_paths() {
    assert!(known_folder(&FOLDERID_LocalAppData).is_some_and(|path| path.is_absolute()));
    assert!(known_folder(&windows::core::GUID::from_u128(0)).is_none());
}

fn default_install_dir() -> Result<PathBuf, String> {
    let base = known_folder(&FOLDERID_LocalAppData)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "사용자의 로컬 앱 데이터 폴더(LOCALAPPDATA)를 찾을 수 없습니다.".to_owned())?;
    Ok(base.join("Programs").join("mdview"))
}

fn main() -> ExitCode {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let silent = std::env::args_os().skip(1).any(|arg| {
        arg.eq_ignore_ascii_case(OsStr::new("--silent"))
            || arg.eq_ignore_ascii_case(OsStr::new("/S"))
    });
    let result = default_install_dir().and_then(|install_dir| {
        let arch = detect_native_arch();
        if silent {
            perform_install(&InstallConfig {
                arch,
                install_dir,
                register_assoc: true,
                create_shortcut: true,
            })
        } else {
            run_gui(arch, install_dir).map_err(|e| format!("설치 창 오류: {e}"))
        }
    });
    if let Err(err) = result {
        if silent {
            eprintln!("Install failed: {err}");
        } else {
            show_error(None, &err);
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn show_error(owner: Option<HWND>, text: &str) {
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            w!("mdview 설치 오류"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn run_gui(arch: TargetArch, install_dir: PathBuf) -> windows::core::Result<()> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex_style = WINDOW_EX_STYLE(0);
        let dpi = GetDpiForSystem().max(96);
        let mut rect = RECT {
            right: scale(CLIENT_WIDTH, dpi),
            bottom: scale(CLIENT_HEIGHT, dpi),
            ..Default::default()
        };
        AdjustWindowRectExForDpi(&mut rect, style, false, ex_style, dpi)?;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        let class_name = w!("MdviewSetupWindowClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            // MAKEINTRESOURCEW(1), the default icon ID used by winresource.
            hIcon: LoadIconW(Some(hinstance), PCWSTR(std::ptr::without_provenance(1)))
                .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }

        // Keep the window hidden until the controls and their initial layout are ready.
        let result = CreateWindowExW(
            ex_style,
            class_name,
            w!("mdview 설치"),
            style,
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        )
        .and_then(|hwnd| {
            let state = UiState::new(hwnd, hinstance, arch, install_dir).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            // The window only borrows state. Destroy it before dropping the fonts, even on error.
            let result = state.run(hwnd);
            if IsWindow(Some(hwnd)).as_bool() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
            result
        });
        result.and(UnregisterClassW(class_name, Some(hinstance)))
    }
}

impl UiState {
    fn new(
        hwnd: HWND,
        hinstance: HINSTANCE,
        arch: TargetArch,
        install_dir: PathBuf,
    ) -> windows::core::Result<Self> {
        let create = |class: PCWSTR, text: &str, style: WINDOW_STYLE, id: usize| unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(id as *mut _)),
                Some(hinstance),
                None,
            )
        };
        let title = create(w!("STATIC"), "mdview 설치", WINDOW_STYLE(0), 0)?;
        let subtitle = create(
            w!("STATIC"),
            &format!("감지된 환경: {}", arch.label()),
            WINDOW_STYLE(0),
            0,
        )?;
        let path = create(
            w!("STATIC"),
            &format!("설치 경로: {}", install_dir.display()),
            SS_PATHELLIPSIS | SS_NOPREFIX,
            0,
        )?;
        let check_style = WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
        let chk_assoc = create(
            w!("BUTTON"),
            ".md / .markdown 확장자 연동 및 우클릭 'mdview로 열기' 등록",
            check_style,
            ID_CHK_ASSOC,
        )?;
        let chk_shortcut = create(
            w!("BUTTON"),
            "시작 메뉴 바로가기 생성",
            check_style,
            ID_CHK_STARTMENU,
        )?;
        for checkbox in [chk_assoc, chk_shortcut] {
            unsafe {
                SendMessageW(checkbox, BM_SETCHECK, Some(WPARAM(BST_CHECKED)), None);
            }
        }
        let btn_install = create(
            w!("BUTTON"),
            "설치",
            WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            ID_BTN_INSTALL,
        )?;
        let btn_cancel = create(
            w!("BUTTON"),
            "취소",
            WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            ID_BTN_CANCEL,
        )?;
        Ok(Self {
            arch,
            install_dir,
            title,
            subtitle,
            path,
            chk_assoc,
            chk_shortcut,
            btn_install,
            btn_cancel,
            fonts: Cell::default(),
            installing: Cell::new(false),
        })
    }

    fn run(&self, hwnd: HWND) -> windows::core::Result<()> {
        unsafe {
            let win_dpi = GetDpiForWindow(hwnd).max(96);
            let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: scale(CLIENT_WIDTH, win_dpi),
                bottom: scale(CLIENT_HEIGHT, win_dpi),
            };
            if AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE(0), win_dpi).is_ok()
            {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
                let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
                let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            self.layout(hwnd, win_dpi)?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, std::ptr::from_ref(self) as isize);
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let mut msg = MSG::default();
            loop {
                let ret = GetMessageW(&mut msg, None, 0, 0);
                if ret.0 > 0 {
                    if !IsDialogMessageW(hwnd, &msg).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                } else if ret.0 == 0 {
                    return Ok(());
                } else {
                    return Err(Error::from_thread());
                }
            }
        }
    }

    fn layout(&self, hwnd: HWND, dpi: u32) -> windows::core::Result<()> {
        let s = |v| scale(v, dpi);
        let mut client = RECT::default();
        unsafe {
            GetClientRect(hwnd, &mut client)?;
        }
        let margin = s(24);
        let row_width = client.right - 2 * margin;
        let button_width = s(96);
        let button_height = s(34);
        let button_y = client.bottom - margin - button_height;
        let cancel_x = client.right - margin - button_width;
        let install_x = cancel_x - s(10) - button_width;
        let controls = [
            (self.title, margin, margin, row_width, s(34)),
            (self.subtitle, margin, s(64), row_width, s(24)),
            (self.path, margin, s(92), row_width, s(24)),
            (self.chk_assoc, margin, s(134), row_width, s(26)),
            (self.chk_shortcut, margin, s(168), row_width, s(26)),
            (
                self.btn_install,
                install_x,
                button_y,
                button_width,
                button_height,
            ),
            (
                self.btn_cancel,
                cancel_x,
                button_y,
                button_width,
                button_height,
            ),
        ];
        let font_title = create_font(s(22), 700)?;
        let font_body = create_font(s(14), 400)?;
        for (control, x, y, width, height) in controls {
            unsafe {
                SetWindowPos(
                    control,
                    None,
                    x,
                    y,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
        }
        for (control, ..) in controls {
            let font = if control == self.title {
                *font_title
            } else {
                *font_body
            };
            unsafe {
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
        // Drop the old fonts only after every control has switched to the new ones.
        self.fonts.set((font_title, font_body));
        Ok(())
    }

    fn set_installing(&self, installing: bool) {
        self.installing.set(installing);
        // EnableWindow is gated by Win32_UI_Input_KeyboardAndMouse. Update the
        // disabled style and notify the button using WindowsAndMessaging.
        unsafe {
            let style = GetWindowLongW(self.btn_install, GWL_STYLE) as u32;
            let style = if installing {
                style | WS_DISABLED.0
            } else {
                style & !WS_DISABLED.0
            };
            SetWindowLongW(self.btn_install, GWL_STYLE, style as i32);
            SendMessageW(
                self.btn_install,
                WM_ENABLE,
                Some(WPARAM(!installing as usize)),
                None,
            );
            let _ = RedrawWindow(
                Some(self.btn_install),
                None,
                None,
                RDW_INVALIDATE | RDW_UPDATENOW,
            );
        }
    }

    fn install(&self, hwnd: HWND) {
        let checked = |control| unsafe {
            SendMessageW(control, BM_GETCHECK, None, None).0 as usize == BST_CHECKED
        };
        let cfg = InstallConfig {
            arch: self.arch,
            install_dir: self.install_dir.clone(),
            register_assoc: checked(self.chk_assoc),
            create_shortcut: checked(self.chk_shortcut),
        };

        self.set_installing(true);
        match perform_install(&cfg) {
            Ok(()) => {
                show_completion(hwnd, &cfg);
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            Err(err) => {
                show_error(
                    Some(hwnd),
                    &format!(
                        "설치 중 오류가 발생했습니다.\n\n{err}\n\nmdview 창이 열려 있으면 모두 닫고 다시 시도하세요."
                    ),
                );
                self.set_installing(false);
            }
        }
    }
}

fn create_font(height: i32, weight: i32) -> windows::core::Result<Owned<HFONT>> {
    unsafe {
        let font = CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            FONT_CHARSET(1),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5),
            0,
            w!("Segoe UI"),
        );
        if font.is_invalid() {
            return Err(Error::from_thread());
        }
        Ok(Owned::new(font))
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // UiState lives on the UI thread until the window has been destroyed.
    let state = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const UiState).as_ref() };
    match msg {
        WM_DPICHANGED if lparam.0 != 0 => unsafe {
            let suggested = *(lparam.0 as *const RECT);
            let dpi = (wparam.0 & 0xffff) as u32;
            let result = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .and_then(|()| {
                if let Some(state) = state {
                    state.layout(hwnd, dpi)?;
                }
                Ok(())
            });
            if let Err(err) = result {
                show_error(Some(hwnd), &format!("설치 창 크기 조정 실패: {err}"));
            }
            LRESULT(0)
        },
        WM_CTLCOLORSTATIC => unsafe {
            let hdc = HDC(wparam.0 as *mut _);
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00241F1B));
            LRESULT(GetStockObject(WHITE_BRUSH).0 as isize)
        },
        WM_CLOSE | WM_COMMAND if state.is_some_and(|st| st.installing.get()) => LRESULT(0),
        WM_COMMAND => {
            match wparam.0 & 0xffff {
                ID_BTN_CANCEL => unsafe {
                    let _ = DestroyWindow(hwnd);
                },
                ID_BTN_INSTALL => {
                    if let Some(state) = state {
                        state.install(hwnd);
                    }
                }
                _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
            LRESULT(0)
        }
        WM_DESTROY => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_completion(hwnd: HWND, cfg: &InstallConfig) {
    let title = w!("mdview 설치 완료");
    let mut text = format!("설치 완료! ({})\n\n", cfg.arch.label());
    if cfg.register_assoc {
        match read_md_default() {
            Some(other) if !other.eq_ignore_ascii_case("mdview.Markdown") => {
                text.push_str(&format!(
                    "현재 .md 파일의 기본 앱은 {other}입니다.\nWindows 기본 앱 설정을 열어 mdview를 기본 앱으로 지정하시겠습니까?\n(파일을 마우스 오른쪽 단추로 클릭하면 'mdview로 열기'를 바로 사용할 수 있습니다.)"
                ));
                let answer = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(text),
                        title,
                        MB_YESNO | MB_ICONQUESTION,
                    )
                };
                if answer == IDYES {
                    open_default_apps_settings();
                }
                return;
            }
            Some(_) => text.push_str(
                "이제 .md 파일을 두 번 클릭하면 mdview에서 열립니다. 파일을 마우스 오른쪽 단추로 클릭한 후 'mdview로 열기'를 선택해도 됩니다.\n",
            ),
            None => text.push_str("Markdown 파일을 마우스 오른쪽 단추로 클릭한 후 'mdview로 열기'를 선택하세요.\n"),
        }
    }
    text.push_str("Windows 설정 → 설치된 앱에서 언제든지 mdview를 제거할 수 있습니다.");
    unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from(text),
            title,
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

struct InstallMutexGuard(HANDLE);

impl Drop for InstallMutexGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn install_mutex() -> Result<InstallMutexGuard, String> {
    unsafe {
        // Acquire real Win32 mutex ownership matching uninstall.rs cleanup so setup and
        // deferred uninstall cleanup serialize cleanly without false ERROR_ALREADY_EXISTS.
        let handle = CreateMutexW(None, false, w!("Local\\mdview_setup_mutex"))
            .map_err(|e| format!("설치 잠금 생성 실패: {e}"))?;
        let wait = WaitForSingleObject(handle, 3000);
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Ok(InstallMutexGuard(handle))
        } else {
            let _ = CloseHandle(handle);
            Err("다른 mdview 설치 또는 제거 작업이 진행 중입니다. 완료되면 다시 시도하세요.".to_owned())
        }
    }
}

fn place_binary(target: &Path, payload_gz: &[u8]) -> Result<(u32, Option<PathBuf>), String> {
    let pid = std::process::id();
    let tmp = target.with_file_name(format!("mdview.exe.{pid}.tmp"));
    let backup = target.with_file_name(format!("mdview.exe.{pid}.bak"));
    // A PID may be reused after an interrupted install. Preserve any existing backup.
    if backup
        .try_exists()
        .map_err(|e| format!("백업 파일 확인 실패: {e}"))?
    {
        return Err(format!("백업 파일이 이미 있습니다: {}", backup.display()));
    }
    let mut file = fs::File::create_new(&tmp).map_err(|e| format!("임시 파일 생성 실패: {e}"))?;
    let result = (|| {
        let mut decoder = GzDecoder::new(payload_gz);
        let size = io::copy(&mut decoder, &mut file)
            .map_err(|e| format!("설치 파일 압축 해제 실패: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("임시 파일 쓰기 실패: {e}"))?;
        drop(file);

        let retained_backup = replace_binary(&tmp, target, &backup)?;
        Ok(((size / 1024) as u32, retained_backup))
    })();
    result.map_err(|err| match fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            format!("{err}\n임시 파일 삭제 실패 ({}): {e}", tmp.display())
        }
        _ => err,
    })
}

fn replace_binary(tmp: &Path, target: &Path, backup: &Path) -> Result<Option<PathBuf>, String> {
    let place = || fs::rename(tmp, target).map_err(|e| format!("mdview.exe 배치 실패: {e}"));
    match fs::symlink_metadata(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            place()?;
            return Ok(None);
        }
        Err(e) => return Err(format!("기존 mdview.exe 확인 실패: {e}")),
        Ok(metadata) if !metadata.is_file() => {
            return Err(format!(
                "설치 대상이 일반 파일이 아닙니다: {}",
                target.display()
            ));
        }
        Ok(_) => {}
    }

    fs::rename(target, backup).map_err(|e| format!("기존 mdview.exe 백업 실패: {e}"))?;
    if let Err(err) = place() {
        if let Err(restore) = fs::rename(backup, target) {
            return Err(format!(
                "{err}\n이전 버전 복원 실패: {restore}\n백업: {}",
                backup.display()
            ));
        }
        return Err(err);
    }
    Ok(Some(backup.to_path_buf()))
}

fn has_reparse_dir(dir: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    let check = |p: &Path| {
        fs::symlink_metadata(p)
            .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            .unwrap_or(false)
    };
    check(dir) || dir.parent().is_some_and(check)
}

fn delete_reg_value_if_present(subkey: &str, name: &str) {
    let sub_h = HSTRING::from(subkey);
    let name_h = HSTRING::from(name);
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_h.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, PCWSTR(name_h.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

fn rollback_fresh_registration(register_assoc: bool) {
    unsafe {
        let _ = RegDeleteTreeW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\mdview"),
        );
    }
    if !register_assoc {
        return;
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\Classes\mdview.Markdown"));
        let _ = RegDeleteTreeW(
            HKEY_CURRENT_USER,
            w!(r"Software\Classes\Applications\mdview.exe"),
        );
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\mdview"));
    }
    delete_reg_value_if_present(r"Software\RegisteredApplications", "mdview");
    for ext in [".md", ".markdown", ".mdown", ".mkd"] {
        let ext_key = format!(r"Software\Classes\{ext}");
        if reg_get_sz(HKEY_CURRENT_USER, &ext_key, "")
            .ok()
            .flatten()
            .as_deref()
            == Some("mdview.Markdown")
        {
            delete_reg_value_if_present(&ext_key, "");
        }
        delete_reg_value_if_present(&format!(r"{ext_key}\OpenWithProgids"), "mdview.Markdown");
        let ctx_key = HSTRING::from(format!(
            r"Software\Classes\SystemFileAssociations\{ext}\shell\mdview"
        ));
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(ctx_key.as_ptr()));
        }
    }
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

fn cleanup_stale_install_artifacts(install_dir: &Path) {
    let Ok(entries) = fs::read_dir(install_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let is_stale = name
            .strip_prefix("mdview.exe.")
            .and_then(|s| s.strip_suffix(".bak").or_else(|| s.strip_suffix(".tmp")))
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        if is_stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn perform_install(cfg: &InstallConfig) -> Result<(), String> {
    let _mutex = install_mutex()?;
    // Reject junction/symlink parent BEFORE create_dir_all, then re-verify after.
    if has_reparse_dir(&cfg.install_dir) {
        return Err(format!(
            "심볼릭 링크 또는 정션 폴더에는 설치할 수 없습니다: {}",
            cfg.install_dir.display()
        ));
    }
    fs::create_dir_all(&cfg.install_dir).map_err(|e| format!("설치 폴더 생성 실패: {e}"))?;
    if has_reparse_dir(&cfg.install_dir) {
        return Err(format!(
            "심볼릭 링크 또는 정션 폴더에는 설치할 수 없습니다: {}",
            cfg.install_dir.display()
        ));
    }

    let target_exe = cfg.install_dir.join("mdview.exe");
    let was_fresh = !target_exe.exists();
    let (size_kb, retained_backup) = place_binary(&target_exe, cfg.arch.payload_gz())?;
    let exe_str = target_exe.display().to_string();
    let mut created_shortcut_path: Option<PathBuf> = None;

    let setup_result = (|| -> Result<(), String> {
        if cfg.register_assoc {
            register_file_associations(&exe_str)?;
            unsafe {
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }
        }
        if cfg.create_shortcut {
            created_shortcut_path = create_start_menu_shortcut(&target_exe)?;
        }
        register_uninstall(&exe_str, &cfg.install_dir.display().to_string(), size_kb)?;
        Ok(())
    })();

    if let Err(err) = setup_result {
        if let Some(lnk) = created_shortcut_path {
            let _ = fs::remove_file(lnk);
        }
        if let Some(backup) = retained_backup {
            let _ = fs::remove_file(&target_exe);
            if let Err(restore) = fs::rename(&backup, &target_exe) {
                return Err(format!(
                    "{err}\n이전 버전을 복원할 수 없습니다: {restore}\n백업 파일: {}",
                    backup.display()
                ));
            }
        } else if was_fresh {
            let _ = fs::remove_file(&target_exe);
            rollback_fresh_registration(cfg.register_assoc);
        }
        return Err(err);
    }

    // Best-effort cleanup of current and any previously locked upgrade .bak/.tmp files.
    if let Some(backup) = retained_backup {
        let _ = fs::remove_file(&backup);
    }
    cleanup_stale_install_artifacts(&cfg.install_dir);
    Ok(())
}

fn register_uninstall(exe: &str, dir: &str, size_kb: u32) -> Result<(), String> {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\mdview";
    reg_set_sz(key, "DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    reg_set_sz(key, "Publisher", "mdview")?;
    reg_set_sz(key, "DisplayIcon", &format!("{exe},0"))?;
    reg_set_sz(key, "InstallLocation", dir)?;
    reg_set_sz(key, "UninstallString", &format!("\"{exe}\" --uninstall"))?;
    reg_set_sz(
        key,
        "QuietUninstallString",
        &format!("\"{exe}\" --uninstall --quiet"),
    )?;
    reg_set_dword(key, "EstimatedSize", size_kb)?;
    reg_set_dword(key, "NoModify", 1)?;
    reg_set_dword(key, "NoRepair", 1)?;
    reg_set_sz(key, "DisplayName", "mdview (Markdown Viewer)")
}

fn register_file_associations(exe: &str) -> Result<(), String> {
    let icon = format!("{exe},0");
    let open_cmd = format!("\"{exe}\" \"%1\"");

    // ProgId
    reg_set_sz(r"Software\Classes\mdview.Markdown", "", "Markdown Document")?;
    reg_set_sz(r"Software\Classes\mdview.Markdown\DefaultIcon", "", &icon)?;
    reg_set_sz(
        r"Software\Classes\mdview.Markdown\shell\open\command",
        "",
        &open_cmd,
    )?;

    // Applications\mdview.exe
    reg_set_sz(
        r"Software\Classes\Applications\mdview.exe",
        "FriendlyAppName",
        "mdview",
    )?;
    reg_set_sz(
        r"Software\Classes\Applications\mdview.exe\DefaultIcon",
        "",
        &icon,
    )?;
    reg_set_sz(
        r"Software\Classes\Applications\mdview.exe\shell\open\command",
        "",
        &open_cmd,
    )?;

    // Capabilities & RegisteredApplications (Windows 11 Default Apps)
    reg_set_sz(r"Software\mdview\Capabilities", "ApplicationName", "mdview")?;
    reg_set_sz(
        r"Software\mdview\Capabilities",
        "ApplicationDescription",
        "초경량 로컬 Markdown 뷰어",
    )?;
    reg_set_sz(
        r"Software\RegisteredApplications",
        "mdview",
        r"Software\mdview\Capabilities",
    )?;

    for ext in [".md", ".markdown", ".mdown", ".mkd"] {
        // A per-user default masks the machine default. Never infer absence from a read error.
        let ext_key = format!(r"Software\Classes\{ext}");
        if reg_get_sz(HKEY_CURRENT_USER, &ext_key, "")?.is_none()
            && reg_get_sz(HKEY_LOCAL_MACHINE, &ext_key, "")?.is_none()
        {
            reg_set_sz(&ext_key, "", "mdview.Markdown")?;
        }
        // OpenWithProgids
        reg_set_sz(
            &format!(r"Software\Classes\{ext}\OpenWithProgids"),
            "mdview.Markdown",
            "",
        )?;
        // SupportedTypes
        reg_set_sz(
            r"Software\Classes\Applications\mdview.exe\SupportedTypes",
            ext,
            "",
        )?;
        // Capabilities\FileAssociations
        reg_set_sz(
            r"Software\mdview\Capabilities\FileAssociations",
            ext,
            "mdview.Markdown",
        )?;
        // Explorer right-click context menu ("mdview로 열기")
        let ctx_key = format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\mdview");
        reg_set_sz(&ctx_key, "", "mdview로 열기")?;
        reg_set_sz(&ctx_key, "Icon", &icon)?;
        reg_set_sz(&format!(r"{ctx_key}\command"), "", &open_cmd)?;
    }

    Ok(())
}

fn read_md_default() -> Option<String> {
    // Check Windows 11 24H2+ UserChoiceLatest before legacy UserChoice, and fall through on errors.
    for (root, subkey, name) in [
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.md\UserChoiceLatest\ProgId",
            "ProgId",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.md\UserChoice",
            "ProgId",
        ),
        (HKEY_CURRENT_USER, r"Software\Classes\.md", ""),
        (HKEY_LOCAL_MACHINE, r"Software\Classes\.md", ""),
    ] {
        if let Ok(Some(progid)) = reg_get_sz(root, subkey, name) {
            return Some(progid);
        }
    }
    None
}

fn open_default_apps_settings() {
    let verb = HSTRING::from("open");
    let target = HSTRING::from("ms-settings:defaultapps?registeredAppUser=mdview");
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

// Return a rollback path only for a shortcut created by this installation.
fn create_start_menu_shortcut(target_exe: &Path) -> Result<Option<PathBuf>, String> {
    let programs_dir = known_folder(&FOLDERID_Programs)
        .or_else(|| {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs"))
        })
        .ok_or_else(|| "시작 메뉴 폴더를 찾을 수 없습니다.".to_owned())?;
    std::fs::create_dir_all(&programs_dir).map_err(|e| format!("시작 메뉴 폴더 접근 실패: {e}"))?;
    let lnk_path = programs_dir.join("mdview.lnk");
    let existed = lnk_path.try_exists().map_err(|e| format!("바로 가기를 확인할 수 없습니다: {e}"))?;

    unsafe {
        // Both S_OK and S_FALSE require a matching CoUninitialize.
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| format!("COM 초기화 실패: {e}"))?;
        let result = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let exe_h = HSTRING::from(target_exe.as_os_str());
            let desc_h = HSTRING::from("mdview — 초경량 로컬 Markdown 뷰어");
            link.SetPath(PCWSTR(exe_h.as_ptr()))?;
            link.SetDescription(PCWSTR(desc_h.as_ptr()))?;
            link.SetIconLocation(PCWSTR(exe_h.as_ptr()), 0)?;
            if let Some(parent) = target_exe.parent() {
                let dir_h = HSTRING::from(parent.as_os_str());
                link.SetWorkingDirectory(PCWSTR(dir_h.as_ptr()))?;
            }
            let persist: IPersistFile = link.cast()?;
            let lnk_h = HSTRING::from(lnk_path.as_os_str());
            persist.Save(PCWSTR(lnk_h.as_ptr()), true)?;
            Ok(())
        })();
        CoUninitialize();
        result.map_err(|e| format!("시작 메뉴 바로가기 생성 실패: {e}"))?;
    }
    Ok((!existed).then_some(lnk_path))
}

fn reg_set_sz(subkey: &str, name: &str, value: &str) -> Result<(), String> {
    let sub_h = HSTRING::from(subkey);
    let name_h = HSTRING::from(name);
    let mut wide_val: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe {
        std::slice::from_raw_parts(wide_val.as_mut_ptr() as *const u8, wide_val.len() * 2)
    };
    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_h.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("레지스트리 키 생성 실패 ({subkey}): {e}"))?;
        let res = RegSetValueExW(
            hkey,
            if name.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(name_h.as_ptr())
            },
            None,
            REG_SZ,
            Some(bytes),
        );
        let _ = RegCloseKey(hkey);
        res.ok()
            .map_err(|e| format!("레지스트리 값 쓰기 실패 ({subkey}\\{name}): {e}"))
    }
}

fn reg_set_dword(subkey: &str, name: &str, value: u32) -> Result<(), String> {
    let sub_h = HSTRING::from(subkey);
    let name_h = HSTRING::from(name);
    let bytes = value.to_le_bytes();
    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_h.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("레지스트리 키 생성 실패 ({subkey}): {e}"))?;
        let res = RegSetValueExW(hkey, PCWSTR(name_h.as_ptr()), None, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        res.ok()
            .map_err(|e| format!("레지스트리 DWORD 쓰기 실패 ({subkey}\\{name}): {e}"))
    }
}

fn reg_get_sz(root: HKEY, subkey: &str, name: &str) -> Result<Option<String>, String> {
    let sub_h = HSTRING::from(subkey);
    let name_h = HSTRING::from(name);
    let value_name = if name.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(name_h.as_ptr())
    };
    let read_error = |e| format!("레지스트리 값 읽기 실패 ({subkey}\\{name}): {e}");
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(sub_h.as_ptr()),
            value_name,
            flags,
            None,
            None,
            Some(&mut size),
        )
    };
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    status.ok().map_err(read_error)?;
    if size == 0 {
        return Ok(None);
    }
    // The only strings read here are ProgIDs. Bound corrupt lengths before rounding up.
    if size > 64 * 1024 {
        return Err(format!("레지스트리 문자열이 최대 길이를 초과했습니다 ({subkey}\\{name})"));
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut bytes = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            PCWSTR(sub_h.as_ptr()),
            value_name,
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .ok()
    .map_err(read_error)?;
    if !bytes.is_multiple_of(2) || bytes as usize > buf.len() * 2 {
        return Err(format!("잘못된 레지스트리 문자열 크기 ({subkey}\\{name})"));
    }
    buf.truncate(bytes as usize / 2);
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let value = String::from_utf16(&buf[..len])
        .map_err(|e| format!("잘못된 레지스트리 문자열 ({subkey}\\{name}): {e}"))?;
    Ok((!value.is_empty()).then_some(value))
}
