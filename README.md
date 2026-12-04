# Phone Link (TransFile)

Send images, videos, files, and text from Android to Windows Clipboard or `Desktop\Phone files`.

## Structure

- `windows-receiver/` — Rust HTTP + UDP discovery server, System Tray, Win32 Clipboard (`CF_UNICODETEXT`, `CF_DIB`, `CF_HDROP`).
- `android-app/` — Kotlin Android client with native Share Sheet targets (`Clipboard` / `Phone files`).
- `.github/workflows/` — Automated Android APK and Windows EXE builds.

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

## Android Setup

Download `TransFile-OnePlus.apk` from GitHub Actions (`Build Android APK (OnePlus)`), install on Android, tap **Scan QR**, and share any media/file directly via the system Share Sheet.
