# Phone Link (TransFile)

Send images, videos, files, and text from Android to Windows Clipboard or `Desktop\Phone files`.

## Structure

- `windows-receiver/` — Rust HTTP + UDP discovery server, System Tray, Win32 Clipboard (`CF_UNICODETEXT`, `CF_DIB`, `CF_HDROP`), GitHub self-updater.
- `android-app/` — Kotlin Android client with native Share Sheet targets (`Clipboard` / `Phone files`) and in-app GitHub updater.
- `.github/workflows/` — Automated Android APK, Windows EXE, and GitHub Release builds.

## Windows Setup

1. Allow LAN traffic (Administrator PowerShell):
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\setup-firewall.ps1
   ```
2. Run receiver and open QR pairing page:
   ```powershell
   cd windows-receiver
   cargo run --release -- --pair
   ```
3. Optional auto-start on boot:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\install-startup.ps1
   ```

## Publishing Releases (Auto-Update)

Push a version tag (e.g. `v0.1.1`) or trigger **Release (Windows & Android)** in GitHub Actions to publish `TransFile-OnePlus.apk` and `transfile-receiver.exe`.

- **Windows:** Right-click tray icon -> **Check update**.
- **Android:** Tap **Update** in the app.
- Note: Private repos require a `github_token` in `%APPDATA%\TransFile\config.json` (PC) or fallback to browser login on GitHub Releases; making the repo public enables zero-config updates on both devices.
