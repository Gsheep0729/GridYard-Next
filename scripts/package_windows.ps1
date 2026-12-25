# SPDX-License-Identifier: MIT OR Apache-2.0
# End-to-end Windows build & packaging script for GridYard-Next (PowerShell 5.1 / 7+).
# Outputs under target\dist\windows\:
#   - gridyard-server.exe (release headless coordinator / blind relay)
#   - gridyard-desktop_<version>_windows-x64-portable.zip (always built; zero extra installer tools needed)
#   - gridyard-desktop_<version>_x64-setup.exe / *.msi (built when Tauri CLI `tauri` is installed)
#   - sbom.json + SHA256SUMS.txt

[CmdletBinding()]
param(
    [string]$OutDir = "",
    [switch]$SkipTests,
    [switch]$SkipInstaller,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "target\dist\windows"
}

$WebUiDir = Join-Path $RepoRoot "apps\web-ui"
$TauriDir = Join-Path $RepoRoot "apps\desktop-tauri\src-tauri"
$TauriConf = Get-Content -Raw -Encoding UTF8 (Join-Path $TauriDir "tauri.conf.json") | ConvertFrom-Json
$Version = [string]$TauriConf.version
$CoreTargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target\p1" }
$TauriTargetDir = if ($env:GY_TAURI_TARGET_DIR) { $env:GY_TAURI_TARGET_DIR } else { Join-Path $RepoRoot "target\p1-tauri" }

function Restore-EnvVar {
    param([string]$Name, [AllowNull()][string]$Value)
    if ($null -eq $Value -or $Value -eq "") {
        Remove-Item "Env:$Name" -ErrorAction SilentlyContinue
    } else {
        Set-Item "Env:$Name" -Value $Value
    }
}

function Run-Step {
    param([string]$Label, [scriptblock]$Action)
    Write-Host "==> $Label"
    if ($DryRun) {
        Write-Host "    [dry-run] skipped execution"
        return
    }
    $global:LASTEXITCODE = 0
    & $Action
    if ($LASTEXITCODE -ne 0) {
        throw "Step failed ($Label) with exit code $LASTEXITCODE"
    }
}

$PrevCargoNetOffline = $env:CARGO_NET_OFFLINE
if ([string]::IsNullOrWhiteSpace($env:CARGO_NET_OFFLINE)) {
    # Override root .cargo/config.toml offline = true for online native builds unless caller opted in.
    $env:CARGO_NET_OFFLINE = "false"
}
try {
Write-Host "==> GridYard Windows packaging pipeline (version=$Version, out=$OutDir)"

# 1. Frontend check, build, and tests
Run-Step "[1/6] apps/web-ui npm ci, typecheck, build --check-portal" {
    Push-Location $WebUiDir
    try {
        npm ci
        if ($LASTEXITCODE -ne 0) { throw "npm ci failed ($LASTEXITCODE)" }
        node scripts/typecheck.mjs
        if ($LASTEXITCODE -ne 0) { throw "typecheck failed ($LASTEXITCODE)" }
        node scripts/build.mjs --check-portal
        if ($LASTEXITCODE -ne 0) { throw "build --check-portal failed ($LASTEXITCODE)" }
        if (-not $SkipTests) {
            $testFiles = @(Get-ChildItem -Path tests -Filter *.test.mjs | Sort-Object Name | ForEach-Object { $_.FullName })
            & node --test @testFiles ..\..\crates\gridyard-web-portal\tests\panel_fingerprint.test.mjs
            if ($LASTEXITCODE -ne 0) { throw "frontend tests failed ($LASTEXITCODE)" }
        }
    } finally {
        Pop-Location
    }
}

# 2. Brand icon check (PNG/SVG/ICO/ICNS)
Run-Step "[2/6] Verify cross-platform brand icons" {
    $python = if (Get-Command py -ErrorAction SilentlyContinue) { "py" } else { "python" }
    if ($python -eq "py") {
        & py -3 (Join-Path $RepoRoot "scripts\render_brand_icons.py") --check
    } else {
        & python (Join-Path $RepoRoot "scripts\render_brand_icons.py") --check
    }
}

# 3. Unified SBOM & license gates
$SbomPath = Join-Path $OutDir "sbom.json"
Run-Step "[3/6] Generate unified SBOM & check licenses" {
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $python = if (Get-Command py -ErrorAction SilentlyContinue) { "py" } else { "python" }
    $sbomScript = Join-Path $RepoRoot "scripts\generate_sbom.py"
    if ($python -eq "py") {
        & py -3 $sbomScript --online --output $SbomPath --check-licenses
    } else {
        & python $sbomScript --online --output $SbomPath --check-licenses
    }
}

# 4. Build gridyard-server release
Run-Step "[4/6] Build gridyard-server.exe (release, locked)" {
    Push-Location $RepoRoot
    $prevTarget = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $CoreTargetDir
        cargo build --release -p gridyard-server --locked
        if ($LASTEXITCODE -ne 0) { throw "gridyard-server build failed ($LASTEXITCODE)" }
        Copy-Item -Force (Join-Path $CoreTargetDir "release\gridyard-server.exe") (Join-Path $OutDir "gridyard-server.exe")
    } finally {
        Restore-EnvVar -Name "CARGO_TARGET_DIR" -Value $prevTarget
        Pop-Location
    }
}

