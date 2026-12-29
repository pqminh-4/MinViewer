# Hướng dẫn Xử lý Smart App Control & Ký số Windows Authenticode cho MinViewer

Tài liệu này hướng dẫn từng bước kích hoạt chữ ký số **Windows Authenticode (RSA + RFC 3161 Timestamp)** miễn phí qua **SignPath Foundation** trên GitHub Actions, nộp mẫu xác lập uy tín đám mây **Microsoft Intelligent Security Graph (ISG / WDSI)** và kiểm định bảo mật trước mỗi bản phát hành.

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
Đảm bảo kho `https://github.com/pqminh-4/MinViewer` ở chế độ **Public** và đáp ứng đầy đủ điều khoản tại `https://signpath.org/terms`:
- Tệp `LICENSE` (MIT) ở thư mục gốc.
- `README.md` và trang **GitHub Releases** (`https://github.com/pqminh-4/MinViewer/releases`) đều có mục **Code signing policy** kèm đúng câu: `Free code signing provided by SignPath.io, certificate by SignPath Foundation.` cùng **Team roles** và **Privacy policy**.
- Tài khoản GitHub (`@pqminh-4`) đã bật **2FA / MFA** và thiết lập Branch Protection / Ruleset cho nhánh `main` (và tag `v*.*.*`).
- Workflow `.github/workflows/release.yml` biên dịch trực tiếp từ mã nguồn trên GitHub-hosted runner `windows-latest` và không commit sẵn tệp `.exe` đóng gói kín nào vào Git.
- Lưu ý về **Reputation**: SignPath Foundation yêu cầu bằng chứng uy tín công khai cho phần mềm `.exe` người dùng cuối (sao GitHub, bài viết/thảo luận cộng đồng, lượt tải, người dùng thực tế).

### Bước 2.2 — Nộp đơn đăng ký dự án Open Source tại `https://signpath.org/apply`
Biểu mẫu tại `https://signpath.org/apply` được bảo vệ bằng **Google reCAPTCHA** và yêu cầu xác nhận điều khoản pháp lý bằng danh tính/email của maintainer nên cần điền và bấm **Submit** trực tiếp trên trình duyệt:
- **Project Name\***: `MinViewer`
- **Repository URL\***: `https://github.com/pqminh-4/MinViewer`
- **Homepage URL\***: `https://github.com/pqminh-4/MinViewer`
- **Download URL**: `https://github.com/pqminh-4/MinViewer/releases`
- **Privacy Policy URL**: `https://github.com/pqminh-4/MinViewer#privacy-policy`
- **Wikipedia URL (optional)**: *(để trống)*
- **Tagline\***: `Open-source serverless P2P remote desktop for Windows built with Rust and Tauri v2.`
- **Category\***: Chọn mục gần nhất (ví dụ: *Networking* / *Utilities* / *System Tools* tùy danh sách trong form)
- **Description\***: `MinViewer is an open-source peer-to-peer remote desktop application for Windows designed for secure remote support without central servers. It provides end-to-end encrypted screen sharing, input control, file transfer, clipboard synchronization, audio streaming, and an optional Windows UAC service.`
- **Reputation\***: Liệt kê các liên kết chứng minh mức độ tin cậy & người dùng thực tế (ví dụ: GitHub Releases & lịch sử phát triển từ `v0.2.0` đến `v0.6.0`, số lượt tải, bài giới thiệu/thảo luận trên cộng đồng, kết quả quét VirusTotal sạch).
- **Maintainer Type**: Chọn *Individual* / *Community* (tùy danh sách trong form)
- **Build System\***: `GitHub Actions`
- **First Name\*** / **Last Name\*** / **Email\***: Điền họ tên thật và email nhận thông báo kích hoạt SignPath của bạn
- **Company Name**: *(để trống nếu là dự án cá nhân)*
- **Primary Discovery Channel\***: Chọn nguồn bạn biết đến SignPath
- Tick 2 ô bắt buộc: đồng ý **SignPath Foundation Code of Conduct** (hiểu chứng chỉ cấp dưới tên *SignPath Foundation*) và đồng ý **lưu trữ/xử lý dữ liệu cá nhân**, hoàn tất **reCAPTCHA** rồi bấm **Submit**. Thời gian xét duyệt thường từ **3–7 ngày làm việc**.

