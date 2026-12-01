pub mod renderer;
pub mod state;
pub mod tray;

pub use renderer::{ORB_WGSL, OrbRenderer, OrbUniforms};
pub use state::{HudHandle, OrbState};
pub use tray::{ZeroTray, generate_orb_tray_icon};

use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId, WindowLevel};

const ORB_LOGICAL_SIZE: f64 = 156.0;

struct ZeroHudApp {
    handle: HudHandle,
    base_dir: PathBuf,
    demo_cycle: bool,
    started_at: Instant,
    last_frame: Instant,
    monitor_idx: usize,
    seen_monitor_epoch: u32,
    window: Option<Arc<Window>>,
    renderer: Option<OrbRenderer>,
    tray: Option<ZeroTray>,
}

impl ApplicationHandler for ZeroHudApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attrs = Window::default_attributes()
            .with_title("ZERO Orb")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(ORB_LOGICAL_SIZE, ORB_LOGICAL_SIZE))
            .with_skip_taskbar(true);

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("[ZERO HUD] Failed to create floating orb window: {e}");
                event_loop.exit();
                return;
            }
        };

        // Click-through overlay so the orb never blocks mouse clicks on your apps.
        let _ = window.set_cursor_hittest(false);

        // Position cleanly in the bottom-right corner above the Windows taskbar.
        let (x, y) = bottom_right_workarea_position(window.inner_size().width, window.inner_size().height);
        window.set_outer_position(PhysicalPosition::new(x, y));

        match OrbRenderer::new(window.clone()) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                eprintln!("[ZERO HUD] Failed to initialize wgpu orb renderer: {e}");
                event_loop.exit();
                return;
            }
        }

        match ZeroTray::build(self.base_dir.clone()) {
            Ok(t) => self.tray = Some(t),
            Err(e) => eprintln!("[ZERO HUD] Tray icon warning: {e}"),
        }

        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.handle.request_quit();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.handle.is_draggable() {
                    if let Some(w) = self.window.as_ref() {
                        let _ = w.drag_window();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let elapsed = self.started_at.elapsed().as_secs_f32();
                let (state, audio) = if self.demo_cycle {
                    let idx = ((elapsed / 2.8) as u8) % 6;
                    let sim_audio = match idx {
                        1 | 5 => 0.45 + 0.35 * (elapsed * 7.0).sin().abs(),
                        2 | 3 => 0.25 + 0.15 * (elapsed * 5.0).sin().abs(),
                        4 => 0.55 * (elapsed * 9.0).sin().abs(),
                        _ => 0.04,
                    };
                    (OrbState::from_u8(idx), sim_audio)
                } else {
                    (self.handle.state(), self.handle.audio_level())
                };

                if let Some(r) = self.renderer.as_mut() {
                    let _ = r.render(elapsed, state, audio);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(tray) = self.tray.as_ref() {
            let outcome = tray.poll_events(&self.handle);
            if let Some(visible) = outcome.visibility_changed {
                if let Some(w) = self.window.as_ref() {
                    w.set_visible(visible);
                }
            }
            if let Some(draggable) = outcome.draggable_changed {
                if let Some(w) = self.window.as_ref() {
                    // When unlocked, enable hit-testing so user can drag orb to any monitor!
                    let _ = w.set_cursor_hittest(draggable);
                }
            }
        }

        // Handle "Move Orb to Next Screen" (from System Tray click OR voice command!).
        let epoch = self.handle.monitor_epoch();
        if epoch != self.seen_monitor_epoch {
            self.seen_monitor_epoch = epoch;
            if let Some(w) = self.window.as_ref() {
                let monitors: Vec<_> = event_loop.available_monitors().collect();
                if !monitors.is_empty() {
                    self.monitor_idx = (self.monitor_idx + 1) % monitors.len();
                    let m = &monitors[self.monitor_idx];
                    let pos = m.position();
                    let size = m.size();
                    let win_size = w.inner_size();
                    let margin = 24i32;
                    let taskbar_pad = 58i32;
                    let x = pos.x + size.width as i32 - win_size.width as i32 - margin;
                    let y = pos.y + size.height as i32 - win_size.height as i32 - taskbar_pad;
                    w.set_outer_position(PhysicalPosition::new(x, y));
                }
            }
        }

        if self.handle.should_quit() {
            event_loop.exit();
            return;
        }

        // Power-smart frame pacing: ~60 FPS when active/speaking, ~24 FPS when quiet Idle (<0.5% GPU!).
        let active = self.demo_cycle
            || !matches!(self.handle.state(), OrbState::Idle | OrbState::Muted);
        let interval = if active {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(42)
        };

        let now = Instant::now();
        if now.duration_since(self.last_frame) >= interval {
            self.last_frame = now;
            if let Some(w) = self.window.as_ref() {
                if self.handle.is_visible() {
                    w.request_redraw();
                }
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.last_frame + interval));
    }
}

/// Runs the floating GPU Stealth Flux Orb + Windows System Tray on the calling (main) thread.
pub fn run_orb_hud(handle: HudHandle, base_dir: PathBuf, demo_cycle: bool) -> Result<()> {
    let event_loop = EventLoop::new()?;
    let seen_monitor_epoch = handle.monitor_epoch();
    let mut app = ZeroHudApp {
        handle,
        base_dir,
        demo_cycle,
        started_at: Instant::now(),
        last_frame: Instant::now(),
        monitor_idx: 0,
        seen_monitor_epoch,
        window: None,
        renderer: None,
        tray: None,
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn bottom_right_workarea_position(win_w: u32, win_h: u32) -> (i32, i32) {
    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    }
    let margin = 18i32;
    let x = (work.right - win_w as i32 - margin).max(work.left);
    let y = (work.bottom - win_h as i32 - margin).max(work.top);
    (x, y)
}
