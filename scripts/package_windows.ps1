# SPDX-License-Identifier: MIT OR Apache-2.0
# Windows x64, PowerShell 5.1 or 7+. The portable zip never needs an installer tool.
[CmdletBinding()]
param(
    [string]$OutDir = '',
    [switch]$SkipTests,
    [switch]$SkipInstaller,
    [switch]$RequireInstaller,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($SkipInstaller -and $RequireInstaller) { throw 'Conflicting installer flags' }
$Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$ShellDir = Join-Path $Root 'apps\desktop-tauri\src-tauri'
$Conf = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $ShellDir 'tauri.conf.json') | ConvertFrom-Json
$Version = $Conf.version
$PrevTarget = $env:CARGO_TARGET_DIR
$PrevOffline = $env:CARGO_NET_OFFLINE
$Utf8 = New-Object System.Text.UTF8Encoding($false)

function Find-GyPython {
    # A Windows app-execution alias can be discoverable without a working Python.
    foreach ($exe in @('py', 'python', 'python3')) {
        if (-not (Get-Command $exe -CommandType Application -ErrorAction SilentlyContinue)) { continue }
        $flags = @('-I')
        if ($exe -eq 'py') { $flags = @('-3', '-I') }
        try {
            $null = & $exe @flags '-c' 'import sys; sys.exit(sys.version_info < (3, 10))' 2>$null
            if ($LASTEXITCODE -eq 0) { return @{ File = $exe; Flags = $flags } }
        } catch { continue }
    }
    return $null
}

function Get-GyAbsolutePath([string]$Value, [string]$Default) {
    if ([string]::IsNullOrWhiteSpace($Value)) { return Join-Path $Root $Default }
    return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Value)
}

