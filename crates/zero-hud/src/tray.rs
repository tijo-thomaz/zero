use anyhow::{Context, Result};
use muda::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use std::path::PathBuf;
use std::process::Command;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::state::HudHandle;

pub struct TrayPollOutcome {
    pub visibility_changed: Option<bool>,
    pub draggable_changed: Option<bool>,
}

pub struct ZeroTray {
    _tray: TrayIcon,
    id_mute: MenuId,
    id_toggle_orb: MenuId,
    id_next_screen: MenuId,
    id_drag_mode: MenuId,
    id_knowledge: MenuId,
    id_config: MenuId,
    id_quit: MenuId,
    item_mute: MenuItem,
    item_toggle_orb: MenuItem,
    item_drag_mode: MenuItem,
    base_dir: PathBuf,
}

impl ZeroTray {
    pub fn build(base_dir: PathBuf) -> Result<Self> {
        let menu = Menu::new();
        let header = MenuItem::new("ZERO — Voice Assistant (Hey Zero)", false, None);
        let item_mute = MenuItem::new("Mute Mic", true, None);
        let item_toggle_orb = MenuItem::new("Hide Orb", true, None);
        let item_next_screen = MenuItem::new("Move Orb to Next Screen", true, None);
        let item_drag_mode = MenuItem::new("Unlock Orb (Drag Anywhere)", true, None);
        let item_knowledge = MenuItem::new("Open Knowledge Folder", true, None);
        let item_config = MenuItem::new("Open Config (zero.toml)", true, None);
        let item_quit = MenuItem::new("Quit Zero", true, None);

        let id_mute = item_mute.id().clone();
        let id_toggle_orb = item_toggle_orb.id().clone();
        let id_next_screen = item_next_screen.id().clone();
        let id_drag_mode = item_drag_mode.id().clone();
        let id_knowledge = item_knowledge.id().clone();
        let id_config = item_config.id().clone();
        let id_quit = item_quit.id().clone();

        menu.append(&header)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&item_mute)?;
        menu.append(&item_toggle_orb)?;
        menu.append(&item_next_screen)?;
        menu.append(&item_drag_mode)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&item_knowledge)?;
        menu.append(&item_config)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&item_quit)?;

        let icon = generate_orb_tray_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("ZERO — Tactical Voice Assistant (Hey Zero)")
            .with_icon(icon)
            .build()
            .context("Failed to create Windows System Tray icon")?;

        Ok(Self {
            _tray: tray,
            id_mute,
            id_toggle_orb,
            id_next_screen,
            id_drag_mode,
            id_knowledge,
            id_config,
            id_quit,
            item_mute,
            item_toggle_orb,
            item_drag_mode,
            base_dir,
        })
    }

    /// Processes any pending System Tray menu clicks (non-blocking).
    pub fn poll_events(&self, handle: &HudHandle) -> TrayPollOutcome {
        let mut out = TrayPollOutcome {
            visibility_changed: None,
            draggable_changed: None,
        };
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_mute {
                let muted = handle.toggle_muted();
                self.item_mute
                    .set_text(if muted { "Unmute Mic" } else { "Mute Mic" });
            } else if ev.id == self.id_toggle_orb {
                let vis = handle.toggle_visible();
                self.item_toggle_orb
                    .set_text(if vis { "Hide Orb" } else { "Show Orb" });
                out.visibility_changed = Some(vis);
            } else if ev.id == self.id_next_screen {
                handle.request_next_monitor();
            } else if ev.id == self.id_drag_mode {
                let drag = handle.toggle_draggable();
                self.item_drag_mode.set_text(if drag {
                    "Lock Orb (Click-Through)"
                } else {
                    "Unlock Orb (Drag Anywhere)"
                });
                out.draggable_changed = Some(drag);
            } else if ev.id == self.id_knowledge {
                let dir = self.base_dir.join("knowledge");
                let _ = std::fs::create_dir_all(&dir);
                let _ = Command::new("explorer").arg(&dir).spawn();
            } else if ev.id == self.id_config {
                let cfg = self.base_dir.join("zero.toml");
                let _ = Command::new("notepad").arg(&cfg).spawn();
            } else if ev.id == self.id_quit {
                handle.request_quit();
            }
        }
        out
    }
}

/// Procedurally generates a crisp 32x32 RGBA glowing Stealth Flux Orb icon for the Windows System Tray.
pub fn generate_orb_tray_icon() -> Result<Icon> {
    let size = 32u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / (size as f32) * 2.0 - 1.0;
            let ny = (y as f32 + 0.5) / (size as f32) * 2.0 - 1.0;
            let r = (nx * nx + ny * ny).sqrt();

            let (cr, cg, cb, ca) = if r < 0.56 {
                // Dark obsidian core with electric cyan center glow
                let center = (-r * 5.0).exp();
                (
                    (16.0 + 40.0 * center) as u8,
                    (22.0 + 215.0 * center) as u8,
                    (34.0 + 220.0 * center) as u8,
                    255u8,
                )
            } else if r < 0.88 {
                // Electric DeLorean cyan + Bat-amber energy ring
                let ring = (-(r - 0.68).abs() * 14.0).exp();
                (
                    (40.0 + 180.0 * ring).min(255.0) as u8,
                    (200.0 + 55.0 * ring).min(255.0) as u8,
                    255u8,
                    (ring * 255.0).clamp(0.0, 255.0) as u8,
                )
            } else {
                (0, 0, 0, 0)
            };
            rgba.extend_from_slice(&[cr, cg, cb, ca]);
        }
    }
    Icon::from_rgba(rgba, size, size).context("Failed to build RGBA tray icon")
}
