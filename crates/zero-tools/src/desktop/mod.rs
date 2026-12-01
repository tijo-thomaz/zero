mod input;

pub use input::{browser_tab_action, close_window_by_query, type_into_app};

use anyhow::Result;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::time::Duration;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, SPI_GETWORKAREA, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow,
    SystemParametersInfoW,
};

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub is_foreground: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapPosition {
    Left,
    Right,
    Maximize,
    Minimize,
}

/// Enumerates visible top-level desktop windows with non-empty titles (<5 ms, 0 MB VRAM).
pub fn list_open_windows() -> Vec<WindowInfo> {
    struct Collector {
        fg: HWND,
        items: Vec<WindowInfo>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let col = &mut *(lparam as *mut Collector);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let title = OsString::from_wide(&buf[..copied as usize])
            .to_string_lossy()
            .trim()
            .to_string();
        if title.is_empty()
            || title == "Program Manager"
            || title == "Windows Input Experience"
            || title == "Settings"
            || title == "NVIDIA GeForce Overlay"
            || title.starts_with("ZERO — Voice Assistant")
            || title.starts_with("ZERO - Voice Assistant")
        {
            return 1;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        col.items.push(WindowInfo {
            hwnd: hwnd as isize,
            pid,
            title,
            is_foreground: hwnd == col.fg,
        });
        1
    }

    let mut collector = Collector {
        fg: unsafe { GetForegroundWindow() },
        items: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_cb), (&mut collector as *mut Collector) as LPARAM);
    }
    collector.items
}

/// Builds a tiny, token-efficient desktop context snapshot for Zero's system prompt.
pub fn desktop_context_summary(max_windows: usize) -> String {
    let windows = list_open_windows();
    if windows.is_empty() {
        return String::new();
    }
    let active = windows
        .iter()
        .find(|w| w.is_foreground)
        .map(|w| w.title.as_str())
        .unwrap_or("Desktop");
    let others: Vec<&str> = windows
        .iter()
        .filter(|w| !w.is_foreground)
        .take(max_windows)
        .map(|w| w.title.as_str())
        .collect();
    if others.is_empty() {
        format!(
            "You CAN see the user's open desktop windows right now. Active window: \"{active}\"."
        )
    } else {
        format!(
            "You CAN see the user's open desktop windows right now. Active window: \"{active}\". Other open windows: {}.",
            others.join("; ")
        )
    }
}

/// Builds a crisp, natural spoken summary of open desktop apps (no ugly URLs or paths).
pub fn desktop_context_spoken(max_windows: usize) -> String {
    let windows = list_open_windows();
    if windows.is_empty() {
        return "No visible desktop windows are open right now.".into();
    }
    let items: Vec<String> = windows
        .iter()
        .take(max_windows)
        .map(|w| humanize_window_title(&w.title))
        .collect();

    if items.len() == 1 {
        format!("You have 1 window open. {}.", items[0])
    } else {
        format!(
            "You have {} windows open. {}.",
            windows.len(),
            items.join(". ")
        )
    }
}

/// Converts raw Windows titles (URLs, paths, emoji prefixes) into clean spoken app labels.
pub fn humanize_window_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.' | ',' | '\'' | '/'))
        .collect();
    let trimmed = cleaned.trim();

    for (suffix, app_name) in [
        (" - Brave", "Brave"),
        (" - Google Chrome", "Chrome"),
        (" - Microsoft Edge", "Microsoft Edge"),
        (" - Visual Studio Code", "VS Code"),
        (" - File Explorer", "File Explorer"),
        (" - Word", "Microsoft Word"),
        (" - Notepad", "Notepad"),
    ] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let p = prefix.trim();
            let label = if p.contains(":\\") || p.contains("Users/") || p.contains("Users\\") {
                p.rsplit(['\\', '/']).next().unwrap_or(p)
            } else if let Some(host) = p.split('/').next().filter(|h| h.contains('.')) {
                host
            } else {
                p
            };
            let short = label.split(" - ").next().unwrap_or(label).trim();
            let short = if short.chars().count() > 28 {
                format!("{}...", short.chars().take(28).collect::<String>())
            } else {
                short.to_string()
            };
            if short.is_empty() {
                return app_name.to_string();
            }
            return format!("{app_name} on {short}");
        }
    }

    if trimmed.chars().count() > 36 {
        trimmed.chars().take(36).collect::<String>()
    } else {
        trimmed.to_string()
    }
}

