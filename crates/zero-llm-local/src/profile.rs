use anyhow::Result;
use std::path::PathBuf;
use std::time::Duration;

use crate::LocalGpuBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalBrainProfile {
    /// Ultra-fast 1.5B brain (~1.07 GB VRAM, ~80 tok/s) for daily voice & PC control.
    Fast,
    /// Specialist 3B coding brain (~2.10 GB VRAM, ~50 tok/s) hot-swapped into VRAM on demand.
    Coder,
}

impl LocalBrainProfile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "qwen2.5-1.5b-instruct",
            Self::Coder => "qwen2.5-coder-3b-instruct",
        }
    }
}

impl LocalGpuBackend {
    pub fn resolved_server_binary(&self) -> PathBuf {
        if self.config.server_binary.is_absolute() {
            self.config.server_binary.clone()
        } else {
            self.base_dir.join(&self.config.server_binary)
        }
    }

    pub fn resolved_model_path(&self) -> PathBuf {
        if self.config.model_path.is_absolute() {
            self.config.model_path.clone()
        } else {
            self.base_dir.join(&self.config.model_path)
        }
    }

    pub fn resolved_coder_model_path(&self) -> PathBuf {
        if self.config.coder_model_path.is_absolute() {
            self.config.coder_model_path.clone()
        } else {
            self.base_dir.join(&self.config.coder_model_path)
        }
    }

    pub fn has_coder_model(&self) -> bool {
        self.resolved_coder_model_path().exists()
    }

    pub fn active_profile(&self) -> LocalBrainProfile {
        self.active_profile
            .lock()
            .map(|g| *g)
            .unwrap_or(LocalBrainProfile::Fast)
    }

    pub fn active_model_label(&self) -> String {
        let p = self.active_profile();
        let path = self.model_path_for(p);
        path.file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.trim_end_matches("-q4_k_m").to_string())
            .unwrap_or_else(|| p.label().to_string())
    }

    pub(crate) fn model_path_for(&self, profile: LocalBrainProfile) -> PathBuf {
        match profile {
            LocalBrainProfile::Fast => self.resolved_model_path(),
            LocalBrainProfile::Coder => {
                let coder = self.resolved_coder_model_path();
                if coder.exists() {
                    coder
                } else {
                    self.resolved_model_path()
                }
            }
        }
    }

    /// Hot-swaps GTX 1650 VRAM cleanly between Fast (1.5B) and Coder (3B) brains without OOM.
    /// Returns `Ok(true)` if a VRAM swap occurred, or `Ok(false)` if the target brain was already active.
    pub async fn switch_profile(&self, requested: LocalBrainProfile) -> Result<bool> {
        let effective = if requested == LocalBrainProfile::Coder && !self.has_coder_model() {
            LocalBrainProfile::Fast
        } else {
            requested
        };

        let already_loaded = self
            .loaded_profile
            .lock()
            .map(|g| *g == Some(effective))
            .unwrap_or(false);
        if already_loaded && self.health_check().await {
            if let Ok(mut g) = self.active_profile.lock() {
                *g = effective;
            }
            return Ok(false);
        }

        self.shutdown();
        tokio::time::sleep(Duration::from_millis(180)).await;

        if let Ok(mut g) = self.active_profile.lock() {
            *g = effective;
        }
        self.ensure_started().await?;
        Ok(true)
    }
}
