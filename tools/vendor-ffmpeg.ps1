[CmdletBinding()]
param(
    [string]$Version = "8.0.1",
    [string]$Destination = ""
)

$ErrorActionPreference = "Stop"
if ([string]::IsNullOrWhiteSpace($Destination)) {
    $scriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }
    $Destination = Join-Path $scriptDir "..\vendor\ffmpeg"
}
$Destination = [System.IO.Path]::GetFullPath($Destination)
$marker = Join-Path $Destination "VERSION"
if ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq $Version)) {
    Write-Host "FFmpeg $Version already vendored at $Destination"
    exit 0
}

$archiveName = "ffmpeg-$Version-full_build-shared.zip"
$zipUrl = "https://github.com/GyanD/codexffmpeg/releases/download/$Version/$archiveName"
$releaseApiUrl = "https://api.github.com/repos/GyanD/codexffmpeg/releases/tags/$Version"

$pinnedHashes = @{
    "8.0.1" = "e4a40b46e3a3f3e5f2ed28352bd1fd6c733ae3808a8743682ef7f0d4e20c7d51"
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("recorder-ffmpeg-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

try {
    $zipPath = Join-Path $tmpDir $archiveName
    Write-Host "Downloading $zipUrl ..."
    $ProgressPreference = "SilentlyContinue"
    Invoke-WebRequest -Uri $zipUrl -OutFile $zipPath

    if ($pinnedHashes.ContainsKey($Version)) {
        $expectedHash = $pinnedHashes[$Version]
    } else {
        $rel = Invoke-RestMethod -Uri $releaseApiUrl -Headers @{ "User-Agent" = "recorder-vendor-ffmpeg" }
        $asset = $rel.assets | Where-Object { $_.name -eq $archiveName } | Select-Object -First 1
        if (-not $asset -or -not $asset.digest) {
            throw "Could not resolve SHA-256 digest for $archiveName from $releaseApiUrl"
        }
        $expectedHash = ($asset.digest -replace '^sha256:', '').Trim().ToLowerInvariant()
    }
    $actualHash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 mismatch for $archiveName (expected $expectedHash, got $actualHash)"
    }

    $extractDir = Join-Path $tmpDir "extracted"
    Expand-Archive -Path $zipPath -DestinationPath $extractDir -Force
    $inner = Get-ChildItem -Path $extractDir -Directory | Select-Object -First 1

    if (Test-Path $Destination) {
        Remove-Item -Path $Destination -Recurse -Force
    }
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    Copy-Item -Path (Join-Path $inner.FullName "*") -Destination $Destination -Recurse -Force
    Set-Content -Path $marker -Value $Version -NoNewline
    Write-Host "Vendored FFmpeg $Version (GPL-3.0) into $Destination"
} finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
