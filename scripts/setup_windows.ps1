# SPDX-License-Identifier: MIT OR Apache-2.0
# ASCII source for both Windows PowerShell 5.1 and PowerShell 7. Run from any folder.
[CmdletBinding()]
param(
    [switch]$CheckOnly,
    [switch]$InstallTools,
    [switch]$SkipTests,
    [switch]$SkipPackage,
    [switch]$SkipInstaller
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$Desktop = Join-Path $Root 'apps\desktop-tauri\src-tauri'
$ReportDir = Join-Path $Root 'target\dist\windows'
$Report = Join-Path $ReportDir 'windows-verify-report.txt'
$Utf8 = New-Object System.Text.UTF8Encoding($false)
$Missing = New-Object 'System.Collections.Generic.List[string]'
$PreviousOffline = $env:CARGO_NET_OFFLINE
$PreviousTarget = $env:CARGO_TARGET_DIR
$ExitStatus = 1
$Step = 'prerequisites'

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

function Write-GyReceipt([string]$Text) {
    Write-Host $Text
    [IO.File]::AppendAllText($Report, $Text + [Environment]::NewLine, $Utf8)
}

function Test-GyTool([string]$Name) {
    return $null -ne (Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue)
}

function Test-GyRequirement([string]$Name, [bool]$Ready) {
    if ($Ready) { Write-GyReceipt "[OK] $Name" }
    else { $Missing.Add($Name); Write-GyReceipt "[MISSING] $Name" }
}

function Invoke-GyTool([string]$File, [string[]]$Arguments) {
    $script:Step = "$([IO.Path]::GetFileName($File)) $($Arguments[0])"
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File exited with $LASTEXITCODE" }
}

function Get-GyWebViewVersion {
    # Evergreen Runtime can be registered per machine (including WOW64) or per user.
    foreach ($base in @('HKLM:\SOFTWARE\WOW6432Node', 'HKLM:\SOFTWARE', 'HKCU:\SOFTWARE')) {
        $clients = Join-Path $base 'Microsoft\EdgeUpdate\Clients'
        foreach ($entry in (Get-ChildItem -LiteralPath $clients -ErrorAction SilentlyContinue)) {
            if ($entry.GetValue('name') -like '*WebView2*') {
                $version = [string]$entry.GetValue('pv')
                if ($version -and $version -ne '0.0.0.0') { return $version }
            }
        }
    }
    foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles, $env:LOCALAPPDATA)) {
        if (-not $base) { continue }
        $exe = Get-ChildItem -Path (Join-Path $base 'Microsoft\EdgeWebView\Application\*\msedgewebview2.exe') -File -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($exe) { return $exe.Directory.Name }
    }
}

function Test-GyInstallerTool([string]$Name, [string]$Exe, [string]$Cache) {
    $cached = Get-ChildItem -Path (Join-Path $env:LOCALAPPDATA "tauri\$Cache\$Exe") -File -ErrorAction SilentlyContinue
    if ((Test-GyTool $Exe) -or $cached) { Write-GyReceipt "[OK] $Name (PATH or Tauri cache)" }
    else { Write-GyReceipt "[INFO] $Name not detected. Tauri CLI may download it on the first installer build." }
}

function Test-GyDependencyTree([switch]$Shell) {
    $options = @('tree', '--locked', '-e', 'normal', '--prefix', 'none')
    if ($Shell) { $options += @('--depth', '1') }
    $tree = @(Invoke-GyTool 'cargo' $options)
    if (-not $tree.Count) { throw 'cargo tree returned no dependencies' }
    if ($Shell) {
        foreach ($plugin in @('tauri-plugin-dialog','tauri-plugin-notification','tauri-plugin-opener')) {
            if (-not ($tree -match "^$plugin v2\.")) { throw "Missing desktop plugin $plugin v2" }
            Write-GyReceipt "[OK] $plugin v2"
        }
    } else {
        if ($tree -match '^(tauri|wry|tao|webkit2gtk|gtk|electron)(-|\s)') { throw 'Unexpected GUI dependency in root' }
        Write-GyReceipt '[PASS] ROOT_TREE_ZERO_GUI_OK'
    }
}

