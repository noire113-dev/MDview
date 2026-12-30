use crate::config::WindowBounds;
use tao::dpi::LogicalSize;
use tao::monitor::MonitorHandle;

pub const MIN_INNER_SIZE: LogicalSize<f64> = LogicalSize::new(480.0, 360.0);

/// Ensure native Windows 11 Aero Snap / Win+Arrow / Win+Z Snap Layouts styles remain enabled
/// without overriding `tao 0.38`'s built-in per-monitor DPI `WM_NCCALCSIZE` or `wry 0.58`'s
/// `SetWindowSubclass` chain.
#[cfg(windows)]
pub fn ensure_win11_snap_styles(window: &tao::window::Window) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };

    let hwnd = window.hwnd() as HWND;
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let needed =
            (WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU) as isize;
        if (style & needed) != needed {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style | needed);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER,
            );
        }
    }
}

#[cfg(not(windows))]
pub fn ensure_win11_snap_styles(_window: &tao::window::Window) {}

/// Un-minimize (if iconic) and bring the window to the foreground after single-instance forwarding.
#[cfg(windows)]
pub fn restore_and_focus_window(window: &tao::window::Window) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    let hwnd = window.hwnd() as HWND;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
pub fn restore_and_focus_window(_window: &tao::window::Window) {}

/// Capture current client (inner) size and screen (outer) position when truly in normal state
/// (never minimized, maximized, or mid-Win+Up maximize transition), so restoring via
/// `with_inner_size` + `with_position` never accumulates frame inset creep or maximized rect pollution.
pub fn capture_normal_bounds(window: &tao::window::Window) -> Option<WindowBounds> {
    if window.is_minimized() || window.is_maximized() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::mem::{size_of, zeroed};
        use tao::platform::windows::WindowExtWindows;
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowPlacement, IsIconic, IsZoomed, SW_SHOWNORMAL, WINDOWPLACEMENT,
        };
        let hwnd = window.hwnd() as HWND;
        unsafe {
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                return None;
            }
            let mut wp: WINDOWPLACEMENT = zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(hwnd, &mut wp) != 0 {
                if wp.showCmd != SW_SHOWNORMAL as u32 {
                    return None;
                }
                // Guard against tao emitting `Moved` during a native Win+Up / drag-to-top
                // maximize before WM_SIZE updates IsZoomed: if outer_size exceeds rcNormalPosition
                // significantly, we are already mid-maximize.
                let norm_w = (wp.rcNormalPosition.right - wp.rcNormalPosition.left).max(0) as u32;
                let norm_h = (wp.rcNormalPosition.bottom - wp.rcNormalPosition.top).max(0) as u32;
                let outer = window.outer_size();
                if norm_w >= 400
                    && norm_h >= 300
                    && (outer.width > norm_w.saturating_add(24)
                        || outer.height > norm_h.saturating_add(24))
                {
                    return None;
                }
            }
        }
    }
    let size = window.inner_size();
    let pos = window.outer_position().ok()?;
    if !(400..=16384).contains(&size.width) || !(300..=16384).contains(&size.height) {
        return None;
    }
    if pos.x <= -30000 || pos.y <= -30000 {
        return None;
    }
    Some(WindowBounds {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    })
}

/// Finalize saved bounds on exit, preserving the last normal geometry and maximized flag
/// even when closed while minimized from a maximized state (`WPF_RESTORETOMAXIMIZED`).
pub fn finalize_exit_bounds(
    window: &tao::window::Window,
    last_normal: Option<&WindowBounds>,
) -> Option<WindowBounds> {
    if let Some(normal) = capture_normal_bounds(window) {
        return Some(normal);
    }
    let mut b = last_normal?.clone();
    b.maximized = is_effectively_maximized(window);
    Some(b)
}

#[cfg(windows)]
fn is_effectively_maximized(window: &tao::window::Window) -> bool {
    use std::mem::{size_of, zeroed};
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, IsZoomed, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, WINDOWPLACEMENT,
        WPF_RESTORETOMAXIMIZED,
    };
    let hwnd = window.hwnd() as HWND;
    unsafe {
        if IsZoomed(hwnd) != 0 {
            return true;
        }
        let mut wp: WINDOWPLACEMENT = zeroed();
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut wp) != 0 {
            if wp.showCmd == SW_SHOWMAXIMIZED as u32 {
                return true;
            }
            if wp.showCmd == SW_SHOWMINIMIZED as u32
                && (wp.flags & WPF_RESTORETOMAXIMIZED) != 0
            {
                return true;
            }
        }
    }
    window.is_maximized()
}