# 5. Build gridyard-desktop-tauri release & portable zip
$DesktopExe = Join-Path $TauriTargetDir "release\gridyard-desktop-tauri.exe"
$PortableZip = Join-Path $OutDir "gridyard-desktop_${Version}_windows-x64-portable.zip"
Run-Step "[5/6] Build gridyard-desktop-tauri.exe (release) and portable zip" {
    Push-Location $TauriDir
    $prevTarget = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $TauriTargetDir
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw "gridyard-desktop-tauri build failed ($LASTEXITCODE)" }
    } finally {
        Restore-EnvVar -Name "CARGO_TARGET_DIR" -Value $prevTarget
        Pop-Location
    }

    $StageDir = Join-Path $OutDir "portable-stage"
    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
    Copy-Item -Force $DesktopExe (Join-Path $StageDir "gridyard-desktop.exe")
    Copy-Item -Force $SbomPath (Join-Path $StageDir "sbom.json")
    Copy-Item -Force (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.md") (Join-Path $StageDir "THIRD_PARTY_NOTICES.md")
    Copy-Item -Force (Join-Path $RepoRoot "LICENSE-MIT") (Join-Path $StageDir "LICENSE-MIT")
    Copy-Item -Force (Join-Path $RepoRoot "LICENSE-APACHE") (Join-Path $StageDir "LICENSE-APACHE")
    if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
    Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $PortableZip -CompressionLevel Optimal
    Remove-Item -Recurse -Force $StageDir
}

# 6. Optional NSIS / MSI installer via cargo-tauri
Run-Step "[6/6] Build Windows NSIS/MSI installer (if cargo-tauri is installed)" {
    if ($SkipInstaller) {
        Write-Host "    skipped by -SkipInstaller"
        return
    }
    $tauriCmd = Get-Command cargo-tauri -ErrorAction SilentlyContinue
    if (-not $tauriCmd) {
        Write-Host "    cargo-tauri not found; portable zip is ready. Install with: cargo install tauri-cli --version '^2' --locked"
        return
    }
    $resourcesConfig = Join-Path $OutDir "tauri.resources.tmp.json"
    $resourcesObj = @{
        bundle = @{
            resources = @{
                $SbomPath = "sbom.json"
                (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.md") = "THIRD_PARTY_NOTICES.md"
                (Join-Path $RepoRoot "LICENSE-MIT") = "LICENSE-MIT"
                (Join-Path $RepoRoot "LICENSE-APACHE") = "LICENSE-APACHE"
            }
        }
    }
    $resourcesJson = $resourcesObj | ConvertTo-Json -Depth 4
    [System.IO.File]::WriteAllText($resourcesConfig, $resourcesJson, (New-Object System.Text.UTF8Encoding($false)))
    Push-Location $TauriDir
    $prevTarget = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $TauriTargetDir
        cargo tauri build --bundles nsis,msi --config $resourcesConfig
        if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed ($LASTEXITCODE)" }
        $bundleDir = Join-Path $TauriTargetDir "release\bundle"
        Get-ChildItem -Path $bundleDir -Recurse -Include *.exe,*.msi -ErrorAction SilentlyContinue | ForEach-Object {
            Copy-Item -Force $_.FullName (Join-Path $OutDir $_.Name)
        }
    } finally {
        Restore-EnvVar -Name "CARGO_TARGET_DIR" -Value $prevTarget
        Remove-Item -Force $resourcesConfig -ErrorAction SilentlyContinue
        Pop-Location
    }
}

if (-not $DryRun) {
    $sumsFile = Join-Path $OutDir "SHA256SUMS.txt"
    $lines = Get-ChildItem -Path $OutDir -File | Where-Object { $_.Name -ne "SHA256SUMS.txt" } | Sort-Object Name | ForEach-Object {
        $hash = (Get-FileHash -Algorithm SHA256 -Path $_.FullName).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    }
    $lines | Set-Content -Encoding ASCII -Path $sumsFile
    Write-Host "==> Checksums written to $sumsFile"
    $lines | ForEach-Object { Write-Host "    $_" }
}
} finally {
    Restore-EnvVar -Name "CARGO_NET_OFFLINE" -Value $PrevCargoNetOffline
}
