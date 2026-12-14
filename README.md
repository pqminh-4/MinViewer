<p align="center">
  <img src="assets/brand/icon-app.svg" alt="MinViewer Logo" width="112" height="112" />
</p>

<h1 align="center">MinViewer — Điều khiển Máy tính Từ xa P2P Không Server</h1>

<p align="center">
  <strong>100% Pure Rust Native GUI (Slint • Zero WebView) • P2P QUIC TLS 1.3 + SPAKE2 Zero-Knowledge • Native OpenH264 & 4:4:4 Dirty-Tiles • BLAKE3 File Transfer • Spatial Obsidian Bento & Low-Spec Mode</strong>
</p>

---

**MinViewer** là phần mềm điều khiển máy tính từ xa hiệu năng cao được viết **100% bằng Rust bản địa (không dùng WebView2 / Electron / Node.js)**, mang phong cách giao diện **Spatial Obsidian Bento** (hỗ trợ cả Dark Mode lẫn Porcelain Light Mode và Chế độ Máy cấu hình yếu siêu mượt), hoạt động **100% P2P không cần thuê hay vận hành máy chủ trung gian**.

## Kiến trúc Cốt lõi (100% Pure Rust)

- **`crates/mv-protocol`**: Định danh **Partner ID 9 chữ số** (có chữ số kiểm tra Luhn chống nhập nhầm), dẫn xuất khe mã hóa `Argon2id` + `ChaCha20-Poly1305`, xác thực mật khẩu hai chiều **SPAKE2 (RFC 9382 trên Ristretto255)** gắn kết khóa kênh TLS 1.3 và giao thức phân luồng nhị phân `postcard`.
- **`crates/mv-net`**: Kết nối **QUIC P2P (`iroh`)** kết hợp tự động phát hiện thiết bị trong **LAN (UDP Multicast/Broadcast)**, tra cứu khe mã hóa **BEP-44 trên mạng BitTorrent Mainline DHT toàn cầu** và bộ chẩn đoán **Public STUN NAT Probe**.
- **`crates/mv-capture`**: Chụp màn hình phần cứng **DXGI Desktop Duplication API** (tự động chuyển sang **GDI BitBlt** trên máy ảo / chế độ ghép đa màn hình) và tách riêng con trỏ chuột phần cứng RGBA 120Hz.
- **`crates/mv-codec`**: Bộ mã hóa & giải mã video hợp nhất thuần Rust gồm **4:4:4 Crisp Dirty-Tiles (`jpeg-encoder` + `zune-jpeg` SIMD)** và **H.264 Annex-B Low-Latency (`openh264`)** kèm điều tiết băng thông thích ứng (ABR).
- **`crates/mv-input`**: Điều khiển chuột đa màn hình chuẩn DPI (`MOUSEEVENTF_VIRTUALDESK`), bàn phím theo **Physical ScanCode** (tương thích bộ gõ Tiếng Việt Unikey/EVKey) và tự động bám theo Desktop `Winlogon` khi hiện hộp thoại UAC.
- **`crates/mv-audio`**: Thu (**WASAPI Loopback**) & phát trực tiếp (**WASAPI `IAudioRenderClient`**) âm thanh hệ thống 48kHz Stereo nén **IMA-ADPCM** thời gian thực.
- **`crates/mv-transfer`**: Trình quản lý & truyền tệp hai ngăn song song chia khối `256 KB` kiểm tra toàn vẹn **BLAKE3** có tự động tiếp tục (**Resume**) + đồng bộ **Clipboard 2 chiều**.
- **`crates/mv-service`**: Dịch vụ nền Windows `MinViewerService` chạy ở `Session 0 (SYSTEM)` hỗ trợ điều khiển xuyên hộp thoại bảo mật UAC và màn hình khóa Windows.
- **`crates/mv-core`**: Lõi nghiệp vụ độc lập giao diện (quản lý phiên Host/Viewer, cấu hình bảo vệ bằng Windows DPAPI, khảo sát phần cứng, tự khởi động, đơn tiến trình, cập nhật).
- **`crates/mv-app` (`minviewer.exe`)**: Giao diện **Slint 1.19 thuần Rust** theo phong cách **Spatial Obsidian Bento** (FemtoVG GPU + tự động dự phòng CPU Software cho máy yếu/VM), hỗ trợ đa cửa sổ phiên độc lập, Chat nổi, Khay hệ thống Windows và Chế độ Máy yếu 3 mức (`Đầy đủ` / `Cân bằng` / `Máy yếu`).
- **`crates/mv-installer`**: Bộ cài đặt cá nhân hóa tự giải nén (`mv-setup.exe`) và trình quản lý/gỡ cài đặt (`mv-uninstall.exe`) viết bằng **Slint 1.19 thuần Rust**, không cần WebView2 Runtime.
- **`crates/mv-updater`**: Hệ thống tự động kiểm tra, tải luồng và cập nhật phiên bản mới qua GitHub Releases xác thực kép `BLAKE3 + Ed25519` cho cả bản Cài đặt và bản Portable.

## Hướng dẫn Chạy & Đóng gói (Chỉ cần Rust Toolchain)

### 1. Chạy ứng dụng trực tiếp
```powershell
cargo run -p minviewer
```

### 2. Chạy kiểm thử tự động toàn bộ Workspace
```powershell
cargo test --workspace
```

### 3. Đóng gói Bộ cài đặt Cá nhân hóa & Bản Portable (`.exe` thuần Rust)
```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-release.ps1
```
Bộ cài hoàn chỉnh nằm tại `release\MinViewer_<version>_x64-setup.exe`, bản chạy ngay tại `release\MinViewer_<version>_x64_Portable.exe` và tệp manifest đã ký số tại `release\latest.json`.

### 4. Kiểm định Bảo mật & Zero-WebView Gate
```powershell
powershell -ExecutionPolicy Bypass -File scripts/verify-release-security.ps1
```

### 5. Phát hành Phiên bản Mới (Auto-Update qua GitHub Releases)
1. **Khởi tạo cặp khóa ký số `Ed25519` (chỉ chạy 1 lần đầu tiên)**:
   ```powershell
   cargo run --release -p mv-updater --bin mv-sign-release -- keygen
   ```
2. **Nâng phiên bản đồng bộ & phát hành (CI-First + SignPath Cloud HSM)**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/publish-release.ps1 0.5.0
   ```
   - Xem hướng dẫn chi tiết xử lý **Windows 11 Smart App Control**, đăng ký chứng chỉ miễn phí **SignPath Foundation** và nộp mẫu **Microsoft WDSI** tại: [`docs/SMART_APP_CONTROL_SIGNING_GUIDE.md`](docs/SMART_APP_CONTROL_SIGNING_GUIDE.md).

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

### Team roles
- **Committers & Reviewers**: [@pqminh-4](https://github.com/pqminh-4)
- **Approvers**: [@pqminh-4](https://github.com/pqminh-4)

### Privacy policy
This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

- MinViewer does not collect analytics, telemetry, or personal user data.
- Peer-to-peer remote desktop connections (using encrypted QUIC/iroh, optional LAN discovery, optional BitTorrent Mainline DHT BEP-44 lookup, and STUN/relay fallback) and update checks against GitHub Releases (`https://github.com/pqminh-4/MinViewer/releases`) only transmit network traffic required for user-initiated functionality and can be configured or disabled in application settings.

---
*Built with [Slint](https://slint.dev/) • Licensed under the MIT License.*