#[cfg(not(windows))]
fn is_effectively_maximized(window: &tao::window::Window) -> bool {
    window.is_maximized()
}

/// Validate saved window bounds against currently connected monitors' work areas.
/// If a secondary monitor was unplugged or the titlebar is off-screen, clamps/centers onto the nearest monitor.
#[cfg(windows)]
pub fn validate_bounds_on_monitors(
    bounds: &WindowBounds,
    mut monitors: impl Iterator<Item = MonitorHandle>,
) -> Option<WindowBounds> {
    use std::mem::{size_of, zeroed};
    use tao::platform::windows::MonitorHandleExtWindows;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
        MonitorFromRect,
    };

    if !(400..=16384).contains(&bounds.width) || !(300..=16384).contains(&bounds.height) {
        return None;
    }
    if !(-30000..=30000).contains(&bounds.x) || !(-30000..=30000).contains(&bounds.y) {
        return None;
    }

    let title_rc = RECT {
        left: bounds.x.saturating_add(24),
        top: bounds.y.saturating_add(4),
        right: bounds.x.saturating_add((bounds.width as i32).min(400)),
        bottom: bounds.y.saturating_add(40),
    };

    unsafe {
        let on_screen = MonitorFromRect(&title_rc, MONITOR_DEFAULTTONULL);
        let hmon = if !on_screen.is_null() {
            on_screen
        } else {
            let full_rc = RECT {
                left: bounds.x,
                top: bounds.y,
                right: bounds.x.saturating_add(bounds.width as i32),
                bottom: bounds.y.saturating_add(bounds.height as i32),
            };
            MonitorFromRect(&full_rc, MONITOR_DEFAULTTONEAREST)
        };
        if hmon.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return None;
        }
        let scale = monitors
            .find(|m| m.hmonitor() == hmon as isize)?
            .scale_factor();
        Some(fit_to_work_area(
            bounds,
            mi.rcWork,
            scale,
            !on_screen.is_null(),
        ))
    }
}

#[cfg(windows)]
fn fit_to_work_area(
    bounds: &WindowBounds,
    work: windows_sys::Win32::Foundation::RECT,
    scale: f64,
    on_screen: bool,
) -> WindowBounds {
    // Saved bounds and rcWork are physical pixels. Account for Tao's logical
    // minimum before positioning, including when moving to a higher-DPI screen.
    let min = MIN_INNER_SIZE.to_physical::<u32>(scale);
    let fit = |pos: i32, size: u32, lo: i32, hi: i32, minimum: u32| {
        let size = size.min((hi - lo).max(0) as u32).max(minimum);
        let room = (hi - lo - size as i32).max(0);
        let pos = if on_screen {
            pos.clamp(lo, lo + room)
        } else {
            lo + room / 2
        };
        (pos, size)
    };
    let (x, width) = fit(bounds.x, bounds.width, work.left, work.right, min.width);
    let (y, height) = fit(bounds.y, bounds.height, work.top, work.bottom, min.height);
    WindowBounds {
        x,
        y,
        width,
        height,
        maximized: bounds.maximized,
    }
}

#[cfg(not(windows))]
pub fn validate_bounds_on_monitors(
    bounds: &WindowBounds,
    _monitors: impl Iterator<Item = MonitorHandle>,
) -> Option<WindowBounds> {
    Some(bounds.clone())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn restore_scales_minimum_before_clamping_or_centering() {
        let work = RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        };
        let b = WindowBounds {
            x: -480,
            y: 720,
            width: 480,
            height: 360,
            maximized: true,
        };
        let restored = fit_to_work_area(&b, work, 2.0, true);
        assert_eq!((restored.width, restored.height), (960, 720));
        assert_eq!((restored.x, restored.y), (-960, 360));
        assert!(restored.maximized);
        let centered = fit_to_work_area(&b, work, 1.5, false);
        assert_eq!((centered.width, centered.height), (720, 540));
        assert_eq!((centered.x, centered.y), (-1320, 290));
        let normal = fit_to_work_area(&b, work, 1.0, true);
        assert_eq!((normal.x, normal.y), (b.x, b.y));
    }
}
