<#
.SYNOPSIS
    Cleanly uninstalls Zero AI shortcuts, background processes, and optionally downloaded models/binaries.
    Preserves your lifelong memory (`knowledge/` and `data/`) unless `-PurgeData` is explicitly passed.
.EXAMPLE
    .\Uninstall-Zero.ps1
    .\Uninstall-Zero.ps1 -RemoveModels
    .\Uninstall-Zero.ps1 -RemoveModels -PurgeData
#>
[CmdletBinding()]
param(
    [switch]$RemoveModels,
    [switch]$PurgeData
)

$ErrorActionPreference = "SilentlyContinue"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path

Write-Host "`n=== ZERO AI UNINSTALLER ===" -ForegroundColor Cyan

# 1. Stop running Zero & managed worker processes cleanly
foreach ($procName in @("zero", "llama-server", "whisper-server", "piper")) {
    $procs = Get-Process -Name $procName -ErrorAction SilentlyContinue
    if ($procs) {
        $procs | Stop-Process -Force -ErrorAction SilentlyContinue
        Write-Host "  Stopped running process: $procName" -ForegroundColor Yellow
    }
}

# 2. Remove Desktop & Startup shortcuts
$desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "Zero AI.lnk"
$startupLnk = Join-Path ([Environment]::GetFolderPath("Startup")) "Zero AI.lnk"
foreach ($lnk in @($desktopLnk, $startupLnk)) {
    if (Test-Path $lnk) {
        Remove-Item $lnk -Force
        Write-Host "  Removed shortcut: $lnk" -ForegroundColor Green
    }
}

# 3. Optional model & runtime cleanup
if ($RemoveModels) {
    foreach ($dir in @("models", "bin")) {
        $p = Join-Path $Root $dir
        if (Test-Path $p) {
            Remove-Item $p -Recurse -Force
            Write-Host "  Removed downloaded runtimes/models: $p" -ForegroundColor Yellow
        }
    }
} else {
    Write-Host "  Kept models/ and bin/ (pass -RemoveModels to free ~3.5 GB disk space)." -ForegroundColor Gray
}

# 4. Optional lifelong memory purge
if ($PurgeData) {
    foreach ($dir in @("data", "knowledge", "scratch")) {
        $p = Join-Path $Root $dir
        if (Test-Path $p) {
            Remove-Item $p -Recurse -Force
            Write-Host "  Purged local memory folder: $p" -ForegroundColor Red
        }
    }
} else {
    Write-Host "  Preserved your personal memory in knowledge/ and data/ (pass -PurgeData to delete)." -ForegroundColor Green
}

Write-Host "=== UNINSTALL COMPLETE ===`n" -ForegroundColor Cyan
