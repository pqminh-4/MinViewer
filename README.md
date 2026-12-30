<p align="center">
  <img src="public/minviewer-logo.png" alt="MinViewer Logo" width="112" height="112" />
</p>

<h1 align="center">MinViewer — Điều khiển Máy tính Từ xa P2P Không Server</h1>

<p align="center">
  <strong>100% P2P QUIC TLS 1.3 + SPAKE2 Zero-Knowledge • 60 FPS WebCodecs • BLAKE3 File Transfer • Refined Minimalist Studio & Low-Spec Mode</strong>
</p>

---

**MinViewer** is an open-source (MIT) serverless peer-to-peer (P2P) remote desktop application for Windows built with **Rust** and **Tauri v2**. It provides end-to-end encrypted screen sharing (`QUIC TLS 1.3` + `SPAKE2`), multi-monitor mouse/keyboard control, parallel `BLAKE3`-verified file transfers, clipboard synchronization, system audio streaming, and an optional Windows UAC service—without requiring central relay infrastructure.

**MinViewer** là phần mềm điều khiển máy tính từ xa hiệu năng cao kết hợp sự đơn giản trực quan của **UltraViewer**, bộ công cụ chuyên nghiệp của **TeamViewer**, và kiến trúc lõi gốc **Rust + Tauri v2** như **RustDesk**, hoạt động **100% P2P không cần thuê hay vận hành máy chủ trung gian**.

## Kiến trúc Cốt lõi

- **`crates/mv-protocol`**: Định danh **Partner ID 9 chữ số** (có chữ số kiểm tra Luhn chống nhập nhầm), dẫn xuất khe mã hóa `Argon2id` + `ChaCha20-Poly1305`, xác thực mật khẩu hai chiều **SPAKE2 (RFC 9382 trên Ristretto255)** gắn kết khóa kênh TLS 1.3 và giao thức phân luồng nhị phân `postcard`.
- **`crates/mv-net`**: Kết nối **QUIC P2P (`iroh`)** kết hợp tự động phát hiện thiết bị trong **LAN (UDP Multicast/Broadcast)**, tra cứu khe mã hóa **BEP-44 trên mạng BitTorrent Mainline DHT toàn cầu** và bộ chẩn đoán **Public STUN NAT Probe**.
- **`crates/mv-capture`**: Chụp màn hình phần cứng **DXGI Desktop Duplication API** (tự động chuyển sang **GDI BitBlt** trên máy ảo / chế độ ghép đa màn hình) và tách riêng con trỏ chuột phần cứng RGBA 120Hz.
- **`crates/mv-codec`**: Bộ mã hóa hình ảnh kép gồm **4:4:4 Crisp Dirty-Tiles** (siêu nét cho văn bản/lập trình, 0 Kbps khi màn hình đứng yên) và **H.264 Annex-B Low-Latency (`openh264`)** kèm điều tiết băng thông thích ứng (ABR).
- **`crates/mv-input`**: Điều khiển chuột đa màn hình chuẩn DPI (`MOUSEEVENTF_VIRTUALDESK`), bàn phím theo **Physical ScanCode** (tương thích bộ gõ Tiếng Việt Unikey/EVKey) và tự động bám theo Desktop `Winlogon` khi hiện hộp thoại UAC.
- **`crates/mv-audio`**: Thu âm thanh hệ thống **WASAPI Loopback** 48kHz Stereo nén **IMA-ADPCM** thời gian thực.
- **`crates/mv-transfer`**: Trình quản lý & truyền tệp song song chia khối `256 KB` kiểm tra toàn vẹn **BLAKE3** có tự động tiếp tục (**Resume**) + đồng bộ **Clipboard 2 chiều** (Văn bản & Hình ảnh PNG).
- **`crates/mv-service`**: Dịch vụ nền Windows `MinViewerService` chạy ở `Session 0 (SYSTEM)` hỗ trợ điều khiển xuyên hộp thoại bảo mật UAC và màn hình khóa Windows.
- **`crates/mv-installer`**: Bộ cài đặt cá nhân hóa tự giải nén không viền (`mv-setup.exe`), hỗ trợ nâng cấp ngầm `--auto-upgrade` và trình quản lý/gỡ cài đặt hiện đại (`mv-uninstall.exe`).
- **`crates/mv-updater`**: Hệ thống tự động kiểm tra, tải luồng và cập nhật phiên bản mới qua GitHub Releases xác thực kép `BLAKE3 + Ed25519` cho cả bản Cài đặt và bản Portable.
- **`src/` & `src-tauri/`**: Giao diện **React 19 + TypeScript + Tailwind CSS v4** hỗ trợ Dark/Light Mode, giải mã video qua kênh nhị phân `WebCodecs` / `ImageBitmap` 60 FPS, đa cửa sổ phiên, thanh công cụ nổi và khung Chat trực tiếp.

