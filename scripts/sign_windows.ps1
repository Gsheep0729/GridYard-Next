# SPDX-License-Identifier: MIT OR Apache-2.0
# Sign and verify finalized Windows release files with Authenticode.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ArtifactDir,
    [string]$Signtool = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Resolve-Signtool([string]$Requested) {
    if (-not [string]::IsNullOrWhiteSpace($Requested)) {
        $command = Get-Command $Requested -CommandType Application -ErrorAction SilentlyContinue
        if ($null -ne $command) { return $command.Source }
        if (Test-Path -LiteralPath $Requested -PathType Leaf) { return (Resolve-Path -LiteralPath $Requested).Path }
        throw "signtool was not found: $Requested"
    }
    $command = Get-Command signtool.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($null -eq $command) { throw 'signtool.exe is required for production Windows signing' }
    return $command.Source
}

function Invoke-SignTool([string]$Tool, [string[]]$Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed with exit code $LASTEXITCODE"
    }
}

function Get-ReleaseFiles([string]$Directory) {
    @(Get-ChildItem -LiteralPath $Directory -Recurse -File |
        Where-Object { $_.Extension -in @('.exe', '.msi') })
}

function Write-Manifest([string]$Directory) {
    $manifest = Join-Path $Directory 'SHA256SUMS.txt'
    $lines = @(Get-ChildItem -LiteralPath $Directory -File |
        Where-Object { $_.Name -ne 'SHA256SUMS.txt' } |
        Sort-Object Name |
        ForEach-Object {
            $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant()
            "$hash  $($_.Name)"
        })
    if ($lines.Count -eq 0) { throw "no release files found under $Directory" }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($manifest, (($lines -join [char]10) + [char]10), $utf8)
    foreach ($line in $lines) { Write-Host $line }
}

$ArtifactDir = (Resolve-Path -LiteralPath $ArtifactDir).Path
$pfxBase64 = $env:WINDOWS_SIGNING_PFX_BASE64
$pfxPassword = $env:WINDOWS_SIGNING_PFX_PASSWORD
$timestampUrl = $env:WINDOWS_SIGNING_TIMESTAMP_URL
if ([string]::IsNullOrWhiteSpace($pfxBase64) -or
    [string]::IsNullOrWhiteSpace($pfxPassword) -or
    [string]::IsNullOrWhiteSpace($timestampUrl)) {
    throw 'WINDOWS_SIGNING_PFX_BASE64, WINDOWS_SIGNING_PFX_PASSWORD, and WINDOWS_SIGNING_TIMESTAMP_URL are required'
}

$tool = Resolve-Signtool $Signtool
$temp = Join-Path ([IO.Path]::GetTempPath()) ('gridyard-sign-' + [guid]::NewGuid().ToString('N'))
$pfx = Join-Path $temp 'release-signing.pfx'

try {
    [IO.Directory]::CreateDirectory($temp) | Out-Null
    [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($pfxBase64))

    $files = @(Get-ReleaseFiles $ArtifactDir)
    $portableZips = @(Get-ChildItem -LiteralPath $ArtifactDir -File -Filter '*portable.zip')
    if ($files.Count -eq 0 -and $portableZips.Count -eq 0) {
        throw "no .exe/.msi files or portable ZIP found under $ArtifactDir"
    }

    foreach ($file in $files) {
        Write-Host "Signing $($file.FullName)"
        Invoke-SignTool $tool @(
            'sign', '/fd', 'SHA256', '/f', $pfx, '/p', $pfxPassword,
            '/tr', $timestampUrl, '/td', 'SHA256', '/d', 'GridYard', $file.FullName
        )
        Invoke-SignTool $tool @('verify', '/pa', '/all', '/tw', $file.FullName)
    }

    foreach ($zip in $portableZips) {
        $unpacked = Join-Path $temp ('portable-' + [guid]::NewGuid().ToString('N'))
        [IO.Directory]::CreateDirectory($unpacked) | Out-Null
        Expand-Archive -LiteralPath $zip.FullName -DestinationPath $unpacked -Force
        $embedded = @(Get-ReleaseFiles $unpacked | Where-Object { $_.Extension -eq '.exe' })
        if ($embedded.Count -eq 0) { throw "portable ZIP has no embedded executable: $($zip.Name)" }
        foreach ($file in $embedded) {
            Write-Host "Signing $($file.FullName) inside $($zip.Name)"
            Invoke-SignTool $tool @(
                'sign', '/fd', 'SHA256', '/f', $pfx, '/p', $pfxPassword,
                '/tr', $timestampUrl, '/td', 'SHA256', '/d', 'GridYard', $file.FullName
            )
            Invoke-SignTool $tool @('verify', '/pa', '/all', '/tw', $file.FullName)
        }
        $rebuilt = Join-Path $temp ($zip.Name + '.signed.zip')
        Compress-Archive -Path (Join-Path $unpacked '*') -DestinationPath $rebuilt -CompressionLevel Optimal
        Move-Item -LiteralPath $rebuilt -Destination $zip.FullName -Force
    }

    Write-Manifest $ArtifactDir
    Write-Host 'Verified Authenticode signatures and refreshed SHA256SUMS.txt.'
}
finally {
    if (Test-Path -LiteralPath $temp) {
        Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
