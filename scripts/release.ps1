<#
.SYNOPSIS
    Reproducible release build script for NOTCHelemetry (EXE + optional WiX MSI + SHA-256).
.DESCRIPTION
    Remaps local workspace, Cargo, and Rustup paths at runtime via RUSTFLAGS so no machine
    or username paths are embedded in the compiled release binary or installer.
.PARAMETER SkipMsi
    Build only NOTCHelemetry.exe and skip WiX MSI creation.
.PARAMETER DownloadWix
    Download portable WiX Toolset v3.14 into $env:TEMP if candle.exe/light.exe are not on PATH.
.PARAMETER OutDir
    Output directory for the built .msi (defaults to .\dist).
.PARAMETER UpdateManifests
    Stamp the built version, release date, and SHA-256 hashes into packaging/winget and packaging/scoop manifests.
#>
[CmdletBinding()]
param(
    [switch]$SkipMsi,
    [switch]$DownloadWix,
    [string]$OutDir = "",
    [switch]$UpdateManifests
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist"
}

# Read version from Cargo.toml
$cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "Could not parse version from Cargo.toml"
}

# Runtime path remapping so local paths / usernames never leak into binaries
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }

$remapFlags = @(
    "--remap-path-prefix=$RepoRoot=."
    "--remap-path-prefix=$cargoHome=.cargo"
    "--remap-path-prefix=$rustupHome=.rustup"
    "-C", "link-arg=/DEBUG:NONE"
)
if ($env:USERPROFILE) {
    $remapFlags += "--remap-path-prefix=$($env:USERPROFILE)=~"
}

$prevRustflags = $env:RUSTFLAGS
$env:RUSTFLAGS = ($remapFlags -join " ")
if ($prevRustflags) {
    $env:RUSTFLAGS = "$prevRustflags $($env:RUSTFLAGS)"
}

Write-Host "Building NOTCHelemetry v$Version (release) with path remapping..."
Push-Location $RepoRoot
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
} finally {
    Pop-Location
    $env:RUSTFLAGS = $prevRustflags
}

$exePath = Join-Path $RepoRoot "target\release\NOTCHelemetry.exe"
if (-not (Test-Path $exePath)) {
    throw "Expected release binary not found at $exePath"
}

$exeHash = (Get-FileHash -Algorithm SHA256 -Path $exePath).Hash.ToLowerInvariant()
Write-Host ""
Write-Host "EXE:    $exePath"
Write-Host "SHA256: $exeHash"

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$checksumLines = @("$exeHash  NOTCHelemetry.exe")

if ($SkipMsi) {
    Set-Content -Path (Join-Path $OutDir "SHA256SUMS.txt") -Value $checksumLines -Encoding ascii
    exit 0
}

# Locate WiX v3 candle.exe & light.exe
$candle = Get-Command "candle.exe" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
$light = Get-Command "light.exe" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
$tempWixDir = $null

if (-not $candle -or -not $light) {
    foreach ($candidate in @(
        (Join-Path ${env:ProgramFiles(x86)} "WiX Toolset v3.14\bin"),
        (Join-Path ${env:ProgramFiles(x86)} "WiX Toolset v3.11\bin")
    )) {
        if ((Test-Path (Join-Path $candidate "candle.exe")) -and (Test-Path (Join-Path $candidate "light.exe"))) {
            $candle = Join-Path $candidate "candle.exe"
            $light = Join-Path $candidate "light.exe"
            break
        }
    }
}

if ((-not $candle -or -not $light) -and $DownloadWix) {
    $ProgressPreference = "SilentlyContinue"
    $tempWixDir = Join-Path $env:TEMP ("wix314_notch_" + [guid]::NewGuid().ToString("N").Substring(0, 8))
    $wixZip = Join-Path $env:TEMP "wix314-binaries.zip"
    Write-Host "Downloading portable WiX Toolset v3.14..."
    Invoke-WebRequest -Uri "https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip" -OutFile $wixZip
    Expand-Archive -Path $wixZip -DestinationPath $tempWixDir -Force
    Remove-Item $wixZip -ErrorAction SilentlyContinue
    $candle = Join-Path $tempWixDir "candle.exe"
    $light = Join-Path $tempWixDir "light.exe"
}

