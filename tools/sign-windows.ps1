[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$TargetPath
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $TargetPath -PathType Leaf)) {
    throw "Target file to sign does not exist: $TargetPath"
}

$thumbprint = if (-not [string]::IsNullOrWhiteSpace($env:ACUTA_SIGN_THUMBPRINT)) { $env:ACUTA_SIGN_THUMBPRINT } else { $env:RECORDER_SIGN_THUMBPRINT }
$pfxPath = if (-not [string]::IsNullOrWhiteSpace($env:ACUTA_SIGN_PFX_PATH)) { $env:ACUTA_SIGN_PFX_PATH } else { $env:RECORDER_SIGN_PFX_PATH }
$pfxPassword = if (-not [string]::IsNullOrWhiteSpace($env:ACUTA_SIGN_PFX_PASSWORD)) { $env:ACUTA_SIGN_PFX_PASSWORD } else { $env:RECORDER_SIGN_PFX_PASSWORD }
$requireSigningRaw = if (-not [string]::IsNullOrWhiteSpace($env:ACUTA_REQUIRE_SIGNING)) { $env:ACUTA_REQUIRE_SIGNING } else { $env:RECORDER_REQUIRE_SIGNING }
$requireSigning = ($requireSigningRaw -eq "1" -or $requireSigningRaw -eq "true")
$timestampUrl = if (-not [string]::IsNullOrWhiteSpace($env:ACUTA_TIMESTAMP_URL)) {
    $env:ACUTA_TIMESTAMP_URL
} elseif (-not [string]::IsNullOrWhiteSpace($env:RECORDER_TIMESTAMP_URL)) {
    $env:RECORDER_TIMESTAMP_URL
} else {
    "http://timestamp.digicert.com"
}

if ([string]::IsNullOrWhiteSpace($thumbprint) -and [string]::IsNullOrWhiteSpace($pfxPath)) {
    if ($requireSigning) {
        throw "Code signing is required (RECORDER_REQUIRE_SIGNING=1), but neither RECORDER_SIGN_THUMBPRINT nor RECORDER_SIGN_PFX_PATH is set."
    }
    Write-Host "[sign-windows] No signing certificate configured; skipping Authenticode signing for $TargetPath"
    exit 0
}

function Resolve-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $kitsRoot = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    if (Test-Path -LiteralPath $kitsRoot) {
        $found = Get-ChildItem -Path $kitsRoot -Filter signtool.exe -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    throw "signtool.exe not found in PATH or Windows Kits 10 SDK."
}

$signtool = Resolve-SignTool
$argsList = @(
    "sign",
    "/fd", "SHA256",
    "/tr", $timestampUrl,
    "/td", "SHA256",
    "/d", "Acuta"
)

if (-not [string]::IsNullOrWhiteSpace($thumbprint)) {
    $cleanThumb = ($thumbprint -replace '[^0-9a-fA-F]', '')
    if ($cleanThumb.Length -ne 40) {
        throw "RECORDER_SIGN_THUMBPRINT must be a 40-character SHA-1 hex thumbprint."
    }
    $argsList += @("/sha1", $cleanThumb)
} else {
    if (-not (Test-Path -LiteralPath $pfxPath -PathType Leaf)) {
        throw "RECORDER_SIGN_PFX_PATH does not exist: $pfxPath"
    }
    $argsList += @("/f", $pfxPath)
    if (-not [string]::IsNullOrWhiteSpace($pfxPassword)) {
        $argsList += @("/p", $pfxPassword)
    }
}

$argsList += $TargetPath

& $signtool @argsList
if ($LASTEXITCODE -ne 0) {
    throw "signtool.exe exited with code $LASTEXITCODE for $TargetPath"
}

& $signtool verify /pa /q $TargetPath
if ($LASTEXITCODE -ne 0) {
    throw "signtool.exe verify /pa failed with code $LASTEXITCODE for $TargetPath"
}

Write-Host "[sign-windows] Signed and verified: $TargetPath"
