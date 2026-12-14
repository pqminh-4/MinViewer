# Hướng dẫn Xử lý Smart App Control & Ký số Windows Authenticode cho MinViewer

Tài liệu này hướng dẫn từng bước kích hoạt chữ ký số **Windows Authenticode (RSA + RFC 3161 Timestamp)** miễn phí qua **SignPath Foundation** trên GitHub Actions, nộp mẫu xác lập uy tín đám mây **Microsoft Intelligent Security Graph (ISG / WDSI)** và kiểm định bảo mật 7 bước trước mỗi bản phát hành.

---

## 1. Tại sao Windows 11 Smart App Control (SAC) chặn tệp tải về?

Khác với **SmartScreen** (cho phép bấm *More info → Run anyway* hoặc chạy `Unblock-File`), **Smart App Control (SAC)** trên Windows 11 kiểm tra ở tầng nhân hệ điều hành (`appid.sys` / `ci.dll`):
1. Windows tra cứu điểm uy tín của tệp `.exe` trên đám mây **Microsoft Intelligent Security Graph (ISG)**.
2. Nếu tệp mới biên dịch chưa đủ lịch sử tải về toàn cầu (**Unknown**), SAC bắt buộc kiểm tra **chữ ký số PE Authenticode khóa công khai RSA** thuộc *Microsoft Trusted Root Program*.
3. Đối với bộ cài tự giải nén `MinViewer_<ver>_x64-setup.exe`, SAC kiểm tra **cả vỏ bộ cài bên ngoài lẫn 2 tệp nhị phân giải nén bên trong** (`minviewer.exe` và `uninstall.exe`). Do đó dự án đã được cấu hình sẵn quy trình **ký 2 tầng (2-Pass Signing)** trước khi tạo `latest.json`.

---

## 2. Đăng ký & Kích hoạt SignPath Foundation (0đ cho Mã nguồn mở MIT)

> **Lưu ý**: Dịch vụ *Microsoft Trusted Signing* của Azure hiện chưa mở xác thực danh tính tại Việt Nam. Vì `MinViewer` sử dụng giấy phép **MIT** công khai trên GitHub, **SignPath Foundation** là kênh chuẩn xác nhất cung cấp chứng chỉ **OV RSA Cloud HSM** miễn phí tích hợp trực tiếp với GitHub Actions.

### Bước 2.1 — Kiểm tra điều kiện trước khi nộp đơn
Đảm bảo kho `https://github.com/pqminh-4/MinViewer` ở chế độ **Public** và đã push các thay đổi mới nhất gồm:
- Tệp `LICENSE` (MIT) ở thư mục gốc.
- Workflow `.github/workflows/release.yml` biên dịch trực tiếp từ mã nguồn Pure Rust + Slint trên `windows-latest`.
- Không commit sẵn bất kỳ tệp `.exe` đóng gói kín nào vào Git.

### Bước 2.2 — Nộp đơn đăng ký dự án Open Source
1. Truy cập trực tiếp biểu mẫu đăng ký: `https://signpath.org/apply` (điều khoản chi tiết tại `https://signpath.org/terms`).
2. Điền thông tin dự án:
   - **Project Name**: `MinViewer`
   - **Repository URL**: `https://github.com/pqminh-4/MinViewer`
   - **Homepage URL**: `https://github.com/pqminh-4/MinViewer`
   - **Download URL**: `https://github.com/pqminh-4/MinViewer/releases`
   - **Tagline**: `Open-source serverless P2P remote desktop tool for Windows built with 100% Pure Rust and Slint (Zero WebView).`
   - **Description**: `MinViewer is an open-source peer-to-peer remote desktop application for Windows designed for secure remote support without central servers. Built in 100% Pure Rust with Slint native GUI (zero WebView2 dependency), it provides end-to-end encrypted screen sharing, input control, file transfer, clipboard sync, audio streaming, and a Windows service for UAC interaction.`
   - **Build System**: `GitHub Actions`
3. Xác nhận 2 ô điều khoản (Code of Conduct & xử lý dữ liệu cá nhân) và bấm gửi (biểu mẫu có tích hợp Google reCAPTCHA Enterprise nên cần thao tác trực tiếp trên trình duyệt). Thời gian xét duyệt thường từ **3–7 ngày làm việc**.

### Bước 2.3 — Cấu hình Project & 2 Artifact Configurations trên SignPath Portal
Sau khi nhận email kích hoạt Organization trên `app.signpath.io`:
1. Tạo Project với slug: `minviewer`.
2. Liên kết **Trusted Build System** tới kho GitHub `pqminh-4/MinViewer` (chỉ cho phép nhánh/tag phát hành chạy từ `.github/workflows/release.yml`).
3. Vào mục **Artifact Configurations** của project `minviewer`, tạo **2 cấu hình** với đúng tên slug bên dưới:
   - **Slug 1**: `inner-binaries` → Sao chép toàn bộ nội dung từ tệp `.signpath/artifact-configuration-inner.xml` dán vào.
   - **Slug 2**: `setup-installer` → Sao chép toàn bộ nội dung từ tệp `.signpath/artifact-configuration-setup.xml` dán vào.
4. Tạo **CI User** trong SignPath và sao chép **API Token** (gán quyền *Submitter* cho cả Signing Policy `test-signing` và `release-signing`).

### Bước 2.4 — Khai báo Biến & Secret trên GitHub Repository
Vào **GitHub Repository → Settings → Secrets and variables → Actions**:

1. Tab **Secrets** → **New repository secret**:
   - `SIGNPATH_API_TOKEN`: `<API Token của CI User trên SignPath>`
   - `MV_UPDATER_SIGNING_KEY`: `<Khóa bí mật Ed25519 từ .keys/updater-signing.key>`
2. Tab **Variables** → **New repository variable**:
   - `SIGNPATH_ORGANIZATION_ID`: `<GUID Organization ID trên SignPath>`
   - `SIGNPATH_PROJECT_SLUG`: `minviewer`
   - `SIGNPATH_SIGNING_POLICY_SLUG`:
     - Đặt là `test-signing` ở lần chạy kiểm thử đầu tiên (theo quy trình kích hoạt của SignPath — workflow tự động tắt `-StrictAuthenticode` cho `test-signing`).
     - Sau khi SignPath cấp chứng chỉ Production OV chính thức, đổi thành `release-signing`.

Từ thời điểm này, mỗi khi bạn chạy:
```powershell
powershell -ExecutionPolicy Bypass -File scripts/publish-release.ps1 0.5.0
```
GitHub Actions sẽ tự động build sạch Pure Rust, chạy `cargo test --workspace`, đối chiếu khóa Ed25519, gửi ký **Lượt 1** (`minviewer.exe` + `mv-uninstall.exe`), nén Zlib đóng gói `Setup.exe`, gửi ký **Lượt 2** (`MinViewer_0.5.0_x64-setup.exe`), sau đó mới băm `BLAKE3 + Ed25519 v2` vào `latest.json`, kiểm định 7 bước bằng `-StrictAuthenticode` và xuất bản lên GitHub Releases!

---

## 3. Nộp mẫu lên Microsoft Security Intelligence (WDSI) để lấy Uy tín ISG Nhanh

Ngay cả **trong thời gian chờ SignPath duyệt hồ sơ** (hoặc ngay sau lần đầu phát hành chứng chỉ mới), bạn nên gửi 2 tệp phát hành lên cổng thẩm định chính thức của Microsoft để đám mây **Intelligent Security Graph (ISG)** ghi nhận tệp sạch:

1. Truy cập: `https://www.microsoft.com/wdsi/filesubmission`
2. Đăng nhập bằng tài khoản Microsoft và chọn tab **Software developer**.
3. Chọn sản phẩm bảo mật: **Microsoft Defender SmartScreen** / **Windows Defender Antivirus / Smart App Control**.
4. Tải lần lượt 2 tệp từ bản GitHub Release mới nhất lên:
   - `MinViewer_<version>_x64-setup.exe`
   - `MinViewer_<version>_x64_Portable.exe`
5. Chọn **Incorrectly detected as malware/malicious** và dán nội dung giải trình kỹ thuật (Tiếng Anh) sau vào ô *Additional Information*:

```text
MinViewer is an open-source (MIT License) P2P remote desktop support tool for Windows built in 100% Pure Rust with Slint native GUI (zero WebView2 dependency).
Public source code & automated GitHub Actions build pipeline: https://github.com/pqminh-4/MinViewer
Both the self-extracting installer (MinViewer_x64-setup.exe) and standalone binary (MinViewer_x64_Portable.exe) include complete PE VERSIONINFO metadata, Windows 11 compatibility manifests, and clean native Win32 APIs. Please review and establish positive ISG reputation so Windows 11 Smart App Control / SmartScreen users are not falsely blocked.
```

Thông thường đội ngũ Microsoft WDSI phản hồi kết quả thẩm định trong vòng **4–24 giờ**.

---

## 4. Phương án Dự phòng: Ký trực tiếp ở Máy Local (PFX / USB Token / Cloud HSM Thương mại)

Nếu sau này bạn mua thêm chứng chỉ thương mại hỗ trợ Việt Nam (như **Certum Open Source / SimplySign** hoặc **SSL.com eSigner**), pipeline đã hỗ trợ sẵn mà không cần sửa code:

```powershell
# Cách 1: Ký qua Thumbprint chứng chỉ trong Windows Cert Store (Certum SimplySign / USB Token)
$env:MV_SIGN_CERT_SHA1 = "YOUR_40_HEX_CERT_THUMBPRINT"
powershell -ExecutionPolicy Bypass -File scripts/build-release.ps1
powershell -ExecutionPolicy Bypass -File scripts/verify-release-security.ps1 -StrictAuthenticode

# Cách 2: Ký qua tệp chứng chỉ .pfx
$env:MV_SIGN_PFX_PATH = "D:\Certs\minviewer-codesign.pfx"
$env:MV_SIGN_PFX_PASSWORD = "your-password"
powershell -ExecutionPolicy Bypass -File scripts/build-release.ps1
powershell -ExecutionPolicy Bypass -File scripts/verify-release-security.ps1 -StrictAuthenticode
```

---

## 5. Lệnh Kiểm tra & Chẩn đoán Nhanh

Chạy công cụ kiểm định 7 bước bất cứ lúc nào tại thư mục dự án (hoặc trên máy test):
```powershell
powershell -ExecutionPolicy Bypass -File scripts/verify-release-security.ps1
```
Công cụ sẽ tự động kiểm tra trạng thái Smart App Control của máy hiện tại, đọc nhật ký chặn `CodeIntegrity` (Event ID `3076`/`3077`), kiểm tra đầy đủ `VERSIONINFO` khớp phiên bản `Cargo.toml`, GUID tương thích Windows 11, xác minh 0% WebView2Loader, kiểm tra heuristic sạch, xác thực chữ ký RSA Authenticode ở cả 2 lớp nhị phân và đối chiếu mật mã `Ed25519 v2 + BLAKE3` của `release/latest.json`.
