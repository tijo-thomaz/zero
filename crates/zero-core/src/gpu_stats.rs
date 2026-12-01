use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuTelemetry {
    pub name: String,
    pub vram_used_mib: u64,
    pub vram_total_mib: u64,
    pub utilization_pct: u32,
    pub temp_c: u32,
}

impl GpuTelemetry {
    pub fn vram_free_mib(&self) -> u64 {
        self.vram_total_mib.saturating_sub(self.vram_used_mib)
    }

    pub fn summary_line(&self) -> String {
        format!(
            "{} | VRAM: {} / {} MiB ({} MiB free) | Util: {}% | Temp: {}°C",
            self.name,
            self.vram_used_mib,
            self.vram_total_mib,
            self.vram_free_mib(),
            self.utilization_pct,
            self.temp_c
        )
    }
}

/// Queries live NVIDIA GPU stats via `nvidia-smi`. Returns `None` if unavailable.
pub fn query_gpu_telemetry() -> Option<GpuTelemetry> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().next()?.trim();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.len() < 5 {
        return None;
    }

    Some(GpuTelemetry {
        name: parts[0].to_string(),
        vram_used_mib: parts[1].parse().ok()?,
        vram_total_mib: parts[2].parse().ok()?,
        utilization_pct: parts[3].parse().ok()?,
        temp_c: parts[4].parse().ok()?,
    })
}
