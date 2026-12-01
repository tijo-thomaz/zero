<#
.SYNOPSIS
    Zero AI — One-Click Windows 11 Installer & Environment Setup
.DESCRIPTION
    Checks GPU/VRAM & prerequisites, creates portable zero.toml from template,
    builds release zero.exe (if needed), downloads Vulkan LLM + CPU Voice +
    optional Qwen2.5-Coder-3B weights, runs the 28-check EDD health suite,
    and optionally creates a Windows Desktop shortcut.
.EXAMPLE
    .\Install-Zero.ps1
    .\Install-Zero.ps1 -WithCoder -CreateDesktopShortcut -NonInteractive
#>
[CmdletBinding()]
param(
    [switch]$WithCoder,
    [switch]$SkipModels,
    [switch]$Rebuild,
    [switch]$CreateDesktopShortcut,
    [switch]$AddToStartup,
    [switch]$NonInteractive
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $Root

function Write-Banner($msg) {
    Write-Host ""
    Write-Host "============================================================" -ForegroundColor Cyan
    Write-Host "  $msg" -ForegroundColor White
    Write-Host "============================================================" -ForegroundColor Cyan
}

function Write-Step($num, $msg) {
    Write-Host "`n[$num] $msg" -ForegroundColor Yellow
}

Write-Banner "ZERO AI — WINDOWS INSTALLER (GTX 1650 / LOCAL GPU + CPU VOICE)"
Write-Host "Install Directory : $Root" -ForegroundColor Gray

# 1. Hardware & Prerequisite Telemetry
Write-Step "1/6" "Checking GPU, VRAM, and toolchain..."
$nvidiaSmi = Get-Command "nvidia-smi" -ErrorAction SilentlyContinue
if ($nvidiaSmi) {
    $gpuLine = & nvidia-smi --query-gpu=name,memory.total,memory.free --format=csv,noheader 2>$null
    if ($gpuLine) {
        Write-Host "  GPU Detected    : $gpuLine" -ForegroundColor Green
    }
} else {
    Write-Host "  GPU Note        : nvidia-smi not found (Vulkan will use available GPU or fallback)." -ForegroundColor DarkYellow
}

$vscodeCmd = Get-Command "code.cmd" -ErrorAction SilentlyContinue
if ($vscodeCmd) {
    Write-Host "  VS Code CLI     : READY ($($vscodeCmd.Source))" -ForegroundColor Green
} else {
    Write-Host "  VS Code CLI     : Optional (install VS Code to enable voice coding bridge)" -ForegroundColor DarkGray
}

$claudeCmd = Get-Command "claude" -ErrorAction SilentlyContinue
if ($claudeCmd) {
    Write-Host "  Claude Scout    : READY (optional on-demand `zero sync-updates`)" -ForegroundColor Green
} else {
    Write-Host "  Claude Scout    : Optional (Zero runs 100% locally at `$0 without Claude)" -ForegroundColor DarkGray
}

# 2. Ensure folders & portable zero.toml
Write-Step "2/6" "Preparing workspace directories and zero.toml..."
foreach ($dir in @("bin", "models", "data", "knowledge", "scratch")) {
    $p = Join-Path $Root $dir
    if (-not (Test-Path $p)) {
        New-Item -ItemType Directory -Path $p -Force | Out-Null
    }
}

$configPath = Join-Path $Root "zero.toml"
$exampleConfigPath = Join-Path $Root "zero.example.toml"
if (-not (Test-Path $configPath)) {
    if (Test-Path $exampleConfigPath) {
        Copy-Item $exampleConfigPath $configPath
        Write-Host "  Created zero.toml from zero.example.toml" -ForegroundColor Green
    } else {
        Write-Host "  zero.toml will use built-in defaults." -ForegroundColor DarkYellow
    }
} else {
    Write-Host "  Existing zero.toml preserved." -ForegroundColor Green
}

# 3. Build Release Binary if missing or -Rebuild specified
Write-Step "3/6" "Checking Zero release executable..."
$exePath = Join-Path $Root "target\release\zero.exe"
$needBuild = $Rebuild -or (-not (Test-Path $exePath))
if ($needBuild) {
    $cargo = Get-Command "cargo" -ErrorAction SilentlyContinue
    if (-not $cargo) {
        Write-Host "  ERROR: Rust toolchain (cargo) not found!" -ForegroundColor Red
        Write-Host "  Install Rust first:  winget install Rustlang.Rustup" -ForegroundColor White
        Write-Host "  Then reopen terminal and re-run .\Install-Zero.bat" -ForegroundColor White
        exit 1
    }
    Write-Host "  Compiling optimized release binary (cargo build --release)..." -ForegroundColor Cyan
    & cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed with exit code $LASTEXITCODE"
    }
    Write-Host "  Built $exePath" -ForegroundColor Green
} else {
    Write-Host "  Release binary ready: $exePath" -ForegroundColor Green
}

