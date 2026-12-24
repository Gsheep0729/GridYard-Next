# SPDX-License-Identifier: MIT OR Apache-2.0
# Turnkey Windows bootstrap, verification, and packaging script for GridYard-Next.
# Compatible with Windows PowerShell 5.1 and PowerShell 7+.
#
# Usage examples:
#   .\scripts\setup_windows.ps1 -CheckOnly
#   .\scripts\setup_windows.ps1 -InstallTools
#   .\scripts\setup_windows.ps1 -InstallTools -SkipInstaller

[CmdletBinding()]
param(
    [switch]$CheckOnly,
    [switch]$InstallTools,
    [switch]$SkipTests,
    [switch]$SkipPackage,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..")).Path
$DistDir = Join-Path $RepoRoot "target\dist\windows"
$ReportPath = Join-Path $DistDir "windows-verify-report.txt"
$Results = New-Object System.Collections.Generic.List[string]
$MissingHard = New-Object System.Collections.Generic.List[string]
$MissingTools = New-Object System.Collections.Generic.List[string]
$HadFailure = $false

function Add-Report {
    param([string]$Line)
    Write-Host $Line
    [void]$Results.Add($Line)
}

function Restore-EnvVar {
    param([string]$Name, [AllowNull()][string]$Value)
    if ($null -eq $Value -or $Value -eq "") {
        Remove-Item "Env:$Name" -ErrorAction SilentlyContinue
    } else {
        Set-Item "Env:$Name" -Value $Value
    }
}

function Test-CommandExists {
    param([string]$Name)
    return ($null -ne (Get-Command $Name -ErrorAction SilentlyContinue))
}

function Get-WebView2Version {
    $clientId = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    $keys = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$clientId",
        "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$clientId",
        "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$clientId"
    )
    foreach ($k in $keys) {
        if (Test-Path $k) {
            $item = Get-ItemProperty -Path $k -ErrorAction SilentlyContinue
            if ($null -ne $item -and $null -ne $item.pv -and [string]$item.pv -ne "0.0.0.0") {
                return [string]$item.pv
            }
        }
    }
    return $null
}

function Get-PythonCommand {
    if (Test-CommandExists "py") {
        return @("py", "-3")
    }
    if (Test-CommandExists "python") {
        return @("python")
    }
    return $null
}

function Invoke-Step {
    param(
        [string]$Name,
        [string]$WorkDir,
        [scriptblock]$Action
    )
    Write-Host ""
    Write-Host "==> $Name"
    Push-Location $WorkDir
    try {
        $global:LASTEXITCODE = 0
        & $Action
        if ($LASTEXITCODE -ne 0) {
            throw "Command exited with code $LASTEXITCODE"
        }
        Add-Report ("[PASS] {0}" -f $Name)
        return $true
    } catch {
        Add-Report ("[FAIL] {0}: {1}" -f $Name, $_.Exception.Message)
        $script:HadFailure = $true
        return $false
    } finally {
        Pop-Location
    }
}

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
Add-Report ("GridYard-Next Windows Verification Report ({0})" -f (Get-Date -Format "o"))
Add-Report ("RepoRoot: {0}" -f $RepoRoot)
Add-Report ("OS: {0}" -f [System.Environment]::OSVersion.VersionString)
Add-Report ("PSVersion: {0}" -f $PSVersionTable.PSVersion.ToString())
Add-Report ""
Add-Report "--- Environment Check ---"

if (Test-CommandExists "git") {
    $gitVer = (git --version) -join " "
    $headSha = (git -C $RepoRoot rev-parse --short HEAD) -join ""
    $branch = (git -C $RepoRoot branch --show-current) -join ""
    Add-Report ("[OK] git: {0} (branch={1}, HEAD={2})" -f $gitVer, $branch, $headSha)
} else {
    Add-Report "[MISSING] git -> winget install Git.Git"
    [void]$MissingHard.Add("git")
}

