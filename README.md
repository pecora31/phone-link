# TransFile — Gửi tệp từ OnePlus lên Windows Clipboard & Desktop\Phone files

Hệ thống gồm 2 phần:
1. **`windows-receiver/` (Rust):** HTTP server + UDP discovery + System Tray + Win32 Clipboard engine (`CF_UNICODETEXT`, `CF_DIB` ảnh dán trực tiếp, `CF_HDROP` dán file/video) + lưu tệp vào `Desktop\Phone files`.
2. **`android-app/` (Kotlin Android):** App cho OnePlus, tích hợp sẵn 2 lựa chọn ngay trong menu **Chia sẻ (Share)**:
   - **PC Clipboard (Ctrl+V)** — đẩy thẳng vào Clipboard máy Windows.
   - **PC Phone files** — lưu thẳng vào `Desktop\Phone files`.
   Build file `.apk` tự động bằng **GitHub Actions**.

---

## 1. Chạy phía Windows (Rust)

### Build & chạy thử:
```powershell
cd windows-receiver
cargo run --release -- --pair
```
* Lần chạy đầu sẽ tự tạo:
  * Thư mục nhận file: `C:\Users\Tran Bao Long\Desktop\Phone files`
  * File cấu hình & token: `%APPDATA%\TransFile\config.json`
  * Trang ghép nối QR Code: `http://127.0.0.1:8787/pair` (chỉ mở được từ chính máy Windows).
* Icon **TransFile** xuất hiện ở khay hệ thống (System Tray) — chuột phải để mở QR ghép nối, mở thư mục `Phone files`, hoặc thoát.

### Mở Firewall (chạy PowerShell bằng quyền Administrator 1 lần):
```powershell
.\scripts\setup-firewall.ps1
```

### Tự khởi động cùng Windows:
```powershell
.\scripts\install-startup.ps1
```

---

## 2. Build & cài APK lên OnePlus bằng GitHub Actions

1. Push repo này lên GitHub:
   ```powershell
   git init
   git add .
   git commit -m "Initial TransFile Windows Rust + Android Kotlin"
   git branch -M main
   git remote add origin <URL-repo-GitHub-của-bạn>
   git push -u origin main
   ```
2. Vào tab **Actions** trên GitHub -> chọn workflow **Build Android APK (OnePlus)** -> tải Artifact **`TransFile-OnePlus-APK`** (`TransFile-OnePlus.apk`).
3. Cài `TransFile-OnePlus.apk` lên máy OnePlus.

---

## 3. Ghép nối & Sử dụng

1. Đảm bảo OnePlus và Windows dùng chung Wi-Fi (hoặc chung mạng **Tailscale** nếu gửi qua 4G).
2. Trên Windows, chuột phải icon **TransFile** ở khay hệ thống -> **Mở mã QR ghép nối điện thoại**.
3. Trên OnePlus, mở app **TransFile** -> bấm **Quét QR ghép nối** -> hướng camera vào mã QR trên màn hình PC.
4. Từ Thư viện ảnh, Trình quản lý tệp, hoặc Trình duyệt trên OnePlus:
   - Chọn ảnh / video / file -> **Chia sẻ (Share)** -> chọn **PC Clipboard (Ctrl+V)** hoặc **PC Phone files**.
   - Trên Windows, nhận thông báo Toast xong là bấm **`Ctrl + V`** dán thẳng vào Zalo, Messenger, Word, File Explorer...