# 4. Download Local GPU Runtime, CPU Voice Stack & Optional Coder 3B Model
Write-Step "4/6" "Verifying local AI runtimes & models (idempotent)..."
if (-not $SkipModels) {
    & $exePath setup
    if ($LASTEXITCODE -ne 0) { throw "zero setup failed." }

    & $exePath setup-voice
    if ($LASTEXITCODE -ne 0) { throw "zero setup-voice failed." }

    $coderModel = Join-Path $Root "models\qwen2.5-coder-3b-instruct-q4_k_m.gguf"
    if (-not (Test-Path $coderModel)) {
        $installCoder = $WithCoder.IsPresent
        if (-not $installCoder -and -not $NonInteractive) {
            $ans = Read-Host "  Download Qwen2.5-Coder-3B (~1.95 GB) for VRAM Hot-Swap Coder Mode? [Y/n]"
            if ([string]::IsNullOrWhiteSpace($ans) -or $ans.Trim().ToLower().StartsWith("y")) {
                $installCoder = $true
            }
        }
        if ($installCoder) {
            & $exePath setup-coder
            if ($LASTEXITCODE -ne 0) { throw "zero setup-coder failed." }
        } else {
            Write-Host "  Skipped Coder 3B (run `.\target\release\zero.exe setup-coder` anytime later)." -ForegroundColor DarkGray
        }
    } else {
        Write-Host "  Coder 3B model already present: $coderModel" -ForegroundColor Green
    }
} else {
    Write-Host "  Skipping model downloads (-SkipModels)." -ForegroundColor DarkYellow
}

# 5. Run Evaluation-Driven Development (EDD) Scorecard & Audio Check
Write-Step "5/6" "Running Zero EDD Verification Scorecard..."
& $exePath eval
if ($LASTEXITCODE -ne 0) {
    throw "EDD verification failed! Check output above."
}
& $exePath stats

# 6. Create Windows Shortcuts
Write-Step "6/6" "Desktop & Startup shortcuts..."
$makeDesktop = $CreateDesktopShortcut.IsPresent
if (-not $makeDesktop -and -not $NonInteractive) {
    $ans = Read-Host "  Create a 'Zero AI' shortcut on your Windows Desktop? [Y/n]"
    if ([string]::IsNullOrWhiteSpace($ans) -or $ans.Trim().ToLower().StartsWith("y")) {
        $makeDesktop = $true
    }
}

$launcherBat = Join-Path $Root "Start-Zero.bat"
if ($makeDesktop) {
    $desktop = [Environment]::GetFolderPath("Desktop")
    $lnkPath = Join-Path $desktop "Zero AI.lnk"
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut($lnkPath)
    $sc.TargetPath = $launcherBat
    $sc.WorkingDirectory = $Root
    $sc.Description = "Zero — Local GPU Voice AI Co-Founder & VS Code Engineer"
    $sc.Save()
    Write-Host "  Created Desktop shortcut: $lnkPath" -ForegroundColor Green
}

if ($AddToStartup) {
    $startup = [Environment]::GetFolderPath("Startup")
    $startupLnk = Join-Path $startup "Zero AI.lnk"
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut($startupLnk)
    $sc.TargetPath = $launcherBat
    $sc.WorkingDirectory = $Root
    $sc.Description = "Launch Zero AI on Windows login"
    $sc.Save()
    Write-Host "  Added Windows Startup shortcut: $startupLnk" -ForegroundColor Green
}

Write-Banner "ZERO INSTALLATION COMPLETE!"
Write-Host "  Launch Voice + Floating GPU Orb : Double-click Start-Zero.bat (or Desktop 'Zero AI')" -ForegroundColor White
Write-Host "  List Audio Devices              : .\target\release\zero.exe devices" -ForegroundColor Gray
Write-Host "  Interactive Terminal Chat       : .\target\release\zero.exe chat" -ForegroundColor Gray
Write-Host "  Upgrade Memory (Lean Claude)    : .\target\release\zero.exe sync-updates" -ForegroundColor Gray
Write-Host "  Uninstall                       : .\Uninstall-Zero.ps1" -ForegroundColor Gray
Write-Host ""
