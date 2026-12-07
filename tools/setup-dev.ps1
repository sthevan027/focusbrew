#Requires -Version 5.0
#Requires -RunAsAdministrator

<#
.SYNOPSIS
    Set up a Windows development environment for FocusBrew.
.DESCRIPTION
    Installs or verifies Rust, Visual Studio Build Tools with C++ workload,
    Bun, and WebView2 runtime. Idempotent: skips already-installed components.
.PARAMETER SkipWebView2Check
    If set, skip WebView2 verification. Useful for headless systems.
#>

param(
    [switch]$SkipWebView2Check
)

$ErrorActionPreference = "Stop"

function Write-Header {
    param([string]$Message)
    Write-Host "`n$Message" -ForegroundColor Cyan
    Write-Host ("=" * $Message.Length) -ForegroundColor Cyan
}

function Write-Success {
    param([string]$Message)
    Write-Host "✓ $Message" -ForegroundColor Green
}

function Write-Info {
    param([string]$Message)
    Write-Host "  $Message" -ForegroundColor Gray
}

function Test-CommandExists {
    param([string]$Command)
    $null = Get-Command $Command -ErrorAction SilentlyContinue
    return $?
}

# Main setup
Write-Header "FocusBrew Development Environment Setup"

# 1. Rust & Rustup
Write-Header "1. Checking Rust & Rustup"
if (Test-CommandExists "rustc") {
    $version = & rustc --version
    Write-Success "Rust already installed: $version"
    Write-Info "To update: rustup update"
} else {
    Write-Info "Installing Rust via rustup..."
    $rustupPath = "$env:TEMP\rustup-init.exe"
    Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile $rustupPath
    & $rustupPath -y --default-toolchain "1.100.0" --profile minimal
    $env:Path += ";$env:USERPROFILE\.cargo\bin"
    Write-Success "Rust installed"
    Write-Info "Run 'rustc --version' in a new terminal to verify"
}

# 2. Visual Studio Build Tools with C++ Workload
Write-Header "2. Checking Visual Studio Build Tools"
$vsPath = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\MSBuild.exe"
if (Test-Path $vsPath) {
    Write-Success "Visual Studio Build Tools already installed"
    Write-Info "Location: $vsPath"
} else {
    Write-Info "Installing Visual Studio Build Tools 2022 with C++ workload..."
    Write-Info "(This may take several minutes...)"

    $vsBootstrapper = "$env:TEMP\vs_buildtools.exe"
    $vsUrl = "https://aka.ms/vs/17/release/vs_buildtools.exe"

    Invoke-WebRequest -Uri $vsUrl -OutFile $vsBootstrapper

    & $vsBootstrapper `
        --norestart `
        --wait `
        --add "Microsoft.VisualStudio.Workload.VCTools" `
        --add "Microsoft.VisualStudio.Component.VC.CMake.Project" `
        --includeRecommended

    if ($LASTEXITCODE -eq 0 -or $LASTEXITCODE -eq 3010) {
        Write-Success "Visual Studio Build Tools installed"
        Write-Info "A system restart may be required for full functionality"
    } else {
        Write-Host "Visual Studio installation exited with code $LASTEXITCODE" -ForegroundColor Yellow
    }
}

# 3. Bun
Write-Header "3. Checking Bun"
if (Test-CommandExists "bun") {
    $version = & bun --version
    if ($version -eq "1.4.5") {
        Write-Success "Bun 1.4.5 already installed"
    } else {
        Write-Info "Bun $version installed, but 1.4.5 required"
        Write-Info "Installing Bun 1.4.5 via npm..."
        npm install -g bun@1.4.5
        Write-Success "Bun 1.4.5 installed"
    }
} else {
    Write-Info "Installing Bun 1.4.5..."
    npm install -g bun@1.4.5
    $env:Path += ";$env:APPDATA\npm"
    Write-Success "Bun 1.4.5 installed"
    Write-Info "Run 'bun --version' in a new terminal to verify"
}

# 4. WebView2 Runtime
if (-not $SkipWebView2Check) {
    Write-Header "4. Checking WebView2 Runtime"
    $webview2Path = @(
        "HKCU:\Software\Microsoft\Edge\IEExePath",
        "HKLM:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}\pv"
    )

    $webview2Found = $false
    foreach ($path in $webview2Path) {
        if (Test-Path $path) {
            $webview2Found = $true
            break
        }
    }

    if ($webview2Found) {
        Write-Success "WebView2 Runtime already installed"
    } else {
        Write-Info "WebView2 Runtime not detected."
        Write-Info "Download it from: https://developer.microsoft.com/en-us/microsoft-edge/webview2/"
        Write-Info "(Windows Update often installs it automatically)"
    }
}

Write-Header "Setup Complete"
Write-Host @"
Your environment is ready for FocusBrew development.

Next steps:
  1. Run 'bun install' to install dependencies
  2. Run 'bun run tauri dev' to start development server
  3. For the Activity Tracker service, see README.md

If you encounter any issues:
  - Restart your terminal or computer to apply path changes
  - Check that rustc, bun, and npm are in your PATH
  - Ensure Visual Studio Build Tools C++ workload is fully installed
"@ -ForegroundColor Green