### Bước 2.3 — Cấu hình Project & 2 Artifact Configurations trên SignPath Portal
Sau khi nhận email kích hoạt Organization trên `app.signpath.io`:
1. Bật **MFA (2FA)** cho tài khoản SignPath và cài đặt **SignPath GitHub App** lên kho `pqminh-4/MinViewer`.
2. Liên kết **Trusted Build System** = **GitHub.com** tới kho `pqminh-4/MinViewer` (chỉ cho phép chạy từ `.github/workflows/release.yml` trên tag `v*.*.*` / nhánh `main`).
3. Tạo Project với slug: `minviewer`.
4. Vào mục **Artifact Configurations** của project `minviewer`, tạo **2 cấu hình** với đúng tên slug bên dưới (đã cấu hình ràng buộc cả `product-name="MinViewer"` lẫn `product-version="${version}"`):
   - **Slug 1**: `inner-binaries` → Sao chép toàn bộ nội dung từ tệp `.signpath/artifact-configuration-inner.xml` dán vào.
   - **Slug 2**: `setup-installer` → Sao chép toàn bộ nội dung từ tệp `.signpath/artifact-configuration-setup.xml` dán vào.
5. Tạo **CI User** trong SignPath và sao chép **API Token** (gán quyền *Submitter* cho Signing Policy `test-signing` và `release-signing`; tài khoản maintainer chính giữ quyền *Approver*).

### Bước 2.4 — Khai báo Biến & Secret trên GitHub Repository
Vào **GitHub Repository → Settings → Secrets and variables → Actions**:

1. Tab **Secrets** → **New repository secret**:
   - `SIGNPATH_API_TOKEN`: `<API Token của CI User trên SignPath>`
   - `MV_UPDATER_SIGNING_KEY`: `<Khóa bí mật Ed25519 từ .keys/updater-signing.key>` (đã có sẵn)
2. Tab **Variables** → **New repository variable**:
   - `SIGNPATH_ORGANIZATION_ID`: `<GUID Organization ID trên SignPath>`
   - `SIGNPATH_PROJECT_SLUG`: `minviewer`
   - `SIGNPATH_SIGNING_POLICY_SLUG`:
     - Đặt là `test-signing` ở lần chạy kiểm thử đầu tiên (theo quy trình kích hoạt của SignPath).
     - Sau khi SignPath cấp chứng chỉ Production OV chính thức, đổi thành `release-signing`.

Từ thời điểm này, mỗi khi bạn chạy:
```powershell
pnpm run release:publish 0.6.1
```
GitHub Actions sẽ tự động build sạch, gửi ký **Lượt 1** (`minviewer.exe` + `mv-uninstall.exe`, chờ bạn bấm **Approve** trên `app.signpath.io` tối đa 30 phút), nén Zlib đóng gói `Setup.exe`, gửi ký **Lượt 2** (`MinViewer_0.6.1_x64-setup.exe`, chờ bấm **Approve** lần 2), sau đó mới băm `BLAKE3 + Ed25519` vào `latest.json`, kiểm định 6 bước bằng `-StrictAuthenticode` và xuất bản lên GitHub Releases kèm sẵn mục **Code signing policy**!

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
MinViewer is an open-source (MIT License) P2P remote desktop support tool for Windows built with Rust and Tauri v2.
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
pnpm run build:installer
pnpm run verify:security -- -StrictAuthenticode

# Cách 2: Ký qua tệp chứng chỉ .pfx
$env:MV_SIGN_PFX_PATH = "D:\Certs\minviewer-codesign.pfx"
$env:MV_SIGN_PFX_PASSWORD = "your-password"
pnpm run build:installer
pnpm run verify:security -- -StrictAuthenticode
```

---

## 5. Lệnh Kiểm tra & Chẩn đoán Nhanh

Chạy công cụ kiểm định 6 bước bất cứ lúc nào tại thư mục dự án (hoặc trên máy test):
```powershell
pnpm run verify:security
```
Công cụ sẽ tự động kiểm tra trạng thái Smart App Control của máy hiện tại, đọc nhật ký chặn `CodeIntegrity` (Event ID `3076`/`3077`), kiểm tra đầy đủ `VERSIONINFO`, GUID tương thích Windows 11, chữ ký RSA Authenticode ở cả 2 lớp nhị phân và đối chiếu chữ ký `Ed25519 + BLAKE3` của `release/latest.json`.
