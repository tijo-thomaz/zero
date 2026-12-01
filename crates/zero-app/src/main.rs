mod chat;
mod cli;
mod commands;
mod engine;
mod setup;
mod voice;

use anyhow::Result;
use clap::Parser;
use std::path::{Path, PathBuf};
use zero_core::ZeroConfig;

use crate::cli::{Cli, Commands};
use crate::commands::run_async_command;
use crate::engine::ZeroEngine;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let base_dir = cli
        .config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let cfg = ZeroConfig::load_or_default(&cli.config)?;

    // Windows winit event loop MUST run on the main thread for `orb` and `voice` (with HUD).
    match cli.command {
        Commands::Orb => {
            println!(
                "Launching standalone ZERO Floating GPU Stealth Flux Orb (right-click System Tray to quit)..."
            );
            zero_hud::run_orb_hud(zero_hud::HudHandle::new(), base_dir, true)
        }
        Commands::Voice { mode, mic, no_hud } if !no_hud => {
            let hud = zero_hud::HudHandle::new();
            let hud_worker = hud.clone();
            let cfg_worker = cfg.clone();
            let dir_worker = base_dir.clone();
            let initial_mode = mode.unwrap_or(cfg.identity.default_mode);

            let worker = std::thread::spawn(move || {
                let rt = match tokio::runtime::Runtime::new() {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("[ZERO] Failed to start Tokio runtime: {e}");
                        hud_worker.request_quit();
                        return;
                    }
                };
                rt.block_on(async move {
                    match ZeroEngine::new(cfg_worker, dir_worker.clone()) {
                        Ok(engine) => {
                            if let Err(e) = voice::cmd_voice(
                                engine,
                                &dir_worker,
                                initial_mode,
                                mic,
                                Some(hud_worker.clone()),
                            )
                            .await
                            {
                                eprintln!("[ZERO VOICE ERROR] {e}");
                            }
                        }
                        Err(e) => eprintln!("[ZERO INIT ERROR] {e}"),
                    }
                    hud_worker.request_quit();
                });
            });

            let hud_res = zero_hud::run_orb_hud(hud.clone(), base_dir, false);
            hud.request_quit();
            let _ = worker.join();
            hud_res
        }
        other => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(run_async_command(other, cfg, base_dir))
        }
    }
}
