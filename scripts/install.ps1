param(
    [string]$Version = $env:FAGBREV_VERSION,
    [string]$BinDir = (Join-Path $HOME '.local\bin')
)

$ErrorActionPreference = 'Stop'
if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'The Windows release requires x64.'
}

$asset = 'fagbrev-windows-x86_64.zip'
$base = 'https://github.com/LHagfoss/fagbrev-cli/releases'
if (-not $Version -and -not $env:FAGBREV_INSTALL_ARTIFACTS) {
    $release = Invoke-RestMethod 'https://api.github.com/repos/LHagfoss/fagbrev-cli/releases/latest'
    $Version = $release.tag_name
    if (-not $Version) { throw 'No stable release found.' }
}
if ($Version) {
    $Version = $Version -creplace '^v', ''
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected version X.Y.Z.' }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $archive = Join-Path $tmp $asset
    $sums = Join-Path $tmp 'SHA256SUMS'
    if ($env:FAGBREV_INSTALL_ARTIFACTS) {
        Copy-Item -LiteralPath (Join-Path $env:FAGBREV_INSTALL_ARTIFACTS $asset) -Destination $archive
        Copy-Item -LiteralPath (Join-Path $env:FAGBREV_INSTALL_ARTIFACTS 'SHA256SUMS') -Destination $sums
    } else {
        Invoke-WebRequest -UseBasicParsing "$base/download/v$Version/$asset" -OutFile $archive
        Invoke-WebRequest -UseBasicParsing "$base/download/v$Version/SHA256SUMS" -OutFile $sums
    }
    $pattern = '^[0-9a-fA-F]{64}\s+' + [regex]::Escape($asset) + '$'
    $entries = @(Get-Content -LiteralPath $sums | Where-Object { $_ -match $pattern })
    if ($entries.Count -ne 1 -or (Get-FileHash -LiteralPath $archive).Hash -ne ($entries[0] -split '\s+')[0]) {
        throw "Checksum verification failed for $asset."
    }
    $expanded = Join-Path $tmp 'expanded'
    Expand-Archive -LiteralPath $archive -DestinationPath $expanded
    $binary = Join-Path $expanded 'fagbrev.exe'
    & $binary --version
    if ($LASTEXITCODE -ne 0) { throw 'The downloaded binary failed its smoke test.' }
    [IO.Directory]::CreateDirectory($BinDir) | Out-Null
    Copy-Item -LiteralPath $binary -Destination (Join-Path $BinDir 'fagbrev.exe') -Force
    Write-Host "Installed fagbrev.exe in $BinDir. Add this directory to PATH if needed."
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force
}
