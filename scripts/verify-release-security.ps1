param(
    [Parameter(Mandatory = $false)]
    [string]$ReleaseDir = "",
    [Parameter(Mandatory = $false)]
    [switch]$StrictAuthenticode
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($ReleaseDir)) {
    $ReleaseDir = Join-Path $Root "release"
}

$CargoRaw = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoRaw -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    $Ver = $Matches[1]
} else {
    throw "Cannot parse [workspace.package] version in Cargo.toml"
}

$SetupExe = Join-Path $ReleaseDir "MinViewer_${Ver}_x64-setup.exe"
$PortableExe = Join-Path $ReleaseDir "MinViewer_${Ver}_x64_Portable.exe"
$ManifestJson = Join-Path $ReleaseDir "latest.json"
$InnerMainExe = Join-Path $Root "target\release\minviewer.exe"
$InnerUninstExe = Join-Path $Root "target\release\mv-uninstall.exe"

$Failures = New-Object System.Collections.Generic.List[string]
$Warnings = New-Object System.Collections.Generic.List[string]

function Add-Pass([string]$msg) { Write-Host "  [PASS] $msg" -ForegroundColor Green }
function Add-Warn([string]$msg) {
    $Warnings.Add($msg)
    Write-Host "  [WARN] $msg" -ForegroundColor Yellow
}
function Add-Fail([string]$msg) {
    $Failures.Add($msg)
    Write-Host "  [FAIL] $msg" -ForegroundColor Red
}

Write-Host "`n==================================================================" -ForegroundColor Cyan
Write-Host " MinViewer v$Ver - Smart App Control & Pure Rust Security Verifier" -ForegroundColor Cyan
Write-Host "==================================================================" -ForegroundColor Cyan

# 1. Machine Smart App Control (SAC) Diagnostic
Write-Host "`n[1/7] Local Windows 11 Smart App Control (SAC) State & CodeIntegrity Logs" -ForegroundColor White
$ciPolicyKey = "HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy"
if (Test-Path $ciPolicyKey) {
    $props = Get-ItemProperty -Path $ciPolicyKey -ErrorAction SilentlyContinue
    $sacState = $props.VerifiedAndReputablePolicyState
    switch ($sacState) {
        1 { Write-Host "  [INFO] Local machine SAC state: ENFORCEMENT MODE (1) - Unsigned/unknown internet binaries WILL be blocked." -ForegroundColor Yellow }
        2 { Write-Host "  [INFO] Local machine SAC state: EVALUATION MODE (2) - Auditing app reputation silently." -ForegroundColor Cyan }
        0 { Write-Host "  [INFO] Local machine SAC state: OFF (0)." -ForegroundColor DarkGray }
        default { Write-Host "  [INFO] Local machine SAC state: Not active / Windows 10 ($sacState)." -ForegroundColor DarkGray }
    }
}