pub fn find_window_by_query(query: &str) -> Option<WindowInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let windows = list_open_windows();
    if matches!(
        q.as_str(),
        "window"
            | "the window"
            | "this window"
            | "active window"
            | "current window"
            | "this app"
            | "the app"
            | "active app"
    ) {
        return windows
            .iter()
            .find(|w| w.is_foreground)
            .or_else(|| windows.first())
            .cloned();
    }
    let aliases: Vec<&str> = match q.as_str() {
        "word" | "ms word" | "microsoft word" => vec!["word", ".docx", "document"],
        "vs code" | "vscode" | "code" => vec!["visual studio code", "vscode"],
        "brave" | "brave browser" | "break" | "break browser" => vec!["- brave", "brave"],
        "chrome" | "google chrome" => vec!["google chrome", "chrome"],
        "edge" | "microsoft edge" => vec!["microsoft edge", "edge"],
        "browser" => vec!["- brave", "google chrome", "microsoft edge", "firefox"],
        "notepad" => vec!["notepad"],
        "terminal" | "powershell" => vec!["powershell", "terminal", "cmd"],
        "explorer" | "files" => vec!["file explorer", "explorer"],
        _ => vec![q.as_str()],
    };

    for alias in &aliases {
        if let Some(w) = windows
            .iter()
            .find(|w| w.title.to_lowercase().contains(alias))
        {
            return Some(w.clone());
        }
    }
    None
}

pub fn focus_window(hwnd: isize) -> Result<()> {
    let h = hwnd as HWND;
    unsafe {
        ShowWindow(h, SW_RESTORE);
        SetForegroundWindow(h);
    }
    std::thread::sleep(Duration::from_millis(80));
    Ok(())
}

pub fn snap_window(query: &str, pos: SnapPosition, allow_os: bool) -> Result<String> {
    let Some(win) = find_window_by_query(query) else {
        return Ok(format!("No open window matched '{query}'."));
    };
    if !allow_os {
        return Ok(format!("Would snap '{}' to {:?}.", win.title, pos));
    }

    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    }
    let width = work.right - work.left;
    let height = work.bottom - work.top;
    let half_w = width / 2;
    let h = win.hwnd as HWND;

    unsafe {
        match pos {
            SnapPosition::Maximize => {
                ShowWindow(h, SW_MAXIMIZE);
                SetForegroundWindow(h);
            }
            SnapPosition::Minimize => {
                ShowWindow(h, SW_MINIMIZE);
            }
            SnapPosition::Left => {
                ShowWindow(h, SW_RESTORE);
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    work.left,
                    work.top,
                    half_w,
                    height,
                    SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                SetForegroundWindow(h);
            }
            SnapPosition::Right => {
                ShowWindow(h, SW_RESTORE);
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    work.left + half_w,
                    work.top,
                    width - half_w,
                    height,
                    SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                SetForegroundWindow(h);
            }
        }
    }

    let action = match pos {
        SnapPosition::Left => "snapped to the left half",
        SnapPosition::Right => "snapped to the right half",
        SnapPosition::Maximize => "maximized",
        SnapPosition::Minimize => "minimized",
    };
    Ok(format!("{} {action}.", short_title(&win.title)))
}

pub fn arrange_side_by_side(left_query: &str, right_query: &str, allow_os: bool) -> Result<String> {
    let r1 = snap_window(left_query, SnapPosition::Left, allow_os)?;
    let r2 = snap_window(right_query, SnapPosition::Right, allow_os)?;
    Ok(format!("{r1} {r2}"))
}

pub(crate) fn short_title(t: &str) -> String {
    if t.chars().count() <= 42 {
        t.to_string()
    } else {
        format!("{}...", t.chars().take(42).collect::<String>())
    }
}
