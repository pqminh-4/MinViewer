param(
    [Parameter(Mandatory = $false)]
    [string]$Version = "",
    [Parameter(Mandatory = $false)]
    [string]$NotesVi = "",
    [Parameter(Mandatory = $false)]
    [string]$NotesEn = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (![string]::IsNullOrWhiteSpace($Version)) {
    node "$Root\scripts\bump-version.mjs" $Version
    if ($LASTEXITCODE -ne 0) { throw "Failed bumping version to $Version" }
}

if (![string]::IsNullOrWhiteSpace($NotesVi)) { $env:MV_RELEASE_NOTES_VI = $NotesVi }
if (![string]::IsNullOrWhiteSpace($NotesEn)) { $env:MV_RELEASE_NOTES_EN = $NotesEn }

powershell -ExecutionPolicy Bypass -File "$Root\scripts\build-release.ps1"
if ($LASTEXITCODE -ne 0) { throw "Build release failed" }

$PkgJson = Get-Content (Join-Path $Root "package.json") -Raw | ConvertFrom-Json
$Ver = $PkgJson.version
$Tag = "v$Ver"

$SetupFile = Join-Path $Root "release\MinViewer_${Ver}_x64-setup.exe"
$PortableFile = Join-Path $Root "release\MinViewer_${Ver}_x64_Portable.exe"
$ManifestFile = Join-Path $Root "release\latest.json"

if (!(Test-Path $ManifestFile)) {
    throw "Missing signed $ManifestFile! Run 'pnpm run updater:keygen' first."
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

Write-Host "==> Uploading signed artifacts & latest.json to GitHub Release $Tag..." -ForegroundColor Cyan
$ReleaseNotesMd = "**MinViewer $Tag** — Bộ cài đặt cá nhân hóa (``x64-setup.exe``), Bản chạy ngay (``x64_Portable.exe``) và gói tự động cập nhật ký số ``Ed25519 v2 + BLAKE3`` (``latest.json``)."
gh release create $Tag $SetupFile $PortableFile $ManifestFile `
    --title "MinViewer $Tag" `
    --notes $ReleaseNotesMd

if ($LASTEXITCODE -ne 0) { throw "Failed creating GitHub Release $Tag" }
Write-Host "✓ Published GitHub Release $Tag successfully!" -ForegroundColor Green
