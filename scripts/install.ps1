[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Tag
)

$ErrorActionPreference = 'Stop'
if ($Tag -cnotmatch '\Av[0-9]+\.[0-9]+\.[0-9]+\z') {
    throw 'Usage: .\install.ps1 vMAJOR.MINOR.PATCH'
}
$target = switch ($env:PROCESSOR_ARCHITECTURE) {
    'AMD64' { 'x86_64-pc-windows-msvc' }
    'ARM64' { 'aarch64-pc-windows-msvc' }
}
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITEW6432 -or !$target) {
    throw 'ApiWiz requires 64-bit PowerShell on Windows for this installer.'
}

$version = $Tag.Substring(1)
$archive = "apiwiz-$version-$target.zip"
$release = "https://github.com/BatchRouter/ApiWiz/releases/download/$Tag"
$directory = Join-Path $env:LOCALAPPDATA 'ApiWiz'
$destination = Join-Path $directory 'awz.exe'
$names = @('awz', 'apiwiz')
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('apiwiz-install-' + [Guid]::NewGuid().ToString('N'))
$staged = Join-Path $directory ('.apiwiz-' + [Guid]::NewGuid().ToString('N'))
$keepStaging = $false
$installLock = $null

function Receive-ReleaseFile([string] $Url, [string] $Path) {
    curl.exe -q --proto '=https' --proto-redir '=https' --fail --silent --show-error `
        --location --retry 3 --output $Path $Url
    if ($LASTEXITCODE -ne 0) {
        throw "Could not download $Url"
    }
}

function Get-ArchiveDigest([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '')
        } finally {
            $sha256.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $checksums = Join-Path $scratch 'SHA256SUMS'
    Receive-ReleaseFile "$release/SHA256SUMS" $checksums
    $name = [regex]::Escape($archive)
    $records = @(Select-String -CaseSensitive -LiteralPath $checksums -Pattern "[ \t]+$name\z")
    if ($records.Count -ne 1 -or $records[0].Line -cnotmatch "\A([0-9a-f]{64})[ \t]+$name\z") {
        throw "Invalid or missing checksum for $archive."
    }
    $digest = $Matches[1]
    $download = Join-Path $scratch $archive
    Receive-ReleaseFile "$release/$archive" $download
    if ((Get-ArchiveDigest $download) -ne $digest) {
        throw "Checksum mismatch for $archive."
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($download, $scratch)
    foreach ($name in $names) {
        $binary = Join-Path $scratch "$name.exe"
        $reported = & $binary --version
        if ($LASTEXITCODE -ne 0 -or $reported -cne "$name $version") {
            throw "The downloaded executable did not report $name $version."
        }
        $installed = Join-Path $directory "$name.exe"
        if ([IO.Directory]::Exists($installed)) {
            throw "The installation destination $installed is a directory."
        }
    }

    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $installLock = [IO.FileStream]::new(
        (Join-Path $directory '.install.lock'), [IO.FileMode]::OpenOrCreate,
        [IO.FileAccess]::Write, [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose
    )
    New-Item -ItemType Directory -Path $staged | Out-Null
    foreach ($name in $names) {
        Copy-Item -LiteralPath (Join-Path $scratch "$name.exe") -Destination $staged
    }
    $replaced = @()
    try {
        foreach ($name in $names) {
            $candidate = Join-Path $staged "$name.exe"
            $installed = Join-Path $directory "$name.exe"
            $backup = Join-Path $staged "$name.old"
            if ([IO.File]::Exists($installed)) {
                [IO.File]::Replace($candidate, $installed, $backup)
            } else {
                [IO.File]::Move($candidate, $installed)
            }
            $replaced += $name
        }
    } catch {
        $keepStaging = $true
        foreach ($name in $replaced) {
            $installed = Join-Path $directory "$name.exe"
            $backup = Join-Path $staged "$name.old"
            if ([IO.File]::Exists($backup)) {
                [IO.File]::Replace($backup, $installed, [NullString]::Value)
            } else {
                [IO.File]::Delete($installed)
            }
        }
        $keepStaging = $false
        throw
    }
    $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    New-Item -ItemType Directory -Path $startMenu -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $startMenu 'ApiWiz.lnk'))
    $shortcut.TargetPath = $destination
    $shortcut.Arguments = 'desktop'
    $shortcut.IconLocation = "$destination,0"
    $shortcut.WorkingDirectory = $directory
    $shortcut.Description = 'Open ApiWiz'
    $shortcut.Save()
    foreach ($name in $names) {
        $installed = Join-Path $directory "$name.exe"
        Write-Output "Installed $installed"
    }
} finally {
    if ($installLock) {
        $installLock.Dispose()
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force
    if (!$keepStaging -and (Test-Path -LiteralPath $staged)) {
        Get-ChildItem -LiteralPath $staged -File | Remove-Item -Force
        Remove-Item -LiteralPath $staged -Force
    }
}
