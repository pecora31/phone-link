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

$startupDir = [Environment]::GetFolderPath("Startup")
$shortcutPath = Join-Path $startupDir "TransFile Receiver.lnk"

$wsh = New-Object -ComObject WScript.Shell
$sc = $wsh.CreateShortcut($shortcutPath)
$sc.TargetPath = $exePath
$sc.WorkingDirectory = Split-Path -Parent $exePath
$sc.Description = "TransFile Windows Receiver"
$sc.Save()

Write-Host "Installed startup shortcut at: $shortcutPath"
