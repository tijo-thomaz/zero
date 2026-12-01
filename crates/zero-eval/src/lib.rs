mod live;
mod suites;

pub use live::{run_live_gpu_evals, run_live_voice_evals};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalCaseResult {
    pub suite: String,
    pub name: String,
    pub passed: bool,
    pub metric: String,
    pub threshold: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub results: Vec<EvalCaseResult>,
}

impl EvalReport {
    pub fn total(&self) -> usize {
        self.results.len()
    }

    pub fn passed(&self) -> usize {
        self.results.iter().filter(|r| r.passed).count()
    }

    pub fn all_passed(&self) -> bool {
        self.results.iter().all(|r| r.passed)
    }

    pub fn print_scorecard(&self) {
        println!("\n==================== ZERO EDD SCORECARD ====================");
        for r in &self.results {
            let badge = if r.passed { "PASS" } else { "FAIL" };
            println!(
                "[{badge}] {:<14} | {:<32} | {} (req: {})",
                r.suite, r.name, r.metric, r.threshold
            );
            if !r.passed || !r.detail.is_empty() {
                println!("       -> {}", r.detail);
            }
        }
        println!("------------------------------------------------------------");
        println!(
            "TOTAL: {}/{} passed ({:.1}%)",
            self.passed(),
            self.total(),
            if self.total() == 0 {
                100.0
            } else {
                (self.passed() as f64 / self.total() as f64) * 100.0
            }
        );
        println!("============================================================\n");
    }
}

/// Runs all 33 deterministic offline EDD evaluations covering routing, streaming, voice DSP/VAD/wake,
/// lifelong SQLite FTS5 RAG, tiered OS/terminal/code safety, Dual-Brain VRAM profiles, Terminal Vim,
/// Zero Space, and automated ≤ 400 LOC/file architecture hygiene.
pub fn run_offline_evals() -> EvalReport {
    let mut results = Vec::new();
    results.extend(suites::router_core::run_all());
    results.extend(suites::voice::run_all());
    results.extend(suites::memory_tools::run_all());
    results.extend(suites::hud_terminal::run_all());
    results.extend(suites::vscode_dual_brain::run_all());
    results.extend(suites::vim_and_hygiene::run_all());
    EvalReport { results }
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.chars().count() <= max {
        clean
    } else {
        format!("{}...", clean.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_edd_suite_must_pass_100_percent() {
        let report = run_offline_evals();
        report.print_scorecard();
        assert!(
            report.all_passed(),
            "Offline EDD suite failed: {}/{} passed",
            report.passed(),
            report.total()
        );
    }
}