## Hướng dẫn Chạy & Đóng gói

### 1. Chạy chế độ phát triển (Development)
```powershell
pnpm install
pnpm tauri dev
```

### 2. Chạy kiểm thử tự động toàn bộ Workspace
```powershell
pnpm run build
cargo test --workspace
```

### 3. Đóng gói Bộ cài đặt Cá nhân hóa & Bản Portable (`.exe` siêu gọn)
```powershell
pnpm run build:installer
```
Bộ cài hoàn chỉnh nằm tại `release\MinViewer_<version>_x64-setup.exe`, bản chạy ngay tại `release\MinViewer_<version>_x64_Portable.exe` và tệp manifest đã ký số tại `release\latest.json`.

### 4. Phát hành Phiên bản Mới (Auto-Update qua GitHub Releases)
1. **Khởi tạo cặp khóa ký số `Ed25519` (chỉ chạy 1 lần đầu tiên)**:
   ```powershell
   pnpm run updater:keygen
   ```
   - Tệp bí mật `.keys\updater-signing.key` (đã chặn trong `.gitignore`): sao chép nội dung đưa vào **GitHub Repository Settings → Secrets and variables → Actions → `MV_UPDATER_SIGNING_KEY`**.
   - Tệp khóa công khai `crates\mv-updater\updater_pubkey.txt`: commit cùng mã nguồn để ứng dụng đối chiếu chữ ký.
2. **Nâng phiên bản đồng bộ & phát hành (CI-First + SignPath Cloud HSM)**:
   ```powershell
   pnpm run release:publish 0.6.1
   ```
   GitHub Actions (`.github/workflows/release.yml`) sẽ tự động kiểm tra kiểu (`typecheck`), lint (`clippy -D warnings`), kiểm thử, biên dịch sạch, ký số **Windows Authenticode 2 tầng** (qua SignPath Cloud HSM khi đã cấu hình `SIGNPATH_ORGANIZATION_ID` + `SIGNPATH_API_TOKEN`; có thể đặt biến `REQUIRE_SIGNPATH_ON_TAG=true` để chặn cứng tag chưa ký), ký `Ed25519 + BLAKE3` lên `latest.json`, kiểm định bảo mật (`pnpm run verify:security`) và xuất bản lên GitHub Releases.
   - Xem hướng dẫn chi tiết xử lý **Windows 11 Smart App Control**, đăng ký chứng chỉ miễn phí **SignPath Foundation** và nộp mẫu **Microsoft WDSI** tại: [`docs/SMART_APP_CONTROL_SIGNING_GUIDE.md`](docs/SMART_APP_CONTROL_SIGNING_GUIDE.md).

## Installation & Uninstallation

- **Installer (`MinViewer_<version>_x64-setup.exe`)**: Installs MinViewer to the user-selected folder and optionally registers the `MinViewerService` UAC helper and Start-with-Windows entry only when explicitly selected by the user.
- **Portable (`MinViewer_<version>_x64_Portable.exe`)**: Runs directly without modifying system installation folders or installing Windows services.
- **Uninstallation**: Open **Windows Settings → Apps → Installed apps → MinViewer → Uninstall**, or run the bundled `mv-uninstall.exe` inside the installation directory to cleanly remove the application, shortcuts, startup entry, and optional Windows service.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- All official Windows release binaries are built automatically from public source commits on GitHub-hosted `windows-latest` runners via [`.github/workflows/release.yml`](.github/workflows/release.yml) and require manual approval per release before signing inside SignPath's Hardware Security Module (HSM).
- Signing metadata restrictions enforce `ProductName="MinViewer"` and consistent `ProductVersion` across all signed executables (see [`.signpath/`](.signpath/)).

### Team roles
- **Committers & Reviewers**: [@pqminh-4](https://github.com/pqminh-4)
- **Approvers**: [@pqminh-4](https://github.com/pqminh-4)

### Privacy policy
This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

- MinViewer does not collect analytics, telemetry, crash reports, or personal user data.
- Peer-to-peer remote desktop connections (using encrypted QUIC/iroh, optional LAN discovery, optional BitTorrent Mainline DHT BEP-44 lookup, and STUN/relay fallback) and update checks against GitHub Releases (`https://github.com/pqminh-4/MinViewer/releases`) only transmit network traffic required for user-initiated functionality and can be configured or disabled in application settings.

### Security policy
- For vulnerability reporting, supported versions, and an overview of MinViewer's cryptographic and OS-isolation controls, see [`SECURITY.md`](SECURITY.md).
