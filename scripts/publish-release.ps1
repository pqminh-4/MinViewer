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

if (![string]::IsNullOrWhiteSpace($Version)) {
    node "$Root\scripts\bump-version.mjs" $Version
    if ($LASTEXITCODE -ne 0) { throw "Failed bumping version to $Version" }
}

$PkgJson = Get-Content (Join-Path $Root "package.json") -Raw | ConvertFrom-Json
$Ver = $PkgJson.version
$Tag = "v$Ver"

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
}

git add package.json Cargo.toml Cargo.lock src-tauri/tauri.conf.json crates/mv-updater/updater_pubkey.txt
$dirty = git diff --cached --name-only
if ($dirty) {
    git commit -m "chore: release $Tag"
}

git push origin main
if ($LASTEXITCODE -ne 0) { throw "Failed pushing main branch" }

$existingTag = git tag -l $Tag
if (!$existingTag) {
    git tag $Tag
}
git push origin $Tag
if ($LASTEXITCODE -ne 0) { throw "Failed pushing tag $Tag" }

if ($UploadLocal.IsPresent) {
    $SetupFile = Join-Path $Root "release\MinViewer_${Ver}_x64-setup.exe"
    $PortableFile = Join-Path $Root "release\MinViewer_${Ver}_x64_Portable.exe"
    $ManifestFile = Join-Path $Root "release\latest.json"

    if (!(Test-Path $ManifestFile)) {
        throw "Missing signed $ManifestFile! Run 'pnpm run updater:keygen' first."
    }

    Write-Host "==> Uploading local artifacts & latest.json to GitHub Release $Tag..." -ForegroundColor Cyan
    $ReleaseNotesMd = "**MinViewer $Tag** — Bộ cài đặt cá nhân hóa (``x64-setup.exe``), Bản chạy ngay (``x64_Portable.exe``) và gói tự động cập nhật ký số ``Ed25519 v2 + BLAKE3`` (``latest.json``)."
    gh release create $Tag $SetupFile $PortableFile $ManifestFile `
        --title "MinViewer $Tag" `
        --notes $ReleaseNotesMd
    if ($LASTEXITCODE -ne 0) { throw "Failed creating GitHub Release $Tag" }
    Write-Host "Published local GitHub Release $Tag successfully!" -ForegroundColor Green
} else {
    Write-Host "`n==> Tag $Tag pushed to GitHub (CI-First Release Mode)!" -ForegroundColor Green
    Write-Host "    GitHub Actions (.github/workflows/release.yml) will now:" -ForegroundColor Cyan
    Write-Host "      1. Build clean binaries from source & run test suite"
    Write-Host "      2. Authenticode-sign inner + outer binaries via SignPath Cloud HSM (when configured)"
    Write-Host "      3. Sign release/latest.json (Ed25519 v2 + BLAKE3) & publish GitHub Release $Tag"
}