[IO.Directory]::CreateDirectory($ReportDir) | Out-Null
[IO.File]::WriteAllText($Report, '', $Utf8)
Push-Location -LiteralPath $Root
try {
    $env:CARGO_NET_OFFLINE = 'false'
    Write-GyReceipt "GridYard Windows $(Get-Date -Format o) / $([Environment]::OSVersion.VersionString) / PowerShell $($PSVersionTable.PSVersion)"
    if ($env:OS -ne 'Windows_NT') { $ExitStatus = 2; throw 'Run on Windows x64' }
    foreach ($tool in @('git','node','npm.cmd','rustup','cargo','rustc')) {
        Test-GyRequirement $tool (Test-GyTool $tool)
    }
    if (Test-GyTool 'git') { Write-GyReceipt "Revision $(Invoke-GyTool 'git' @('rev-parse','--short','HEAD'))" }
    $python = Find-GyPython
    Test-GyRequirement 'Python 3.10+ (isolated mode)' ($null -ne $python)
    if ($null -ne $python) {
        $Py = $python.File
        $PyFlags = $python.Flags
        Write-GyReceipt "$(Invoke-GyTool $Py ($PyFlags + @('--version')))"
    }
    if (Test-GyTool 'node') {
        $nodeVersion = Invoke-GyTool 'node' @('--version')
        Test-GyRequirement "Node.js 22+ ($nodeVersion)" ([int]($nodeVersion.TrimStart('v').Split('.')[0]) -ge 22)
    }
    $msvc = Test-GyTool 'cl.exe'
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if ((-not $msvc) -and (Test-Path -LiteralPath $vswhere)) {
        $vs = Invoke-GyTool $vswhere @('-latest','-products','*','-requires','Microsoft.VisualStudio.Component.VC.Tools.x86.x64','-property','installationPath')
        $msvc = -not [string]::IsNullOrWhiteSpace($vs)
    }
    Test-GyRequirement 'VS Build Tools with C++ x64' $msvc
    $webView = Get-GyWebViewVersion
    Test-GyRequirement "WebView2 Runtime $webView (installer skips runtime)" ([bool]$webView)
    Test-GyInstallerTool 'WiX' 'candle.exe' 'WixTools*'
    Test-GyInstallerTool 'WiX' 'light.exe' 'WixTools*'
    Test-GyInstallerTool 'NSIS' 'makensis.exe' 'NSIS*'
    Write-GyReceipt "Optional cargo-tauri available: $(Test-GyTool 'cargo-tauri')"
    Write-GyReceipt 'One instance per canonical data directory: Local\GridYard-Next.SingleInstance.<hash16>'
    if (Test-GyTool 'rustc') {
        $rust = Invoke-GyTool 'rustc' @('-vV')
        Test-GyRequirement 'x86_64-pc-windows-msvc' ([bool]($rust -match '^host: x86_64-pc-windows-msvc$'))
        Write-GyReceipt $rust[0]
        Test-GyRequirement 'Rust >= 1.100' ($rust[0] -match '^rustc (\d+\.\d+\.\d+)' -and [version]$Matches[1] -ge [version]'1.100.0')
    }
    if ($InstallTools -and -not $CheckOnly -and $Missing.Count -eq 0) {
        Invoke-GyTool 'rustup' @('component','add','clippy','rustfmt')
        if (-not (Test-GyTool 'cargo-deny')) { Invoke-GyTool 'cargo' @('install','cargo-deny','--locked') }
        if (-not (Test-GyTool 'tsc.cmd')) { Invoke-GyTool 'npm.cmd' @('install','-g','typescript@5') }
        if (-not ((Test-GyTool 'license-checker.cmd') -or (Test-GyTool 'license-checker-rseidelsohn.cmd'))) {
            Invoke-GyTool 'npm.cmd' @('install','-g','license-checker-rseidelsohn')
        }
    }
    if (Test-GyTool 'rustup') {
        $installed = Invoke-GyTool 'rustup' @('component','list','--installed')
        foreach ($component in @('clippy','rustfmt')) {
            Test-GyRequirement $component ([bool]($installed -match "^$component-"))
        }
    }
    Test-GyRequirement 'cargo-deny' (Test-GyTool 'cargo-deny')
    Test-GyRequirement 'TypeScript' (Test-GyTool 'tsc.cmd')
    Test-GyRequirement 'license-checker' ((Test-GyTool 'license-checker.cmd') -or (Test-GyTool 'license-checker-rseidelsohn.cmd'))
    if ($Missing.Count) {
        $ExitStatus = 2
        $Step = 'prerequisites'
        throw "Missing prerequisites. See WINDOWS-START-HERE.md ($($Missing -join ', '))"
    }
    if ($CheckOnly) {
        Write-GyReceipt '[PASS] Prerequisites only. No install, tests or package.'
    } else {
        if ($SkipTests) { Write-GyReceipt '[SKIP] Frontend and Rust test suites' }
        Invoke-GyTool $Py ($PyFlags + @('scripts\render_brand_icons.py','--check'))
        Invoke-GyTool $Py ($PyFlags + @('scripts\render_brand_icons.py','--self-test'))
        Invoke-GyTool $Py ($PyFlags + @('scripts\generate_sbom.py','--self-test'))
        Push-Location -LiteralPath (Join-Path $Root 'apps\web-ui')
        try {
            Invoke-GyTool 'npm.cmd' @('ci')
            if ($Root -match '[\s&()]') { Invoke-GyTool 'tsc.cmd' @('-p','tsconfig.json') }
            else { Invoke-GyTool 'node' @('scripts/typecheck.mjs') }
            Invoke-GyTool 'node' @('scripts/build.mjs','--check-portal')
            if (-not $SkipTests) {
                $testFiles = @(Get-ChildItem -LiteralPath tests -File -Filter '*.test.mjs' | Sort-Object Name | ForEach-Object { $_.FullName })
                if (-not $testFiles.Count) { throw 'No frontend tests found' }
                Invoke-GyTool 'node' (@('--test') + $testFiles + '..\..\crates\gridyard-web-portal\tests\panel_fingerprint.test.mjs')
            }
        } finally { Pop-Location }
        Write-GyReceipt '[PASS] Frontend and embedded portal parity'
        $env:CARGO_TARGET_DIR = Join-Path $Root 'target\p1'
        Test-GyDependencyTree
        Invoke-GyTool 'cargo' @('fmt','--all','--','--check')
        Invoke-GyTool 'cargo' @('clippy','--locked','--workspace','--all-targets','--','-D','warnings')
        foreach ($package in @('gridyard-fs-atomic','gridyard-net','gridyard-web-portal')) {
            $feature = if ($package -eq 'gridyard-web-portal') { 'test-util' } else { 'audit-guard' }
            Invoke-GyTool 'cargo' @('clippy','--locked','-p',$package,'--features',$feature,'--all-targets','--','-D','warnings')
        }
        if (-not $SkipTests) { Invoke-GyTool 'cargo' @('test','--locked','--workspace') }
        Invoke-GyTool 'cargo' @('deny','--locked','check','licenses')
        Write-GyReceipt '[PASS] Root workspace'
        Push-Location -LiteralPath $Desktop
        try {
            $env:CARGO_TARGET_DIR = Join-Path $Root 'target\p1-tauri'
            Test-GyDependencyTree -Shell
            Invoke-GyTool 'cargo' @('fmt','--','--check')
            Invoke-GyTool 'cargo' @('clippy','--locked','--all-targets','--','-D','warnings')
            if (-not $SkipTests) { Invoke-GyTool 'cargo' @('test','--locked') }
            Invoke-GyTool 'cargo' @('deny','--locked','check','licenses')
        } finally { Pop-Location }
        Write-GyReceipt '[PASS] Desktop shell'
        $env:CARGO_TARGET_DIR = $PreviousTarget
        if ($SkipPackage) {
            Write-GyReceipt '[SKIP] Package'
            Invoke-GyTool $Py ($PyFlags + @('scripts\generate_sbom.py','--online','--output','target\windows-verify-sbom.json','--check-licenses'))
        } else {
            $Step = 'package_windows.ps1'
            & (Join-Path $PSScriptRoot 'package_windows.ps1') -SkipTests -SkipInstaller:$SkipInstaller
            Write-GyReceipt '[PASS] Package (see SHA256SUMS.txt for actual artifacts)'
        }
        Write-GyReceipt 'Manual checks remain: WebView2 / notifications / Explorer / P0-B2 / P0-M2 / P0-A.'
    }
    $ExitStatus = 0
} catch {
    $failure = if ($ExitStatus -eq 2) { 'BLOCKED' } else { 'FAIL' }
    Write-GyReceipt "[$failure] $Step (status $ExitStatus)"
    Write-Warning $_.Exception.Message
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $PreviousTarget
    $env:CARGO_NET_OFFLINE = $PreviousOffline
    Write-Host "Report: $Report"
}
exit $ExitStatus
