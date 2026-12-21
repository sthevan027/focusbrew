<#
.SYNOPSIS
    Installs, updates over and uninstalls the focusbrew installer with the tracker running.
    ONLY for the CI runner (a throwaway VM). It refuses to run anywhere else.

.DESCRIPTION
    What it checks:
      1. a leftover from the old manual install (Run key + copy in \bin) is removed;
      2. the install puts focusbrew-tracker.exe next to focusbrew.exe, and the tracker answers
         on 127.0.0.1:8765 started the way the app starts it;
      3. closing the tracker's stdin (what the app does on exit) stops it;
      4. an update over a running tracker works and leaves activity.db readable;
      5. the uninstall with the tracker running leaves no process, no Run key and no tracker file,
         and keeps activity.db;
      6. with -ExpectedThumbprint: the installer and both installed executables carry a
         signature from that certificate.
    The app itself is not started: it is a window, and the tracker's lifecycle in the app is
    covered by the unit tests of src-tauri/src/tracker_service.rs.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [string]$ExpectedThumbprint
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'installer-smoke.ps1 only runs on the CI runner (GITHUB_ACTIONS=true).' }

$dir = Join-Path $env:LOCALAPPDATA 'focusbrew'
$app = Join-Path $dir 'focusbrew.exe'
$tracker = Join-Path $dir 'focusbrew-tracker.exe'
$db = Join-Path $dir 'activity.db'
$oldBin = Join-Path $dir 'bin'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$checks = New-Object System.Collections.Generic.List[string]

function Pass([string]$what) { $checks.Add($what); Write-Host "ok  $what" }
function Fail([string]$what) { Write-Host "FAIL $what"; throw $what }
function Assert([bool]$condition, [string]$what) { if ($condition) { Pass $what } else { Fail $what } }

function Install-Setup {
    $p = Start-Process -FilePath $Installer -ArgumentList '/S' -PassThru -Wait
    if ($p.ExitCode -ne 0) { Fail "installer exit code $($p.ExitCode)" }
}

function Get-Tracker { Get-Process -Name 'focusbrew-tracker' -ErrorAction SilentlyContinue }

function Start-Tracker {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $tracker
    $info.Arguments = '--exit-with-parent'
    $info.WorkingDirectory = $dir
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    for ($i = 0; $i -lt 40; $i++) {
        try {
            $health = Invoke-RestMethod -Uri 'http://127.0.0.1:8765/api/health' -TimeoutSec 2
            if ($health.status -eq 'ok') { return $process }
        } catch { Start-Sleep -Milliseconds 500 }
    }
    Fail 'the tracker did not answer on 127.0.0.1:8765'
}

function Wait-Gone([string]$what, [scriptblock]$gone, [int]$seconds = 30) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) { if (& $gone) { Pass $what; return }; Start-Sleep -Milliseconds 300 }
    Fail $what
}

function Check-Signature([string]$path) {
    $sig = Get-AuthenticodeSignature -FilePath $path
    Write-Host "    $([IO.Path]::GetFileName($path)): $($sig.Status) $($sig.SignerCertificate.Thumbprint)"
    Assert ($null -ne $sig.SignerCertificate -and $sig.SignerCertificate.Thumbprint -eq $ExpectedThumbprint) "signed with the expected certificate: $([IO.Path]::GetFileName($path))"
    Assert ($sig.Status -ne 'HashMismatch') "signature matches the file: $([IO.Path]::GetFileName($path))"
}

# 1. Leftovers of the old manual install.
New-Item -ItemType Directory -Force -Path $oldBin | Out-Null
Set-Content -Path (Join-Path $oldBin 'focusbrew-tracker.exe') -Value 'old copy'
New-ItemProperty -Path $runKey -Name 'FocusbrewTracker' -Value "`"$oldBin\focusbrew-tracker.exe`"" -PropertyType String -Force | Out-Null

# 2. Install.
Install-Setup
Assert (Test-Path $app) 'focusbrew.exe was installed'
Assert (Test-Path $tracker) 'focusbrew-tracker.exe was installed next to the app'
Assert (-not (Test-Path (Join-Path $oldBin 'focusbrew-tracker.exe'))) 'the old copy in \bin was removed'
Assert ($null -eq (Get-ItemProperty -Path $runKey -Name 'FocusbrewTracker' -ErrorAction SilentlyContinue)) 'the old FocusbrewTracker Run key was removed'
if ($ExpectedThumbprint) {
    Check-Signature $Installer
    Check-Signature $app
    Check-Signature $tracker
}

# 3. The tracker runs from the install folder and stops when its stdin closes.
$process = Start-Tracker
Assert ($process.MainModule.FileName -ieq $tracker) 'the tracker runs from the install folder'
Assert (Test-Path $db) 'activity.db was created'
$process.StandardInput.Close()
Wait-Gone 'closing stdin stops the tracker' { -not (Get-Tracker) } 15
$header = [System.IO.File]::ReadAllBytes($db)[0..14]
Assert ([System.Text.Encoding]::ASCII.GetString($header) -eq 'SQLite format 3') 'activity.db is a SQLite file'
$size = (Get-Item $db).Length

# 4. Update over a running tracker.
$process = Start-Tracker
Install-Setup
Assert (-not (Get-Tracker)) 'the update stopped the running tracker'
Assert (Test-Path $tracker) 'the tracker is installed again after the update'
Assert ((Get-Item $db).Length -ge $size) 'activity.db survived the update'

# 5. Uninstall with the tracker running.
$process = Start-Tracker
$uninstaller = Join-Path $dir 'uninstall.exe'
Assert (Test-Path $uninstaller) 'the uninstaller exists'
Start-Process -FilePath $uninstaller -ArgumentList '/S' | Out-Null
Wait-Gone 'the uninstall stopped the tracker' { -not (Get-Tracker) }
Wait-Gone 'the tracker file was removed' { -not (Test-Path $tracker) }
Wait-Gone 'the app file was removed' { -not (Test-Path $app) }
Assert ($null -eq (Get-ItemProperty -Path $runKey -Name 'FocusbrewTracker' -ErrorAction SilentlyContinue)) 'no FocusbrewTracker Run key after the uninstall'
Assert ($null -eq (Get-ItemProperty -Path $runKey -Name 'focusbrew' -ErrorAction SilentlyContinue)) 'no focusbrew Run key after the uninstall'
Assert (Test-Path $db) 'activity.db was kept by the uninstall'
Assert (-not (Get-Tracker)) 'no focusbrew-tracker process is left'

Write-Host "`n$($checks.Count) checks passed."
