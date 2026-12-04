$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$rustDir = Join-Path $repoRoot "windows-receiver"
$exePath = Join-Path $rustDir "target\release\transfile-receiver.exe"

if (-not (Test-Path $exePath)) {
    Write-Host "Building release binary with Cargo..."
    Push-Location $rustDir
    cargo build --release
    Pop-Location
}

$wsh = New-Object -ComObject WScript.Shell

$startupDir = [Environment]::GetFolderPath("Startup")
$startupShortcut = Join-Path $startupDir "TransFile.lnk"
$sc1 = $wsh.CreateShortcut($startupShortcut)
$sc1.TargetPath = $exePath
$sc1.Arguments = "--minimized"
$sc1.WorkingDirectory = Split-Path -Parent $exePath
$sc1.IconLocation = "$exePath, 0"
$sc1.Description = "TransFile Receiver"
$sc1.Save()

$desktopDir = [Environment]::GetFolderPath("Desktop")
$desktopShortcut = Join-Path $desktopDir "TransFile.lnk"
$sc2 = $wsh.CreateShortcut($desktopShortcut)
$sc2.TargetPath = $exePath
$sc2.WorkingDirectory = Split-Path -Parent $exePath
$sc2.IconLocation = "$exePath, 0"
$sc2.Description = "TransFile"
$sc2.Save()

Write-Host "Startup shortcut: $startupShortcut"
Write-Host "Desktop shortcut: $desktopShortcut"
