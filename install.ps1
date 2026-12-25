# Installs Nier for Windows, for the current user only.
#   irm https://github.com/rom618/nier-interface/releases/download/latest-windows/install.ps1 | iex
#   .\install.ps1 [-Archive FILE] [-Url FEED] [-NoDesktop] [-Mcp] [-NoMcp] [-DryRun]
param(
    [string]$Archive,
    [string]$Url,
    [switch]$NoDesktop,
    [switch]$Mcp,
    [switch]$NoMcp,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$feed = 'https://github.com/rom618/nier-interface/releases/download/latest-windows'
if ($Url) { $feed = $Url.TrimEnd('/') }
$name = 'nier-windows-x86_64.tar.gz'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('nier-install-' + [Guid]::NewGuid().ToString('N'))
$code = 1

try {
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Nier needs 64-bit Windows' }
    [void][IO.Directory]::CreateDirectory($tmp)
    if ($Archive) {
        $file = (Resolve-Path -LiteralPath $Archive).ProviderPath
        $sums = "$file.sha256"
        if (-not (Test-Path -LiteralPath $sums)) { throw "-Archive needs the file and its .sha256 next to it" }
    } else {
        $file = Join-Path $tmp $name
        $sums = "$file.sha256"
        $web = New-Object Net.WebClient
        foreach ($pair in @(@("$feed/$name", $file), @("$feed/$name.sha256", $sums))) {
            try { $web.DownloadFile($pair[0], $pair[1]) } catch { throw "could not download $($pair[0]): $($_.Exception.Message)" }
        }
    }

    $want = ([IO.File]::ReadAllText($sums).Trim() -split '\s+')[0]
    $stream = [IO.File]::OpenRead($file)
    try {
        $hash = [Security.Cryptography.SHA256]::Create().ComputeHash($stream)
    } finally {
        $stream.Dispose()
    }
    $have = [BitConverter]::ToString($hash).Replace('-', '')
    if (-not $want -or $want -ne $have) { throw "sha256 mismatch for $name (expected $want, got $have); nothing was installed" }

    $package = Join-Path $tmp 'package'
    [void][IO.Directory]::CreateDirectory($package)
    $ErrorActionPreference = 'Continue'
    & "$env:SystemRoot\System32\tar.exe" -xzf $file -C $package
    if ($LASTEXITCODE -ne 0) { throw "tar failed with code $LASTEXITCODE" }

    $options = @('setup', 'install', '--from', $package)
    if ($Url) { $options += @('--update-url', $feed) }
    if ($NoDesktop) { $options += '--no-desktop' }
    if ($Mcp) { $options += '--mcp' }
    if ($NoMcp) { $options += '--no-mcp' }
    if ($DryRun) { $options += '--dry-run' }
    & (Join-Path $package 'nier.exe') @options
    $code = $LASTEXITCODE
} catch {
    [Console]::Error.WriteLine("error: $($_.Exception.Message)")
} finally {
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}

# `exit` would close the window when the script is piped into `iex`.
if ($PSCommandPath) { exit $code }
if ($code -ne 0) { throw "Nier was not installed (code $code)" }