try {
    $ciEvents = Get-WinEvent -FilterHashtable @{
        LogName = "Microsoft-Windows-CodeIntegrity/Operational"
        Id      = @(3076, 3077)
    } -MaxEvents 25 -ErrorAction Stop | Where-Object { $_.Message -match "(?i)minviewer|mv-setup|mv-uninstall|previewer" } | Select-Object -First 3

    if ($ciEvents) {
        foreach ($ev in $ciEvents) {
            Write-Host "  [DIAG] Recent SAC/CI Event $($ev.Id) at $($ev.TimeCreated): $($ev.Message.Split("`n")[0])" -ForegroundColor Yellow
        }
    } else {
        Add-Pass "No recent CodeIntegrity SAC block events (ID 3076/3077) found for MinViewer on this machine."
    }
} catch {
    Write-Host "  [INFO] CodeIntegrity Operational log has no matching block records (or requires Admin to inspect all entries)." -ForegroundColor DarkGray
}

# 2. Check artifact presence & OSS LICENSE
Write-Host "`n[2/7] Release Artifacts & SignPath OSS Prerequisites" -ForegroundColor White
$LicenseFile = Join-Path $Root "LICENSE"
if (Test-Path $LicenseFile) {
    Add-Pass "Root MIT LICENSE file is present (required for SignPath Foundation OSS approval)."
} else {
    Add-Fail "Missing root LICENSE file!"
}

foreach ($reqFile in @($SetupExe, $PortableExe)) {
    if (Test-Path $reqFile) {
        $mb = [math]::Round((Get-Item $reqFile).Length / 1MB, 2)
        Add-Pass "Found $(Split-Path -Leaf $reqFile) ($mb MB)"
    } else {
        Add-Fail "Missing release artifact: $reqFile (run 'powershell -ExecutionPolicy Bypass -File scripts/build-release.ps1' first)"
    }
}

if ($Failures.Count -gt 0 -and (!(Test-Path $SetupExe) -or !(Test-Path $PortableExe))) {
    Write-Host "`nAborting remaining binary checks because release executables are missing." -ForegroundColor Red
    exit 1
}

# 3. PE VS_VERSION_INFO Metadata Check
Write-Host "`n[3/7] PE VS_VERSION_INFO Metadata & SignPath ProductName Validation" -ForegroundColor White
$PeTargets = @($SetupExe, $PortableExe)
if (Test-Path $InnerUninstExe) { $PeTargets += $InnerUninstExe }

foreach ($pe in $PeTargets) {
    $leaf = Split-Path -Leaf $pe
    $vi = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($pe)
    $missingFields = @()
    if ([string]::IsNullOrWhiteSpace($vi.CompanyName)) { $missingFields += "CompanyName" }
    if ([string]::IsNullOrWhiteSpace($vi.ProductName)) { $missingFields += "ProductName" }
    if ([string]::IsNullOrWhiteSpace($vi.FileDescription)) { $missingFields += "FileDescription" }
    if ([string]::IsNullOrWhiteSpace($vi.FileVersion)) { $missingFields += "FileVersion" }
    if ([string]::IsNullOrWhiteSpace($vi.ProductVersion)) { $missingFields += "ProductVersion" }
    if ([string]::IsNullOrWhiteSpace($vi.LegalCopyright)) { $missingFields += "LegalCopyright" }

    if ($missingFields.Count -gt 0) {
        Add-Fail "${leaf}: Missing PE VERSIONINFO fields: $($missingFields -join ', ')"
    } elseif ($vi.ProductName -ne "MinViewer") {
        Add-Fail "${leaf}: ProductName is '$($vi.ProductName)', expected 'MinViewer' (must match .signpath/*.xml)"
    } elseif ($vi.ProductVersion.Trim() -ne $Ver -and !$vi.FileVersion.Trim().StartsWith("$Ver.")) {
        Add-Fail "${leaf}: PE version mismatch! ProductVersion='$($vi.ProductVersion)', FileVersion='$($vi.FileVersion)', expected '$Ver'."
    } else {
        Add-Pass "${leaf}: ProductName='$($vi.ProductName)', Company='$($vi.CompanyName)', FileVersion='$($vi.FileVersion)', ProductVersion='$($vi.ProductVersion)'"
    }
}

# 4. Windows 10/11 Application Manifest Compatibility GUID Check
Write-Host "`n[4/7] Embedded RT_MANIFEST (Windows 10/11 Compatibility GUID & UAC ExecutionLevel)" -ForegroundColor White
$Win11Guid = "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"
foreach ($pe in $PeTargets) {
    $leaf = Split-Path -Leaf $pe
    $rawAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($pe))
    $hasWin11 = $rawAscii.IndexOf($Win11Guid, [System.StringComparison]::OrdinalIgnoreCase) -ge 0
    $hasAsInvoker = $rawAscii.IndexOf("asInvoker", [System.StringComparison]::OrdinalIgnoreCase) -ge 0

    if ($hasWin11 -and $hasAsInvoker) {
        Add-Pass "${leaf}: Contains Windows 10/11 supportedOS GUID ($Win11Guid) & asInvoker manifest."
    } else {
        Add-Fail "${leaf}: Missing Windows 10/11 supportedOS GUID ($hasWin11) or asInvoker ($hasAsInvoker) in PE RT_MANIFEST!"
    }
}

# 5. Zero-WebView Verification
Write-Host "`n[5/7] Zero-WebView Pure Rust Native Binary Verification" -ForegroundColor White
foreach ($pe in $PeTargets) {
    $leaf = Split-Path -Leaf $pe
    $rawAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($pe))
    $hasWebView = $rawAscii.IndexOf("WebView2Loader", [System.StringComparison]::OrdinalIgnoreCase) -ge 0
    if ($hasWebView) {
        Add-Fail "${leaf}: Unexpected reference to WebView2Loader found in binary!"
    } else {
        Add-Pass "${leaf}: 100% Pure Rust native binary (zero WebView2Loader references)."
    }
}

# 6. Heuristic Cleanliness Check (No hidden cmd /c ping self-deletion patterns)
Write-Host "`n[6/7] Defender / Microsoft ISG Heuristic Cleanliness Check" -ForegroundColor White
$SuspiciousHits = Get-ChildItem -Recurse -Filter "*.rs" (Join-Path $Root "crates") |
    Select-String -Pattern "ping 127\.0\.0\.1" -ErrorAction SilentlyContinue
if ($SuspiciousHits) {
    Add-Fail "Found suspicious 'ping 127.0.0.1' shell self-delete heuristic in Rust source!"
} else {
    Add-Pass "Zero 'cmd /c ping 127.0.0.1 & del' self-deletion heuristics in Rust codebase."
}

# 7. Authenticode Signature (Outer + Inner) & latest.json BLAKE3/Ed25519 Alignment
Write-Host "`n[7/7] Authenticode Signatures (Outer + Inner) & Auto-Update Manifest Alignment" -ForegroundColor White
$AuthTargets = @(
    @{ Label = "Outer Setup"; Path = $SetupExe },
    @{ Label = "Outer Portable"; Path = $PortableExe }
)
if (Test-Path $InnerMainExe) { $AuthTargets += @{ Label = "Inner Payload (minviewer.exe)"; Path = $InnerMainExe } }
if (Test-Path $InnerUninstExe) { $AuthTargets += @{ Label = "Inner Payload (mv-uninstall.exe)"; Path = $InnerUninstExe } }

foreach ($item in $AuthTargets) {
    $p = $item.Path
    $lbl = $item.Label
    $sig = Get-AuthenticodeSignature -FilePath $p
    if ($sig.Status -eq "Valid") {
        $oid = $sig.SignerCertificate.PublicKey.Oid.Value
        $hasTs = ($null -ne $sig.TimeStamperCertificate)
        if ($oid -ne "1.2.840.113549.1.1.1") {
            Add-Fail "${lbl}: Signed with non-RSA key ($oid). Smart App Control requires RSA!"
        } else {
            $keyBits = "unknown"
            try {
                $rsaKey = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($sig.SignerCertificate)
                if ($null -ne $rsaKey) {
                    $keyBits = $rsaKey.KeySize
                    $rsaKey.Dispose()
                }
            } catch {
                try { $keyBits = $sig.SignerCertificate.PublicKey.Key.KeySize } catch {}
            }
            if (!$hasTs) {
                if ($StrictAuthenticode.IsPresent) {
                    Add-Fail "${lbl}: Valid signature is missing RFC 3161 Timestamp!"
                } else {
                    Add-Warn "${lbl}: Valid signature is missing RFC 3161 Timestamp."
                }
            } else {
                Add-Pass "${lbl}: Valid RSA-$keyBits Authenticode signature + RFC 3161 Timestamp ($($sig.SignerCertificate.Subject))"
            }
        }
    } else {
        $msg = "${lbl} ($(Split-Path -Leaf $p)): Authenticode Status = $($sig.Status). Configure SignPath on GitHub Actions (see docs/SMART_APP_CONTROL_SIGNING_GUIDE.md) to satisfy Smart App Control on external PCs."
        if ($StrictAuthenticode.IsPresent) {
            Add-Fail $msg
        } else {
            Add-Warn $msg
        }
    }
}

if (Test-Path $ManifestJson) {
    $SignVerifyBin = Join-Path $Root "target\release\mv-sign-release.exe"
    if (Test-Path $SignVerifyBin) {
        $verOut = & $SignVerifyBin verify --manifest $ManifestJson --setup $SetupExe --portable $PortableExe 2>&1 | Out-String
        if ($LASTEXITCODE -eq 0) {
            Add-Pass "latest.json cryptographic verification (BLAKE3 + Ed25519 v2 + exact byte sizes): $($verOut.Trim())"
        } else {
            Add-Fail "latest.json verification failed (was Authenticode signing run AFTER mv-sign-release?):`n$verOut"
        }
    } else {
        Add-Fail "release/latest.json exists, but target/release/mv-sign-release.exe is missing — cannot verify Ed25519 + BLAKE3 signatures! Run 'cargo build --release -p mv-updater --bin mv-sign-release' first."
    }
} else {
    Add-Warn "release/latest.json not found (skipping Ed25519 manifest alignment check)."
}

Write-Host "`n------------------------------------------------------------------" -ForegroundColor Cyan
if ($Failures.Count -gt 0) {
    Write-Host " RESULT: FAILED ($($Failures.Count) error(s), $($Warnings.Count) warning(s))" -ForegroundColor Red
    exit 1
} elseif ($Warnings.Count -gt 0) {
    Write-Host " RESULT: PASSED STRUCTURAL CHECKS WITH $($Warnings.Count) WARNING(S)" -ForegroundColor Yellow
    exit 0
} else {
    Write-Host " RESULT: ALL SMART APP CONTROL & RELEASE SECURITY CHECKS PASSED!" -ForegroundColor Green
    exit 0
}