# Check MSVC C++ Build Tools (via vswhere or link.exe)
$vsWhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$msvcFound = $false
if (Test-CommandExists "cl") {
    $msvcFound = $true
    Add-Report "[OK] MSVC cl.exe found on PATH"
} elseif (Test-Path $vsWhere) {
    $vsPath = (& $vsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath) -join ""
    if (-not [string]::IsNullOrWhiteSpace($vsPath)) {
        $msvcFound = $true
        Add-Report ("[OK] Visual Studio C++ Build Tools: {0}" -f $vsPath)
    }
}
if (-not $msvcFound) {
    Add-Report "[MISSING] MSVC C++ Build Tools -> winget install Microsoft.VisualStudio.2022.BuildTools --override '--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'"
    [void]$MissingHard.Add("msvc-build-tools")
}

# Check Rust toolchain
if ((Test-CommandExists "rustc") -and (Test-CommandExists "cargo")) {
    $rustcVer = (rustc --version) -join " "
    $cargoVer = (cargo --version) -join " "
    Add-Report ("[OK] Rust: {0} / {1}" -f $rustcVer, $cargoVer)
    if ($rustcVer -match "rustc\s+(\d+)\.(\d+)") {
        $maj = [int]$Matches[1]
        $min = [int]$Matches[2]
        if (($maj -lt 1) -or (($maj -eq 1) -and ($min -lt 100))) {
            Add-Report "[WARN] Rust < 1.100 detected (root workspace requires edition 2024 / rust-version 1.100); run: rustup update stable"
            [void]$MissingTools.Add("rust-update")
        }
    }
    $clippyOk = $false
    $rustfmtOk = $false
    if (Test-CommandExists "rustup") {
        $comps = (rustup component list --installed) -join "`n"
        $clippyOk = $comps -match "clippy"
        $rustfmtOk = $comps -match "rustfmt"
    }
    if ($clippyOk) { Add-Report "[OK] rustup component: clippy" } else { Add-Report "[MISSING] clippy -> rustup component add clippy"; [void]$MissingTools.Add("clippy") }
    if ($rustfmtOk) { Add-Report "[OK] rustup component: rustfmt" } else { Add-Report "[MISSING] rustfmt -> rustup component add rustfmt"; [void]$MissingTools.Add("rustfmt") }
} else {
    Add-Report "[MISSING] rustc/cargo -> winget install Rustlang.Rustup"
    [void]$MissingHard.Add("rust")
}

# Check Node.js / npm
if ((Test-CommandExists "node") -and (Test-CommandExists "npm")) {
    $nodeVer = (node --version) -join " "
    Add-Report ("[OK] Node.js: {0}" -f $nodeVer)
} else {
    Add-Report "[MISSING] node/npm -> winget install OpenJS.NodeJS.LTS"
    [void]$MissingHard.Add("node")
}

# Check Python 3
$pyCmd = Get-PythonCommand
if ($null -ne $pyCmd) {
    $pyExe = $pyCmd[0]
    $pyArgs = @()
    if ($pyCmd.Count -gt 1) { $pyArgs = $pyCmd[1..($pyCmd.Count - 1)] }
    $pyVer = (& $pyExe @pyArgs --version) -join " "
    Add-Report ("[OK] Python: {0}" -f $pyVer)
} else {
    Add-Report "[MISSING] python3 -> winget install Python.Python.3.12"
    [void]$MissingHard.Add("python3")
}

# Check WebView2 Runtime
$wv2 = Get-WebView2Version
if ($null -ne $wv2) {
    Add-Report ("[OK] WebView2 Runtime: {0}" -f $wv2)
} else {
    Add-Report "[WARN] WebView2 Runtime not detected (required to run desktop app; webviewInstallMode is 'skip') -> winget install Microsoft.EdgeWebView2Runtime"
}

