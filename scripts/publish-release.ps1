param(
    [Parameter(Mandatory = $false)]
    [string]$Version = "",
    [Parameter(Mandatory = $false)]
    [string]$NotesVi = "",
    [Parameter(Mandatory = $false)]
    [string]$NotesEn = "",
    [Parameter(Mandatory = $false)]
    [switch]$UploadLocal
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

# 1. Xác thực nhánh & trạng thái Git sạch trước khi cắt bản phát hành
$CurrentBranch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $CurrentBranch -ne "main") {
    throw "Chỉ cho phép chạy publish-release.ps1 từ nhánh 'main' (nhánh hiện tại: '$CurrentBranch')."
}
$DirtyFiles = git status --porcelain | Where-Object {
    $_ -notmatch '^\s*[MARC?]+\s+(Cargo\.toml|Cargo\.lock|crates/mv-updater/updater_pubkey\.txt)$'
}
if ($DirtyFiles) {
    throw "Working tree đang có thay đổi chưa commit ngoài tệp phiên bản:`n$($DirtyFiles -join "`n")`nHãy commit hoặc stash trước khi phát hành!"
}

if (![string]::IsNullOrWhiteSpace($Version)) {
    powershell -ExecutionPolicy Bypass -File "$Root\scripts\bump-version.ps1" $Version
    if ($LASTEXITCODE -ne 0) { throw "Failed bumping version to $Version" }
}

$CargoRaw = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoRaw -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    $Ver = $Matches[1]
} else {
    throw "Cannot parse [workspace.package] version in Cargo.toml"
}
$Tag = "v$Ver"

$RemoteTagExists = git ls-remote --tags origin "refs/tags/$Tag"
if (![string]::IsNullOrWhiteSpace($RemoteTagExists)) {
    throw "Tag '$Tag' đã tồn tại trên remote 'origin'! Hãy tăng số phiên bản trước khi phát hành."
}

$SecretKeyFile = Join-Path $Root ".keys\updater-signing.key"
if ((![string]::IsNullOrWhiteSpace($env:MV_UPDATER_SIGNING_KEY)) -or (Test-Path $SecretKeyFile)) {
    cargo run --release -p mv-updater --bin mv-sign-release -- sync-pubkey --out-pub (Join-Path $Root "crates\mv-updater\updater_pubkey.txt")
    if ($LASTEXITCODE -ne 0) { throw "Failed syncing updater_pubkey.txt" }
}

if ($UploadLocal.IsPresent) {
    Write-Warning "Running in -UploadLocal mode: building locally instead of clean CI/SignPath runner."
    if (![string]::IsNullOrWhiteSpace($NotesVi)) { $env:MV_RELEASE_NOTES_VI = $NotesVi }
    if (![string]::IsNullOrWhiteSpace($NotesEn)) { $env:MV_RELEASE_NOTES_EN = $NotesEn }

    powershell -ExecutionPolicy Bypass -File "$Root\scripts\build-release.ps1"
    if ($LASTEXITCODE -ne 0) { throw "Build release failed" }

    powershell -ExecutionPolicy Bypass -File "$Root\scripts\verify-release-security.ps1"
    if ($LASTEXITCODE -ne 0) { throw "Release security verification failed" }
} elseif (![string]::IsNullOrWhiteSpace($NotesVi) -or ![string]::IsNullOrWhiteSpace($NotesEn)) {
    Write-Warning "Ghi chú -NotesVi / -NotesEn chỉ áp dụng khi chạy -UploadLocal hoặc khi kích hoạt thủ công workflow_dispatch trên GitHub Actions."
}

git add Cargo.toml Cargo.lock crates/mv-updater/updater_pubkey.txt
$staged = git diff --cached --name-only
if ($staged) {
    git commit -m "chore: release $Tag"
    if ($LASTEXITCODE -ne 0) { throw "Failed committing release bump" }
}

git push origin main
if ($LASTEXITCODE -ne 0) { throw "Failed pushing main branch" }

if ($UploadLocal.IsPresent) {
    $SetupFile = Join-Path $Root "release\MinViewer_${Ver}_x64-setup.exe"
    $PortableFile = Join-Path $Root "release\MinViewer_${Ver}_x64_Portable.exe"
    $ManifestFile = Join-Path $Root "release\latest.json"

    if (!(Test-Path $ManifestFile)) {
        throw "Missing signed $ManifestFile! Run 'cargo run --release -p mv-updater --bin mv-sign-release -- keygen' first."
    }

    # Tạo GitHub Release (kèm tag + latest.json nguyên tử) TRƯỚC để CI không chạy đua upload trùng
    Write-Host "==> Creating GitHub Release $Tag & uploading local artifacts atomically..." -ForegroundColor Cyan
    $ReleaseNotesMd = "**MinViewer $Tag** — 100% Pure Rust Native GUI (Slint • Zero WebView), Bộ cài đặt cá nhân hóa (``x64-setup.exe``), Bản chạy ngay (``x64_Portable.exe``) và gói tự động cập nhật ký số ``Ed25519 v2 + BLAKE3`` (``latest.json``)."
    if (![string]::IsNullOrWhiteSpace($NotesVi)) {
        $ReleaseNotesMd += "`n`n### Ghi chú phát hành`n$NotesVi"
    }
    if (![string]::IsNullOrWhiteSpace($NotesEn)) {
        $ReleaseNotesMd += "`n`n### Release Notes`n$NotesEn"
    }
    gh release create $Tag $SetupFile $PortableFile $ManifestFile `
        --target main `
        --title "MinViewer $Tag" `
        --notes $ReleaseNotesMd
    if ($LASTEXITCODE -ne 0) { throw "Failed creating GitHub Release $Tag" }
    git fetch --tags origin | Out-Null
    Write-Host "Published local GitHub Release $Tag successfully!" -ForegroundColor Green
} else {
    $existingTag = git tag -l $Tag
    if (!$existingTag) {
        git tag $Tag
        if ($LASTEXITCODE -ne 0) { throw "Failed creating tag $Tag" }
    }
    git push origin $Tag
    if ($LASTEXITCODE -ne 0) { throw "Failed pushing tag $Tag" }

    Write-Host "`n==> Tag $Tag pushed to GitHub (CI-First Pure Rust Release Mode)!" -ForegroundColor Green
    Write-Host "    GitHub Actions (.github/workflows/release.yml) will now:" -ForegroundColor Cyan
    Write-Host "      1. Build clean pure-Rust binaries from source & run test suite"
    Write-Host "      2. Authenticode-sign inner + outer binaries via SignPath Cloud HSM (when configured)"
    Write-Host "      3. Sign release/latest.json (Ed25519 v2 + BLAKE3) & publish GitHub Release $Tag"
}
