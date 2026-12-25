# Usage: package.ps1 -Out DIR -Build ID -Commit SHA -CommittedAt SECONDS -Subject TEXT -Nier EXE -Nierw EXE -Client EXE -Web DIR -Conpty DIR
# Writes the Windows release into Out: the archive, its .sha256, latest-windows.json and install.ps1. Out\pkg holds the archive's content.
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$Build,
    [Parameter(Mandatory)][string]$Commit,
    [Parameter(Mandatory)][long]$CommittedAt,
    [Parameter(Mandatory)][string]$Subject,
    [Parameter(Mandatory)][string]$Nier,
    [Parameter(Mandatory)][string]$Nierw,
    [Parameter(Mandatory)][string]$Client,
    [Parameter(Mandatory)][string]$Web,
    [Parameter(Mandatory)][string]$Conpty
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$name = 'nier-windows-x86_64.tar.gz'
$pkg = Join-Path $Out 'pkg'
if (Test-Path -LiteralPath $pkg) { throw "package: $pkg exists already" }
New-Item -ItemType Directory -Force $pkg | Out-Null

Copy-Item -LiteralPath $Nier (Join-Path $pkg 'nier.exe')
Copy-Item -LiteralPath $Nierw (Join-Path $pkg 'nierw.exe')
Copy-Item -LiteralPath $Client (Join-Path $pkg 'nier-client.exe')
foreach ($file in 'conpty.dll', 'OpenConsole.exe') { Copy-Item -LiteralPath (Join-Path $Conpty $file) $pkg }
if (-not (Test-Path -LiteralPath (Join-Path $Web 'index.html'))) { throw "package: no index.html in $Web" }
Copy-Item -LiteralPath $Web (Join-Path $pkg 'web') -Recurse
foreach ($dir in 'mods', 'deploy') { Copy-Item -LiteralPath (Join-Path $root $dir) (Join-Path $pkg $dir) -Recurse }
[IO.File]::WriteAllText((Join-Path $pkg 'BUILD'), "$Build`n")

$archive = Join-Path $Out $name
& "$env:SystemRoot\System32\tar.exe" -C $pkg -czf $archive .
if ($LASTEXITCODE -ne 0) { throw "package: tar failed with code $LASTEXITCODE" }
$sum = (Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$archive.sha256", "$sum  $name`n")

$recorded = Get-Content -Raw -LiteralPath (Join-Path $root 'crates\nier\tests\fixtures\forms\keys.json') | ConvertFrom-Json
$manifest = [ordered]@{
    build = $Build
    commit = $Commit
    subject = $Subject
    sha256 = $sum
    claude_version = $recorded.claude_version
    committed_at = $CommittedAt
}
[IO.File]::WriteAllText((Join-Path $Out 'latest-windows.json'), ($manifest | ConvertTo-Json -Compress))
Copy-Item -LiteralPath (Join-Path $root 'install.ps1') $Out
Write-Output "package $Build, $((Get-Item -LiteralPath $archive).Length) bytes"
