# PowerShell script to fetch and verify LibreQuake v0.10-beta plus all map packs.
$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$LqDir = Join-Path $RepoRoot "assets\librequake"

$LqUrl = "https://github.com/lavenderdotpet/LibreQuake/releases/download/v0.10-beta/lite.zip"

$Packs = @(
    @{
        Label   = "Quake Mirrored v1.1 (quake_mirrored_v1.1.zip)"
        Dest    = Join-Path $RepoRoot "assets\quake_mirrored\quake_mirrored_v1.1.zip"
        Primary = "https://www.quaddicted.com/files/by-sha256/c2/c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5/quake_mirrored_v1.1.zip"
        Mirror  = "https://x901.net/quaddictedfiles/quake_mirrored_v1.1.zip"
        Sha256  = "c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5"
    },
    @{
        Label   = "MC Quake Retrojam 3 (mc_retrojam3.zip)"
        Dest    = Join-Path $RepoRoot "assets\mc_retrojam3\mc_retrojam3.zip"
        Primary = "https://www.quaddicted.com/files/by-sha256/28/28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe/mc_retrojam3.zip"
        Mirror  = "https://x901.net/quaddictedfiles/mc_retrojam3.zip"
        Sha256  = "28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe"
    },
    @{
        Label   = "MC Quake 30th Jam (mc_q30th_jam.zip)"
        Dest    = Join-Path $RepoRoot "assets\mc_q30th_jam\mc_q30th_jam.zip"
        Primary = "https://www.quaddicted.com/files/by-sha256/19/195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6/mc_q30th_jam.zip"
        Mirror  = "https://x901.net/quaddictedfiles/mc_q30th_jam.zip"
        Sha256  = "195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6"
    }
)

function Fetch-VerifiedZip {
    param(
        [string]$Dest,
        [string]$ExpectedSha,
        [string]$PrimaryUrl,
        [string]$MirrorUrl,
        [string]$Label
    )

    $Parent = Split-Path -Parent $Dest
    New-Item -ItemType Directory -Force -Path $Parent | Out-Null

    if (Test-Path $Dest) {
        $Existing = (Get-FileHash -Path $Dest -Algorithm SHA256).Hash.ToLower()
        if ($Existing -eq $ExpectedSha) {
            Write-Host "${Label} already present and SHA-256 verified (${Existing})."
            return
        }
        Write-Host "Existing ${Label} hash mismatch (${Existing}); re-downloading..."
    }

    Write-Host "Downloading ${Label}..."
    try {
        Invoke-WebRequest -Uri $PrimaryUrl -OutFile $Dest
    } catch {
        Write-Host "Primary URL failed for ${Label}; trying mirror..."
        Invoke-WebRequest -Uri $MirrorUrl -OutFile $Dest
    }

    $Actual = (Get-FileHash -Path $Dest -Algorithm SHA256).Hash.ToLower()
    if ($Actual -ne $ExpectedSha) {
        Remove-Item -Force $Dest -ErrorAction SilentlyContinue
        throw "SHA-256 mismatch for ${Label}! Expected ${ExpectedSha}, got ${Actual}"
    }
    Write-Host "Verified ${Label} (SHA-256: ${Actual})."
}

New-Item -ItemType Directory -Force -Path $LqDir | Out-Null

# 1) LibreQuake v0.10-beta base assets
if (-not (Test-Path (Join-Path $LqDir "id1")) -and -not (Test-Path (Join-Path $LqDir "lite\id1")) -and -not (Test-Path (Join-Path $LqDir "pak0.pak"))) {
    $TmpZip = Join-Path ([System.IO.Path]::GetTempPath()) ("librequake-" + [System.Guid]::NewGuid().ToString("N") + ".zip")
    try {
        Write-Host "Downloading LibreQuake v0.10-beta (lite.zip)..."
        Invoke-WebRequest -Uri $LqUrl -OutFile $TmpZip
        Expand-Archive -Path $TmpZip -DestinationPath $LqDir -Force
        Write-Host "Extracted LibreQuake assets into ${LqDir}."
    }
    finally {
        Remove-Item -Force $TmpZip -ErrorAction SilentlyContinue
    }
} else {
    Write-Host "LibreQuake assets already present in ${LqDir}."
}

# 2) Directly hosted map packs
foreach ($Pack in $Packs) {
    Fetch-VerifiedZip -Dest $Pack.Dest -ExpectedSha $Pack.Sha256 -PrimaryUrl $Pack.Primary -MirrorUrl $Pack.Mirror -Label $Pack.Label
}

Write-Host "Asset fetch complete."
