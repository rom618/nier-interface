# Usage: conpty.ps1 -Out DIR
# Fetches the pinned console pair (conpty.dll, OpenConsole.exe, x64) and refuses it unless the package has this sha256.
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'

$version = '1.25.261218001'
$expected = '86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed'
$url = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$version/microsoft.windows.console.conpty.$version.nupkg"

New-Item -ItemType Directory -Force $Out | Out-Null
$package = Join-Path $Out 'conpty.nupkg'
Invoke-WebRequest -Uri $url -OutFile $package
$found = (Get-FileHash -Algorithm SHA256 $package).Hash.ToLowerInvariant()
if ($found -ne $expected) {
    Remove-Item $package
    throw "conpty package: sha256 $found, expected $expected"
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($package)
try {
    foreach ($path in 'runtimes/win-x64/native/conpty.dll', 'build/native/runtimes/x64/OpenConsole.exe') {
        $entry = $zip.GetEntry($path)
        if (-not $entry) { throw "conpty package: no $path" }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $Out $entry.Name), $true)
    }
} finally {
    $zip.Dispose()
}
# The log job publishes this output, and a release refuses an empty file.
Write-Output "conpty $version, sha256 verified"
if ($env:GITHUB_ENV) { Add-Content -Path $env:GITHUB_ENV -Value "NIER_TEST_CONPTY=$Out" }