function Invoke-GyNative([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File $($Arguments[0]) failed with exit code $LASTEXITCODE" }
}

$OutDir = Get-GyAbsolutePath $OutDir 'target\dist\windows'
$CoreTarget = Get-GyAbsolutePath $PrevTarget 'target\p1'
$ShellTarget = Get-GyAbsolutePath $env:GY_TAURI_TARGET_DIR 'target\p1-tauri'
$PortableName = "gridyard-desktop_${Version}_windows-x64-portable.zip"
$Installer = (-not $SkipInstaller) -and ($null -ne (Get-Command cargo-tauri -CommandType Application -ErrorAction SilentlyContinue))
Write-Host "GridYard $Version -> $OutDir (zip, server, SBOM, NSIS/MSI=$Installer)"
if ($DryRun) { return }
if ($env:OS -ne 'Windows_NT') { throw 'Build on Windows x64 or use -DryRun' }
if ($RequireInstaller -and -not $Installer) { throw 'Release requires cargo-tauri v2' }

$python = Find-GyPython
if ($null -eq $python) { throw 'Python 3.10+ with isolated mode is required' }
$Py = $python.File
$PyFlags = $python.Flags
$Stage = Join-Path $OutDir ('.stage-' + [guid]::NewGuid().ToString('N'))
$Portable = Join-Path $Stage 'portable'
$Sbom = Join-Path $Stage 'sbom.json'
$Names = @('gridyard-server.exe', $PortableName, 'sbom.json')
Push-Location -LiteralPath $Root
try {
    if (-not $env:CARGO_NET_OFFLINE) { $env:CARGO_NET_OFFLINE = 'false' }
    if (-not ((Invoke-GyNative 'rustc' @('-vV')) -match '^host: x86_64-pc-windows-msvc$')) {
        throw 'The x64 artifact requires a native x86_64-pc-windows-msvc host and target'
    }
    if ($env:CARGO_BUILD_TARGET) { throw 'Unset CARGO_BUILD_TARGET to use the native release directory' }
    [IO.Directory]::CreateDirectory($Portable) | Out-Null
    Push-Location -LiteralPath (Join-Path $Root 'apps\web-ui')
    try {
        Invoke-GyNative 'npm.cmd' @('ci')
        if ($Root -match '[\s&()]') { Invoke-GyNative 'tsc.cmd' @('-p','tsconfig.json') }
        else { Invoke-GyNative 'node' @('scripts/typecheck.mjs') }
        Invoke-GyNative 'node' @('scripts/build.mjs','--check-portal')
        if (-not $SkipTests) {
            $testFiles = @(Get-ChildItem -LiteralPath tests -File -Filter '*.test.mjs' | Sort-Object Name | ForEach-Object { $_.FullName })
            if (-not $testFiles.Count) { throw 'No frontend tests found' }
            Invoke-GyNative 'node' (@('--test') + $testFiles + '..\..\crates\gridyard-web-portal\tests\panel_fingerprint.test.mjs')
        }
    } finally { Pop-Location }
    Invoke-GyNative $Py ($PyFlags + @('scripts/render_brand_icons.py','--check'))
    $Mode = if ($env:CARGO_NET_OFFLINE -eq 'true') { '--offline' } else { '--online' }
    Invoke-GyNative $Py ($PyFlags + @('scripts/generate_sbom.py',$Mode,'--output',$Sbom,'--check-licenses'))
    $env:CARGO_TARGET_DIR = $CoreTarget
    Invoke-GyNative 'cargo' @('build','--release','--locked','-p','gridyard-server')
    Copy-Item -LiteralPath (Join-Path $CoreTarget 'release\gridyard-server.exe') -Destination $Stage
    Push-Location -LiteralPath $ShellDir
    try {
        $env:CARGO_TARGET_DIR = $ShellTarget
        # Match the production mode selected by 'cargo tauri build' for installers.
        Invoke-GyNative 'cargo' @('build','--release','--locked','--features','tauri/custom-protocol')
        Copy-Item -LiteralPath (Join-Path $ShellTarget 'release\gridyard-desktop-tauri.exe') -Destination (Join-Path $Portable 'gridyard-desktop.exe')
        $Resources = @{}
        foreach ($name in @('sbom.json','THIRD_PARTY_NOTICES.md','LICENSE-MIT','LICENSE-APACHE')) {
            $source = if ($name -eq 'sbom.json') { $Sbom } else { Join-Path $Root $name }
            Copy-Item -LiteralPath $source -Destination $Portable
            $Resources[$source] = $name
        }
        $files = @(Get-ChildItem -LiteralPath $Portable -File | ForEach-Object { $_.FullName })
        if ($files.Count -ne 5) { throw 'Portable distribution is incomplete' }
        Compress-Archive -LiteralPath $files -DestinationPath (Join-Path $Stage $PortableName) -CompressionLevel Optimal

        if ($Installer) {
            $config = Join-Path $Stage 'tauri.resources.json'
            $json = @{ bundle = @{ resources = $Resources } } | ConvertTo-Json -Depth 4
            [IO.File]::WriteAllText($config, $json, $Utf8)
            $started = [DateTime]::UtcNow
            Invoke-GyNative 'cargo' @('tauri','build','--bundles','nsis,msi','--config',$config,'--','--locked')
            foreach ($kind in @('nsis','msi')) {
                $folder = Join-Path $ShellTarget "release\bundle\$kind"
                $filter = if ($kind -eq 'msi') { '*.msi' } else { '*-setup.exe' }
                $outputs = @(Get-ChildItem -LiteralPath $folder -File -Filter $filter |
                    Where-Object { $_.LastWriteTimeUtc -ge $started })
                if (-not $outputs.Count) { throw "No fresh $kind installer was produced" }
                foreach ($item in $outputs) {
                    Copy-Item -LiteralPath $item.FullName -Destination $Stage
                    $Names += $item.Name
                }
            }
        } else { Write-Host '[SKIP] NSIS/MSI. Portable build only.' }
    } finally { Pop-Location }

    # Manifest excludes old installers, diagnostic reports and temporary configuration.
    $lines = foreach ($name in ($Names | Sort-Object)) {
        $source = Join-Path $Stage $name
        if ((Get-Item -LiteralPath $source).Length -eq 0) { throw "Empty artifact: $name" }
        Copy-Item -LiteralPath $source -Destination $OutDir -Force
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $OutDir $name)).Hash.ToLowerInvariant()
        "$hash  $name"
    }
    $lf = [char]10
    [IO.File]::WriteAllText((Join-Path $OutDir 'SHA256SUMS.txt'), (($lines -join $lf) + $lf), $Utf8)
    $lines | ForEach-Object { Write-Host $_ }
} finally {
    $env:CARGO_TARGET_DIR = $PrevTarget
    $env:CARGO_NET_OFFLINE = $PrevOffline
    Pop-Location
    if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
}
