use anyhow::{bail, Result};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::process::Command;
use std::time::Duration;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VK_CONTROL, VK_F4, VK_MENU, VK_RETURN, VK_SHIFT, VK_TAB,
};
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

/// Builds a crisp, natural spoken summary of open desktop apps (no ugly URLs, file paths, or run-ons).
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
            // Strip long paths or noisy URLs down to just the clean page/project name.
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

    let windows = list_open_windows();
    // Prefer exact/alias matches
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

pub fn browser_tab_action(
    action: &str,
    browser_hint: Option<&str>,
    allow_os: bool,
) -> Result<String> {
    let target_name = browser_hint.unwrap_or("browser");
    if !allow_os {
        return Ok(format!("Would perform browser tab action '{action}' in {target_name}."));
    }
    // Focus the specifically requested browser (e.g. Brave / Edge / Chrome), or any open browser.
    if let Some(browser) = find_window_by_query(target_name).or_else(|| find_window_by_query("browser")) {
        if !browser.is_foreground {
            focus_window(browser.hwnd)?;
        }
    }

    match action {
        "close_tab" => {
            send_combo(&[VK_CONTROL], b'W' as u16)?;
            Ok(format!("Closed the active tab in {target_name}."))
        }
        "reopen_tab" => {
            send_combo(&[VK_CONTROL, VK_SHIFT], b'T' as u16)?;
            Ok("Reopened the last closed tab.".into())
        }
        "new_tab" => {
            send_combo(&[VK_CONTROL], b'T' as u16)?;
            Ok("Opened a new browser tab.".into())
        }
        "next_tab" => {
            send_combo(&[VK_CONTROL], VK_TAB)?;
            Ok("Switched to the next tab.".into())
        }
        "prev_tab" => {
            send_combo(&[VK_CONTROL, VK_SHIFT], VK_TAB)?;
            Ok("Switched to the previous tab.".into())
        }
        other => bail!("Unknown tab action: {other}"),
    }
}

pub fn close_window_by_query(query: &str, allow_os: bool) -> Result<String> {
    let Some(win) = find_window_by_query(query) else {
        return Ok(format!("No open window matched '{query}'."));
    };
    if !allow_os {
        return Ok(format!("Would close '{}'.", win.title));
    }
    focus_window(win.hwnd)?;
    send_combo(&[VK_MENU], VK_F4)?;
    Ok(format!("Closed {}.", short_title(&win.title)))
}

/// Focuses target app (launching Word/Notepad if requested and closed) and types Unicode text via Win32 SendInput.
pub fn type_into_app(target_app: Option<&str>, text: &str, allow_os: bool) -> Result<String> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return Ok("Nothing to type.".into());
    }
    if !allow_os {
        return Ok(format!(
            "Would type {} chars into {}.",
            cleaned.len(),
            target_app.unwrap_or("active window")
        ));
    }

    if let Some(app) = target_app {
        if let Some(win) = find_window_by_query(app) {
            focus_window(win.hwnd)?;
        } else if app.to_lowercase().contains("word") {
            // Launch Microsoft Word if not yet open and wait briefly for it to appear.
            let _ = Command::new("cmd").args(["/C", "start", "", "winword"]).spawn();
            for _ in 0..25 {
                std::thread::sleep(Duration::from_millis(250));
                if let Some(win) = find_window_by_query("word") {
                    focus_window(win.hwnd)?;
                    // Send Enter once if Word opens on start screen? Better wait 400ms for active doc.
                    std::thread::sleep(Duration::from_millis(350));
                    break;
                }
            }
        } else if app.to_lowercase().contains("notepad") {
            let _ = Command::new("cmd").args(["/C", "start", "", "notepad"]).spawn();
            for _ in 0..16 {
                std::thread::sleep(Duration::from_millis(150));
                if let Some(win) = find_window_by_query("notepad") {
                    focus_window(win.hwnd)?;
                    break;
                }
            }
        }
    }

    send_unicode_string(cleaned)?;
    let dest = target_app.unwrap_or("the active window");
    Ok(format!("Typed into {dest}."))
}

fn send_combo(modifiers: &[u16], key: u16) -> Result<()> {
    let mut inputs: Vec<INPUT> = Vec::new();
    for &m in modifiers {
        inputs.push(vk_input(m, false));
    }
    inputs.push(vk_input(key, false));
    inputs.push(vk_input(key, true));
    for &m in modifiers.iter().rev() {
        inputs.push(vk_input(m, true));
    }
    send_inputs(&inputs)
}

fn send_unicode_string(text: &str) -> Result<()> {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);
    for ch in text.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            inputs.push(vk_input(VK_RETURN, false));
            inputs.push(vk_input(VK_RETURN, true));
            continue;
        }
        let mut buf = [0u16; 2];
        for code_unit in ch.encode_utf16(&mut buf).iter().copied() {
            inputs.push(unicode_input(code_unit, false));
            inputs.push(unicode_input(code_unit, true));
        }
    }
    // Send in chunks of 128 events so Word / Electron apps process long documents smoothly.
    for chunk in inputs.chunks(128) {
        send_inputs(chunk)?;
        std::thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}

fn vk_input(vk: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(code_unit: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: code_unit,
                dwFlags: KEYEVENTF_UNICODE | if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent == 0 {
        bail!("Win32 SendInput failed to inject keyboard events");
    }
    Ok(())
}

fn short_title(t: &str) -> String {
    if t.chars().count() <= 42 {
        t.to_string()
    } else {
        format!("{}...", t.chars().take(42).collect::<String>())
    }
}
