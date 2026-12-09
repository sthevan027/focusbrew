#Requires -Version 5.0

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
$scriptArgs = $args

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

function Request-Admin {
    param([string]$Message)
    if (-not ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole] "Administrator")) {
        Write-Host "`n$Message requires administrator privileges." -ForegroundColor Yellow
        Write-Host "Re-running with elevation..." -ForegroundColor Yellow
        Start-Process powershell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" $scriptArgs" -Verb RunAs
        exit
    }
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
    Write-Info "Installing Rust 1.100.0 via rustup..."
    $rustupPath = "$env:TEMP\rustup-init.exe"
    Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile $rustupPath
    & $rustupPath -y --default-toolchain "1.100.0" --profile minimal
    $env:Path += ";$env:USERPROFILE\.cargo\bin"
    Write-Success "Rust 1.100.0 installed"
    Write-Info "Run 'rustc --version' in a new terminal to verify"
}

# 2. Node.js & npm (required for Bun)
Write-Header "2. Checking Node.js & npm"
if (Test-CommandExists "node" -and (Test-CommandExists "npm")) {
    $nodeVersion = & node --version
    Write-Success "Node.js already installed: $nodeVersion"
} else {
    Write-Info "Installing Node.js via winget..."
    & winget install --id OpenJS.NodeJS -e --silent --accept-source-agreements --accept-package-agreements

    # Refresh PATH for current session
    $env:Path = [System.Environment]::GetEnvironmentVariable("Path","Machine") + ";" + [System.Environment]::GetEnvironmentVariable("Path","User")

    if (Test-CommandExists "node") {
        Write-Success "Node.js installed"
    } else {
        throw "Failed to install Node.js or it's not in PATH. Please install manually."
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
        Write-Info "Installing Bun 1.4.5..."
        Invoke-WebRequest -Uri "https://bun.sh/install.ps1" -OutFile "$env:TEMP\bun-install.ps1"
        & "$env:TEMP\bun-install.ps1" -Version "1.4.5"
        Write-Success "Bun 1.4.5 installed"
    }
} else {
    Write-Info "Installing Bun 1.4.5 via official installer..."
    Invoke-WebRequest -Uri "https://bun.sh/install.ps1" -OutFile "$env:TEMP\bun-install.ps1"
    & "$env:TEMP\bun-install.ps1" -Version "1.4.5"
    Write-Success "Bun 1.4.5 installed"
    Write-Info "Run 'bun --version' in a new terminal to verify"
}

# 4. Visual Studio Build Tools with C++ Workload
Write-Header "4. Checking Visual Studio Build Tools"

# Use vswhere to detect C++ tools
$vswherePath = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswherePath)) {
    # Try 64-bit alternative path
    $vswherePath = "$env:ProgramFiles\Microsoft Visual Studio\Installer\vswhere.exe"
}

$hasCppTools = $false
if (Test-Path $vswherePath) {
    $instances = & $vswherePath -products "*" -requires "Microsoft.VisualStudio.Component.VC.Tools.x86.x64" -format json | ConvertFrom-Json
    if ($instances -and $instances.Count -gt 0) {
        $hasCppTools = $true
        $instance = $instances | Select-Object -First 1
        Write-Success "Visual Studio with C++ tools found: $($instance.displayName)"
    }
}

if (-not $hasCppTools) {
    Request-Admin "Visual Studio Build Tools installation"

    Write-Info "Installing Visual Studio Build Tools 2022 with C++ workload..."
    Write-Info "(This may take several minutes...)"

    $vsBootstrapper = "$env:TEMP\vs_buildtools.exe"
    $vsUrl = "https://aka.ms/vs/17/release/vs_buildtools.exe"

    Invoke-WebRequest -Uri $vsUrl -OutFile $vsBootstrapper -UseBasicParsing

    $exitCode = (Start-Process $vsBootstrapper -ArgumentList `
        "--norestart", `
        "--wait", `
        "--add", "Microsoft.VisualStudio.Workload.VCTools", `
        "--add", "Microsoft.VisualStudio.Component.VC.CMake.Project", `
        "--includeRecommended" `
        -Wait -PassThru -NoNewWindow).ExitCode

    if ($exitCode -eq 0 -or $exitCode -eq 3010) {
        Write-Success "Visual Studio Build Tools installed"
        if ($exitCode -eq 3010) {
            Write-Info "A system restart is recommended to complete installation"
        }
    } else {
        throw "Visual Studio Build Tools installation failed with exit code $exitCode"
    }
}

# 5. WebView2 Runtime
if (-not $SkipWebView2Check) {
    Write-Header "5. Checking WebView2 Runtime"

    $webview2Found = $false
    $webview2Version = $null

    $regPaths = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    )

    foreach ($path in $regPaths) {
        if (Test-Path $path) {
            try {
                $pv = (Get-ItemProperty $path -Name "pv" -ErrorAction SilentlyContinue).pv
                if ($pv -and $pv -ne "0.0.0.0") {
                    $webview2Found = $true
                    $webview2Version = $pv
                    break
                }
            } catch {}
        }
    }

    if ($webview2Found) {
        Write-Success "WebView2 Runtime installed: $webview2Version"
    } else {
        Write-Host "⚠ WebView2 Runtime not detected." -ForegroundColor Yellow
        Write-Info "Download from: https://developer.microsoft.com/en-us/microsoft-edge/webview2/"
        Write-Info "Windows Update often installs it automatically"
    }
}

Write-Header "Setup Complete"
Write-Host @"
Your environment is ready for FocusBrew development.

Next steps:
  1. Close and reopen your terminal to refresh PATH
  2. Run 'bun install' to install dependencies
  3. Run 'bun run tauri dev' to start development server
  4. For the Activity Tracker service, see README.md

If you encounter any issues:
  - Verify rustc, bun, and npm are in your PATH: Get-Command rustc, bun, npm
  - Ensure Visual Studio Build Tools C++ workload is fully installed
  - Restart your computer if VS installation exited with code 3010
"@ -ForegroundColor Green
