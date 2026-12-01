use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use std::io::{self, Write};
use std::path::Path;
use zero_core::ZeroConfig;
use zero_llm_local::LocalGpuBackend;

pub(crate) async fn cmd_setup(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
    let model_path = local.resolved_model_path();
    let bin_path = local.resolved_server_binary();

    if let Some(p) = model_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    if let Some(p) = bin_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;

    // 1. Download official Qwen2.5-1.5B-Instruct Q4_K_M GGUF (~1.12 GB)
    if !model_path.exists() {
        let model_url = "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf";
        println!("Downloading Qwen2.5-1.5B-Instruct (Q4_K_M, ~1.12 GB)...");
        download_file(&client, model_url, &model_path).await?;
        println!("Saved model to {}", model_path.display());
    } else {
        println!("Model already present: {}", model_path.display());
    }

    // 2. Download latest official Windows Vulkan llama.cpp release into bin/
    if !bin_path.exists() {
        println!("Fetching latest lightweight Windows Vulkan llama.cpp release metadata...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
            .send()
            .await
            .context("Failed to query GitHub releases for llama.cpp")?
            .error_for_status()?
            .json()
            .await?;

        let asset_url = releases
            .as_array()
            .context("Expected releases array from GitHub API")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?;
                let url = a.get("browser_download_url")?.as_str()?;
                if name.contains("bin-win-vulkan-x64") && name.ends_with(".zip") {
                    Some((name.to_string(), url.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not find bin-win-vulkan-x64 release zip in recent llama.cpp releases")?;

        let zip_path = bin_path.parent().unwrap().join(&asset_url.0);
        println!("Downloading {}...", asset_url.0);
        download_file(&client, &asset_url.1, &zip_path).await?;

        println!(
            "Extracting Vulkan GPU runtime into {}...",
            bin_path.parent().unwrap().display()
        );
        let status = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                    zip_path.display(),
                    bin_path.parent().unwrap().display()
                ),
            ])
            .status()
            .context("Failed to extract runtime zip via PowerShell")?;

        if !status.success() {
            bail!("Failed to extract {}", zip_path.display());
        }
        let _ = std::fs::remove_file(&zip_path);
        println!("GPU runtime ready at {}", bin_path.display());
    } else {
        println!("GPU runtime already present: {}", bin_path.display());
    }

    println!("\nSetup complete! Next, run `zero eval --live` to verify GTX 1650 VRAM & speed.");
    Ok(())
}

pub(crate) async fn cmd_setup_coder(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
    let coder_path = local.resolved_coder_model_path();
    if let Some(p) = coder_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    if coder_path.exists() {
        println!("Coder model already present: {}", coder_path.display());
        return Ok(());
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;
    let url = "https://huggingface.co/Qwen/Qwen2.5-Coder-3B-Instruct-GGUF/resolve/main/qwen2.5-coder-3b-instruct-q4_k_m.gguf";
    println!(
        "Downloading Qwen2.5-Coder-3B-Instruct (Q4_K_M, ~1.93 GB) for GTX 1650 Coder Mode..."
    );
    download_file(&client, url, &coder_path).await?;
    println!("\nCoder model ready at {}!", coder_path.display());
    println!(
        "Say 'Hey Zero, coder mode' or ask Zero to build code in VS Code to hot-swap automatically."
    );
    Ok(())
}

pub(crate) async fn download_file(client: &reqwest::Client, url: &str, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("download");
    let resp = client.get(url).send().await?.error_for_status()?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&tmp)?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_pct: u64 = 101;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        file.write_all(&bytes)?;
        downloaded += bytes.len() as u64;
        if total > 0 {
            let pct = (downloaded * 100) / total;
            if pct != last_pct && (pct % 5 == 0 || pct == 100) {
                last_pct = pct;
                print!(
                    "\r  {pct:3}% ({:.1} / {:.1} MB)",
                    downloaded as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                );
                let _ = io::stdout().flush();
            }
        }
    }
    println!();
    file.flush()?;
    drop(file);
    std::fs::rename(&tmp, dest)?;
    Ok(())
}
