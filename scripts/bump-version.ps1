param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$NewVersion
)

$ErrorActionPreference = "Stop"

$CleanVer = $NewVersion.Trim().TrimStart("v", "V")
if ($CleanVer -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
    throw "Invalid SemVer version '$NewVersion'. Expected format like 0.5.0"
}

$Root = Split-Path -Parent $PSScriptRoot
$CargoTomlPath = Join-Path $Root "Cargo.toml"
$CargoRaw = Get-Content -Path $CargoTomlPath -Raw

$Pattern = '(?ms)(^\[workspace\.package\].*?^version\s*=\s*")([^"]+)(")'
if ($CargoRaw -notmatch $Pattern) {
    throw "Cannot find [workspace.package] version in Cargo.toml"
}

$OldVer = $Matches[2]
$Updated = [System.Text.RegularExpressions.Regex]::Replace(
    $CargoRaw,
    $Pattern,
    { param($m) $m.Groups[1].Value + $CleanVer + $m.Groups[3].Value },
    1
)

# Ghi UTF-8 không BOM (tránh PowerShell 5.1 Set-Content -Encoding UTF8 chèn BOM làm lỗi parser TOML)
[System.IO.File]::WriteAllText($CargoTomlPath, $Updated, [System.Text.UTF8Encoding]::new($false))

# Đồng bộ Cargo.lock cho toàn bộ workspace và báo lỗi ngay nếu Cargo thất bại
Push-Location $Root
try {
    cargo check --workspace --quiet
    if ($LASTEXITCODE -ne 0) {
        throw "cargo check --workspace failed while syncing Cargo.lock (exit code $LASTEXITCODE)"
    }
} finally {
    Pop-Location
}

Write-Host "Updated MinViewer workspace version: $OldVer -> $CleanVer (Cargo.toml)" -ForegroundColor Green