if (-not $candle -or -not $light) {
    Write-Warning "WiX Toolset v3 (candle.exe / light.exe) not found. Install WiX v3.14 or re-run with -DownloadWix to build the MSI."
    exit 0
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$wixObj = Join-Path $env:TEMP "NOTCHelemetry.wixobj"
$msiPath = Join-Path $OutDir "NOTCHelemetry-$Version-x64.msi"
$wixPdb = Join-Path $OutDir "NOTCHelemetry-$Version-x64.wixpdb"

Push-Location (Join-Path $RepoRoot "installer")
try {
    & $candle -arch x64 -o $wixObj NOTCHelemetry.wxs
    if ($LASTEXITCODE -ne 0) { throw "candle.exe failed" }
    & $light -ext WixUIExtension -o $msiPath $wixObj
    if ($LASTEXITCODE -ne 0) { throw "light.exe failed" }
} finally {
    Pop-Location
    Remove-Item $wixObj -ErrorAction SilentlyContinue
    Remove-Item $wixPdb -ErrorAction SilentlyContinue
    if ($tempWixDir) {
        Remove-Item $tempWixDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$msiHash = (Get-FileHash -Algorithm SHA256 -Path $msiPath).Hash.ToLowerInvariant()
$msiHashUpper = $msiHash.ToUpperInvariant()
$msiFileName = "NOTCHelemetry-$Version-x64.msi"
Write-Host ""
Write-Host "MSI:    $msiPath"
Write-Host "SHA256: $msiHash"

$checksumLines += "$msiHash  $msiFileName"
$sumsPath = Join-Path $OutDir "SHA256SUMS.txt"
Set-Content -Path $sumsPath -Value $checksumLines -Encoding ascii
Write-Host "SUMS:   $sumsPath"

if ($UpdateManifests) {
    $releaseDate = (Get-Date -Format "yyyy-MM-dd")
    $wingetDir = Join-Path $RepoRoot "packaging\winget"
    $wgVersion = Join-Path $wingetDir "MarlGian.NOTCHelemetry.yaml"
    $wgInstaller = Join-Path $wingetDir "MarlGian.NOTCHelemetry.installer.yaml"
    $wgLocale = Join-Path $wingetDir "MarlGian.NOTCHelemetry.locale.en-US.yaml"
    $scoopFile = Join-Path $RepoRoot "packaging\scoop\notchelemetry.json"

    if (Test-Path $wgVersion) {
        $c = Get-Content $wgVersion -Raw
        $c = [regex]::Replace($c, '(?m)^PackageVersion:\s*.*$', "PackageVersion: $Version")
        [System.IO.File]::WriteAllText($wgVersion, $c, [System.Text.UTF8Encoding]::new($false))
    }
    if (Test-Path $wgInstaller) {
        $c = Get-Content $wgInstaller -Raw
        $c = [regex]::Replace($c, '(?m)^PackageVersion:\s*.*$', "PackageVersion: $Version")
        $c = [regex]::Replace($c, '(?m)^ReleaseDate:\s*.*$', "ReleaseDate: $releaseDate")
        $c = [regex]::Replace($c, '(?m)^(\s*DisplayVersion:\s*).*$', "`${1}$Version.0")
        $c = [regex]::Replace($c, '(?m)^(\s*InstallerUrl:\s*).*$', "`${1}https://github.com/marlgian/notchelemetry/releases/download/v$Version/$msiFileName")
        $c = [regex]::Replace($c, '(?m)^(\s*InstallerSha256:\s*).*$', "`${1}$msiHashUpper")
        [System.IO.File]::WriteAllText($wgInstaller, $c, [System.Text.UTF8Encoding]::new($false))
    }
    if (Test-Path $wgLocale) {
        $c = Get-Content $wgLocale -Raw
        $c = [regex]::Replace($c, '(?m)^PackageVersion:\s*.*$', "PackageVersion: $Version")
        $c = [regex]::Replace($c, '(?m)^ReleaseNotesUrl:\s*.*$', "ReleaseNotesUrl: https://github.com/marlgian/notchelemetry/releases/tag/v$Version")
        [System.IO.File]::WriteAllText($wgLocale, $c, [System.Text.UTF8Encoding]::new($false))
    }
    if (Test-Path $scoopFile) {
        $c = Get-Content $scoopFile -Raw
        $c = [regex]::Replace($c, '"version":\s*"[^"]*"', "`"version`": `"$Version`"")
        $c = [regex]::Replace($c, '("64bit":\s*\{\s*"url":\s*)"[^"]*"', "`$1`"https://github.com/marlgian/notchelemetry/releases/download/v$Version/NOTCHelemetry.exe`"")
        $c = [regex]::Replace($c, '"hash":\s*"[^"]*"', "`"hash`": `"$exeHash`"")
        [System.IO.File]::WriteAllText($scoopFile, $c, [System.Text.UTF8Encoding]::new($false))
    }
    Write-Host "Updated WinGet & Scoop manifests for v$Version."
}
