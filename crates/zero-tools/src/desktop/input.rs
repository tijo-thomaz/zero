use anyhow::{Result, bail};
use std::process::Command;
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VK_CONTROL, VK_F4, VK_MENU, VK_RETURN, VK_SHIFT, VK_TAB,
};

use super::{find_window_by_query, focus_window, short_title};

pub fn browser_tab_action(
    action: &str,
    browser_hint: Option<&str>,
    allow_os: bool,
) -> Result<String> {
    let target_name = browser_hint.unwrap_or("browser");
    if !allow_os {
        return Ok(format!(
            "Would perform browser tab action '{action}' in {target_name}."
        ));
    }
    if let Some(browser) =
        find_window_by_query(target_name).or_else(|| find_window_by_query("browser"))
    {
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
            let _ = Command::new("cmd").args(["/C", "start", "", "winword"]).spawn();
            for _ in 0..25 {
                std::thread::sleep(Duration::from_millis(250));
                if let Some(win) = find_window_by_query("word") {
                    focus_window(win.hwnd)?;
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
