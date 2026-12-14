param(
    [Parameter(Mandatory = $true)]
    [string[]]$Files,
    [Parameter(Mandatory = $false)]
    [switch]$CreateTestCert,
    [Parameter(Mandatory = $false)]
    [switch]$IfConfigured
)

$ErrorActionPreference = "Stop"

function Resolve-SignToolPath {
    if (![string]::IsNullOrWhiteSpace($env:MV_SIGNTOOL_PATH) -and (Test-Path $env:MV_SIGNTOOL_PATH)) {
        return $env:MV_SIGNTOOL_PATH
    }
    $kitsRoot = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    if (Test-Path $kitsRoot) {
        $candidates = Get-ChildItem -Path $kitsRoot -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
            Sort-Object FullName -Descending
        if ($candidates -and $candidates.Count -gt 0) {
            return $candidates[0].FullName
        }
    }
    $cmd = Get-Command "signtool.exe" -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}

$PfxPath = $env:MV_SIGN_PFX_PATH
$PfxB64 = $env:MV_SIGN_PFX_BASE64
$PfxPass = $env:MV_SIGN_PFX_PASSWORD
$CertSha1 = $env:MV_SIGN_CERT_SHA1

$HasConfig = (![string]::IsNullOrWhiteSpace($PfxPath)) -or
             (![string]::IsNullOrWhiteSpace($PfxB64)) -or
             (![string]::IsNullOrWhiteSpace($CertSha1)) -or
             $CreateTestCert.IsPresent

if (!$HasConfig) {
    if ($IfConfigured.IsPresent) {
        Write-Host "  [Authenticode] No local signing credentials configured (MV_SIGN_PFX_PATH / MV_SIGN_CERT_SHA1). Skipping local SignTool." -ForegroundColor DarkGray
        $global:LASTEXITCODE = 0
        return
    }
    throw "No Authenticode signing credentials configured! Set MV_SIGN_PFX_PATH, MV_SIGN_PFX_BASE64, MV_SIGN_CERT_SHA1, or pass -CreateTestCert for local pipeline testing."
}

$SignTool = Resolve-SignToolPath
if ([string]::IsNullOrWhiteSpace($SignTool)) {
    throw "Cannot locate signtool.exe! Install Windows 10/11 SDK or set MV_SIGNTOOL_PATH."
}

$TempPfx = $null
$EphemeralThumbprint = $null

try {
    if ($CreateTestCert.IsPresent) {
        Write-Warning "Creating ephemeral RSA-3072 self-signed certificate ONLY for local 2-layer pipeline testing (will NOT bypass Smart App Control on external machines)..."
        $cert = New-SelfSignedCertificate `
            -Type CodeSigningCert `
            -Subject "CN=MinViewer P2P Local Test, O=MinViewer P2P" `
            -KeyAlgorithm RSA `
            -KeyLength 3072 `
            -HashAlgorithm SHA256 `
            -CertStoreLocation "Cert:\CurrentUser\My" `
            -NotAfter (Get-Date).AddDays(2)
        $EphemeralThumbprint = $cert.Thumbprint
        $CertSha1 = $EphemeralThumbprint
    } elseif (![string]::IsNullOrWhiteSpace($PfxB64) -and [string]::IsNullOrWhiteSpace($PfxPath)) {
        $TempPfx = Join-Path ([System.IO.Path]::GetTempPath()) ("mv_codesign_" + [guid]::NewGuid().ToString("N") + ".pfx")
        [System.IO.File]::WriteAllBytes($TempPfx, [Convert]::FromBase64String($PfxB64.Trim()))
        $PfxPath = $TempPfx
    }

    $TimestampServers = @(
        "https://timestamp.digicert.com",
        "https://timestamp.sectigo.com",
        "http://timestamp.acs.microsoft.com"
    )

    foreach ($targetFile in $Files) {
        $resolved = (Resolve-Path $targetFile).Path
        Write-Host "  [Authenticode] Signing $(Split-Path -Leaf $resolved) via signtool.exe..." -ForegroundColor Cyan

        $signedOk = $false
        $lastOutput = ""

        foreach ($tsUrl in $TimestampServers) {
            $signArgs = @(
                "sign",
                "/fd", "sha256",
                "/d", "MinViewer - P2P Remote Desktop",
                "/du", "https://github.com/pqminh-4/MinViewer"
            )

            if (!$CreateTestCert.IsPresent) {
                $signArgs += @("/tr", $tsUrl, "/td", "sha256")
            }

            if (![string]::IsNullOrWhiteSpace($PfxPath)) {
                if (!(Test-Path $PfxPath)) { throw "PFX file not found: $PfxPath" }
                $signArgs += @("/f", $PfxPath)
                if (![string]::IsNullOrWhiteSpace($PfxPass)) {
                    $signArgs += @("/p", $PfxPass)
                }
            } elseif (![string]::IsNullOrWhiteSpace($CertSha1)) {
                $signArgs += @("/sha1", $CertSha1.Trim())
            }

            $signArgs += $resolved
            $out = & $SignTool @signArgs 2>&1 | Out-String
            if ($LASTEXITCODE -eq 0) {
                $signedOk = $true
                break
            }
            $lastOutput = $out
            if ($CreateTestCert.IsPresent) { break }
            Write-Warning "Timestamp server $tsUrl failed, retrying next server..."
        }

        if (!$signedOk) {
            throw "signtool.exe failed for ${resolved}:`n$lastOutput"
        }

        $sig = Get-AuthenticodeSignature -FilePath $resolved
        if ($null -eq $sig.SignerCertificate) {
            throw "Post-sign check failed: SignerCertificate is missing on $resolved"
        }
        $oid = $sig.SignerCertificate.PublicKey.Oid.Value
        if ($oid -ne "1.2.840.113549.1.1.1") {
            Write-Warning "Certificate PublicKey OID is '$oid' (not RSA 1.2.840.113549.1.1.1). Windows 11 Smart App Control requires RSA certificates!"
        }
        if ($sig.Status -ne "Valid") {
            if ($CreateTestCert.IsPresent) {
                Write-Warning "  [Authenticode] Test cert signed $(Split-Path -Leaf $resolved) (Thumbprint: $($sig.SignerCertificate.Thumbprint), Status: $($sig.Status) - expected for untrusted local self-signed cert)."
            } else {
                throw "Post-sign Authenticode verification FAILED for ${resolved}: Status=$($sig.Status) ($($sig.StatusMessage))"
            }
        } else {
            Write-Host "  [Authenticode] OK -> $(Split-Path -Leaf $resolved) (Thumbprint: $($sig.SignerCertificate.Thumbprint), Status: $($sig.Status))" -ForegroundColor Green
        }
    }
} finally {
    if ($TempPfx -and (Test-Path $TempPfx)) {
        Remove-Item -Force $TempPfx -ErrorAction SilentlyContinue
    }
    if ($EphemeralThumbprint) {
        Remove-Item -Force "Cert:\CurrentUser\My\$EphemeralThumbprint" -ErrorAction SilentlyContinue
    }
}