# Check CLI audit / build tools
if (Test-CommandExists "cargo-deny") {
    Add-Report "[OK] cargo-deny found"
} else {
    Add-Report "[MISSING] cargo-deny -> cargo install cargo-deny --locked"
    [void]$MissingTools.Add("cargo-deny")
}
if ((Test-CommandExists "tsc") -or (Test-CommandExists "tsc.cmd") -or (Test-Path (Join-Path $RepoRoot "apps\web-ui\node_modules\.bin\tsc.cmd"))) {
    Add-Report "[OK] tsc (TypeScript) found"
} else {
    Add-Report "[MISSING] tsc -> npm install -g typescript@5"
    [void]$MissingTools.Add("typescript")
}
if ((Test-CommandExists "license-checker") -or (Test-CommandExists "license-checker-rseidelsohn")) {
    Add-Report "[OK] license-checker(-rseidelsohn) found"
} else {
    Add-Report "[MISSING] license-checker-rseidelsohn -> npm install -g license-checker-rseidelsohn"
    [void]$MissingTools.Add("license-checker-rseidelsohn")
}
if (Test-CommandExists "cargo-tauri") {
    Add-Report "[OK] cargo-tauri found (NSIS/MSI installer build enabled)"
} else {
    Add-Report "[INFO] cargo-tauri not installed (optional; portable zip always works). Install with: cargo install tauri-cli --version '^2' --locked"
}

if ($InstallTools -and ($MissingHard.Count -eq 0)) {
    Add-Report ""
    Add-Report "--- Installing missing Rust/npm CLI tools ---"
    if ($MissingTools -contains "rust-update") {
        Invoke-Step "rustup update stable" $RepoRoot { rustup update stable } | Out-Null
    }
    if (($MissingTools -contains "clippy") -or ($MissingTools -contains "rustfmt")) {
        Invoke-Step "rustup component add clippy rustfmt" $RepoRoot { rustup component add clippy rustfmt } | Out-Null
    }
    if ($MissingTools -contains "cargo-deny") {
        Invoke-Step "cargo install cargo-deny --locked" $RepoRoot { cargo install cargo-deny --locked } | Out-Null
    }
    if (($MissingTools -contains "typescript") -or ($MissingTools -contains "license-checker-rseidelsohn")) {
        Invoke-Step "npm install -g typescript@5 license-checker-rseidelsohn" $RepoRoot { npm install -g typescript@5 license-checker-rseidelsohn } | Out-Null
    }
}

if ($CheckOnly) {
    Add-Report ""
    Add-Report "CheckOnly completed; no build or packaging steps executed."
    [System.IO.File]::WriteAllLines($ReportPath, $Results, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host ("Report saved to: {0}" -f $ReportPath)
    if ($MissingHard.Count -gt 0) { exit 2 }
    exit 0
}

if ($MissingHard.Count -gt 0) {
    Add-Report ""
    Add-Report ("[BLOCKED] Install missing core prerequisites first: {0}" -f ($MissingHard -join ", "))
    [System.IO.File]::WriteAllLines($ReportPath, $Results, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host ("Report saved to: {0}" -f $ReportPath)
    exit 2
}

Add-Report ""
Add-Report "--- Verification & Build ---"
$WebUiDir = Join-Path $RepoRoot "apps\web-ui"
$TauriDir = Join-Path $RepoRoot "apps\desktop-tauri\src-tauri"
$CoreTarget = Join-Path $RepoRoot "target\p1"
$TauriTarget = Join-Path $RepoRoot "target\p1-tauri"
$pyExe = $pyCmd[0]
$pyPrefix = @()
if ($pyCmd.Count -gt 1) { $pyPrefix = $pyCmd[1..($pyCmd.Count - 1)] }

# 1. Scripts & brand icon checks
Invoke-Step "Verify brand icons (PNG/SVG/ICO/ICNS)" $RepoRoot {
    & $pyExe @pyPrefix scripts\render_brand_icons.py --check
} | Out-Null

Invoke-Step "SBOM script self-test" $RepoRoot {
    & $pyExe @pyPrefix scripts\generate_sbom.py --self-test
} | Out-Null

# 2. Frontend checks
Invoke-Step "apps/web-ui npm ci + typecheck + build --check-portal" $WebUiDir {
    npm ci
    if ($LASTEXITCODE -ne 0) { throw "npm ci failed ($LASTEXITCODE)" }
    node scripts\typecheck.mjs
    if ($LASTEXITCODE -ne 0) { throw "typecheck failed ($LASTEXITCODE)" }
    node scripts\build.mjs --check-portal
    if ($LASTEXITCODE -ne 0) { throw "build --check-portal failed ($LASTEXITCODE)" }
    if (-not $SkipTests) {
        node --test tests\*.test.mjs ..\..\crates\gridyard-web-portal\tests\panel_fingerprint.test.mjs
    }
} | Out-Null

# 3. Root core 7 crates (includes Windows fs-atomic, single_instance, plan.rs \\.\CON, host.rs ipconfig)
Invoke-Step "Root workspace fmt + clippy + test + cargo-deny" $RepoRoot {
    $prev = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $CoreTarget
        cargo fmt --all -- --check
        if ($LASTEXITCODE -ne 0) { throw "cargo fmt failed" }
        cargo clippy --workspace --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "workspace clippy failed" }
        cargo clippy -p gridyard-fs-atomic --features audit-guard --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "fs-atomic audit-guard clippy failed" }
        cargo clippy -p gridyard-net --features audit-guard --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "net audit-guard clippy failed" }
        cargo clippy -p gridyard-web-portal --features test-util --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "web-portal test-util clippy failed" }
        if (-not $SkipTests) {
            cargo test --workspace
            if ($LASTEXITCODE -ne 0) { throw "workspace tests failed" }
        }
        cargo deny --locked check licenses
    } finally {
        Restore-EnvVar -Name "CARGO_TARGET_DIR" -Value $prev
    }
} | Out-Null

