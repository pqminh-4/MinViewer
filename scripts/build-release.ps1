param(
    [Parameter(Mandatory = $false)]
    [ValidateSet("All", "BuildInner", "BuildOuter", "SignManifest")]
    [string]$Stage = "All",
    [Parameter(Mandatory = $false)]
    [switch]$SkipFrontendBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$PkgJson = Get-Content (Join-Path $Root "package.json") -Raw | ConvertFrom-Json
$TauriConf = Get-Content (Join-Path $Root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
$CargoRaw = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoRaw -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    $CargoVer = $Matches[1]
} else {
    throw "Cannot parse version in Cargo.toml"
}

$Ver = $PkgJson.version
if (($Ver -ne $TauriConf.version) -or ($Ver -ne $CargoVer)) {
    throw "Version mismatch! package.json=$Ver, tauri.conf.json=$($TauriConf.version), Cargo.toml=$CargoVer. Run: pnpm run bump:version $Ver"
}

$SecretKeyFile = Join-Path $Root ".keys\updater-signing.key"
$HasSigningKey = (![string]::IsNullOrWhiteSpace($env:MV_UPDATER_SIGNING_KEY)) -or (Test-Path $SecretKeyFile)

$MainExe = Join-Path $Root "target\release\minviewer.exe"
$UninstExe = Join-Path $Root "target\release\mv-uninstall.exe"
$SetupExe = Join-Path $Root "target\release\mv-setup.exe"
$SignBin = Join-Path $Root "target\release\mv-sign-release.exe"

$ReleaseDir = Join-Path $Root "release"
$OutSetup = Join-Path $ReleaseDir "MinViewer_${Ver}_x64-setup.exe"
$OutPortable = Join-Path $ReleaseDir "MinViewer_${Ver}_x64_Portable.exe"
$OutManifest = Join-Path $ReleaseDir "latest.json"

if ($Stage -in @("All", "BuildInner")) {
    Write-Host "==> [1/6] Generating cohesive MinViewer icon suite (App, Setup, Uninstall)..." -ForegroundColor Cyan
    node "$Root\scripts\generate-icons.mjs"
    if ($LASTEXITCODE -ne 0) { throw "Failed generating icons" }

    if ($HasSigningKey) {
        Write-Host "==> [1.5/6] Preparing Ed25519 release signing tool (mv-sign-release) & syncing updater_pubkey.txt..." -ForegroundColor Cyan
        cargo build --release -p mv-updater --bin mv-sign-release
        if ($LASTEXITCODE -ne 0) { throw "Failed building mv-sign-release" }
        & $SignBin sync-pubkey --out-pub (Join-Path $Root "crates\mv-updater\updater_pubkey.txt")
        if ($LASTEXITCODE -ne 0) { throw "Failed syncing updater_pubkey.txt" }
    }

    if (!$SkipFrontendBuild.IsPresent) {
        Write-Host "==> [2/6] Building main MinViewer frontend (dist/) and personalized Installer UI (dist-installer/)..." -ForegroundColor Cyan
        pnpm run build
        if ($LASTEXITCODE -ne 0) { throw "Failed building main frontend" }
        pnpm run build:installer-ui
        if ($LASTEXITCODE -ne 0) { throw "Failed building installer UI" }
    }

    Write-Host "==> [3/6] Building release core binary (minviewer.exe) & companion modern uninstaller (mv-uninstall.exe)..." -ForegroundColor Cyan
    cargo build --release -p minviewer
    if ($LASTEXITCODE -ne 0) { throw "Failed building minviewer.exe" }
    cargo build --release -p mv-installer --bin mv-uninstall
    if ($LASTEXITCODE -ne 0) { throw "Failed building mv-uninstall.exe" }

    if (!(Test-Path $MainExe)) { throw "Missing $MainExe" }
    if (!(Test-Path $UninstExe)) { throw "Missing $UninstExe" }

    Write-Host "==> [3.5/6] Authenticode Pass 1 (Inner Payloads: minviewer.exe & mv-uninstall.exe)..." -ForegroundColor Cyan
    & "$Root\scripts\sign-windows-pe.ps1" -Files @($MainExe, $UninstExe) -IfConfigured
}

if ($Stage -in @("All", "BuildOuter")) {
    if (!(Test-Path $MainExe)) { throw "Missing $MainExe (run BuildInner first)" }
    if (!(Test-Path $UninstExe)) { throw "Missing $UninstExe (run BuildInner first)" }

    Write-Host "==> [4/6] Compiling personalized self-extracting installer (mv-setup.exe) with embedded Zlib payloads..." -ForegroundColor Cyan
    $env:MV_EMBED_PAYLOADS = "1"
    $env:MV_MAIN_EXE_PATH = $MainExe
    $env:MV_UNINSTALL_EXE_PATH = $UninstExe
    try {
        cargo build --release -p mv-installer --bin mv-setup
        if ($LASTEXITCODE -ne 0) { throw "Failed building mv-setup.exe" }
    } finally {
        Remove-Item Env:\MV_EMBED_PAYLOADS -ErrorAction SilentlyContinue
        Remove-Item Env:\MV_MAIN_EXE_PATH -ErrorAction SilentlyContinue
        Remove-Item Env:\MV_UNINSTALL_EXE_PATH -ErrorAction SilentlyContinue
    }

    if (!(Test-Path $SetupExe)) { throw "Missing $SetupExe" }

    Write-Host "==> [5/6] Publishing Setup & Portable binaries to release/ directory..." -ForegroundColor Cyan
    New-Item -ItemType Directory -Force -Path $ReleaseDir | Out-Null
    Get-ChildItem -Path $ReleaseDir -Filter "PreViewer_*.exe" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    Get-ChildItem -Path $ReleaseDir -Filter "MinViewer_*.exe" -ErrorAction SilentlyContinue | Where-Object { $_.Name -notlike "MinViewer_${Ver}_*" } | Remove-Item -Force -ErrorAction SilentlyContinue

    Copy-Item -Force $SetupExe $OutSetup
    # Portable.exe is copied directly from MainExe (already Authenticode-signed in Pass 1)
    Copy-Item -Force $MainExe $OutPortable

    Write-Host "==> [5.5/6] Authenticode Pass 2 (Outer Installer: $(Split-Path -Leaf $OutSetup))..." -ForegroundColor Cyan
    & "$Root\scripts\sign-windows-pe.ps1" -Files @($OutSetup) -IfConfigured
}

if ($Stage -in @("All", "SignManifest")) {
    if (!(Test-Path $OutSetup)) { throw "Missing $OutSetup" }
    if (!(Test-Path $OutPortable)) { throw "Missing $OutPortable" }

    if ($HasSigningKey) {
        Write-Host "==> [6/6] Signing final release artifacts (BLAKE3 + Ed25519) & generating release/latest.json..." -ForegroundColor Cyan
        if (!(Test-Path $SignBin)) {
            cargo build --release -p mv-updater --bin mv-sign-release
            if ($LASTEXITCODE -ne 0) { throw "Failed building mv-sign-release" }
        }
        & $SignBin sign --version $Ver --setup $OutSetup --portable $OutPortable --out $OutManifest
        if ($LASTEXITCODE -ne 0) { throw "Failed signing release artifacts" }
        & $SignBin verify --manifest $OutManifest --setup $OutSetup --portable $OutPortable
        if ($LASTEXITCODE -ne 0) { throw "Post-sign manifest verification failed" }
    } else {
        Write-Host "==> [6/6] Skipping latest.json signature (run 'pnpm run updater:keygen' once to initialize Ed25519 signing keys)." -ForegroundColor Yellow
    }

    $PublishedItems = @($OutSetup, $OutPortable)
    if (Test-Path $UninstExe) { $PublishedItems += $UninstExe }
    if (Test-Path $OutManifest) { $PublishedItems += $OutManifest }

    Get-Item $PublishedItems | Select-Object Name, @{N='SizeMB';E={[math]::Round($_.Length/1MB, 3)}}, LastWriteTime | Format-Table -AutoSize
    Write-Host " Personalized MinViewer Setup, Portable & Signed Auto-Update artifacts built successfully!" -ForegroundColor Green
}