# 4. Desktop Tauri shell
Invoke-Step "Desktop Tauri shell fmt + clippy + test + cargo-deny" $TauriDir {
    $prev = $env:CARGO_TARGET_DIR
    try {
        $env:CARGO_TARGET_DIR = $TauriTarget
        cargo fmt -- --check
        if ($LASTEXITCODE -ne 0) { throw "desktop fmt failed" }
        cargo clippy --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "desktop clippy failed" }
        if (-not $SkipTests) {
            cargo test
            if ($LASTEXITCODE -ne 0) { throw "desktop tests failed" }
        }
        cargo deny --locked check licenses
    } finally {
        Restore-EnvVar -Name "CARGO_TARGET_DIR" -Value $prev
    }
} | Out-Null

# 5. Windows packaging
if ($SkipPackage) {
    Add-Report "[SKIP] scripts/package_windows.ps1 (skipped by -SkipPackage)"
} elseif ($HadFailure) {
    Add-Report "[SKIP] scripts/package_windows.ps1 (skipped due to earlier test/check failures)"
} else {
    $pkgArgs = @()
    if ($SkipTests) { $pkgArgs += "-SkipTests" }
    if ($SkipInstaller) { $pkgArgs += "-SkipInstaller" }
    Invoke-Step "Package Windows artifacts (scripts/package_windows.ps1)" $RepoRoot {
        & (Join-Path $ScriptDir "package_windows.ps1") @pkgArgs
    } | Out-Null
}

Add-Report ""
Add-Report "--- Next Steps (P0-B2 & P0-M2 Field Verification) ---"
Add-Report "1. Check outputs in: target\dist\windows\"
Add-Report "2. Run P0-M2 (Windows fs_atomic) per docs/phase0/workspace/prototypes/m2-fs-atomic/README.md -> save windows.json"
Add-Report "3. Run P0-B2 manual GUI checklist using docs/phase0/field-kit/b2-windows-manual.template.json"
Add-Report "4. Attach target\dist\windows\windows-verify-report.txt when reporting results back"

[System.IO.File]::WriteAllLines($ReportPath, $Results, (New-Object System.Text.UTF8Encoding($false)))
Write-Host ""
Write-Host ("==> Full report written to: {0}" -f $ReportPath)
if ($HadFailure) {
    exit 1
}
exit 0
