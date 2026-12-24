# Usage: run.ps1 -Name N -Log F -- command args
param(
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Log,
    [Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Command
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
[Console]::OutputEncoding = [Text.UTF8Encoding]::new()

$exe = (Get-Command $Command[0] -CommandType Application | Select-Object -First 1).Source
$rest = @($Command | Select-Object -Skip 1)
$profilePath = ($HOME -split '[\\/]' | ForEach-Object { [regex]::Escape($_) }) -join '[\\/]+'

$lines = [Collections.Generic.List[string]]::new()
& $exe @rest 2>&1 | ForEach-Object {
    $line = "$_" -replace '\x1b\[[0-9;]*[A-Za-z]' `
        -replace $profilePath, '<hidden>' `
        -replace '(x-nier-client["'']?\s*[:=]\s*["'']?)[^\s"'',}]+', '$1<hidden>' `
        -replace '\b[0-9a-f]{64}\b', '<hidden>'
    $lines.Add($line)
    Write-Host $line
}
$code = $LASTEXITCODE

New-Item -ItemType Directory -Force (Split-Path -Parent $Log) | Out-Null
Set-Content -Path $Log -Value $lines -Encoding utf8
if ($code -eq 0) { exit 0 }

$keep = [Collections.Generic.SortedSet[int]]::new()
for ($i = 0; $i -lt $lines.Count; $i++) {
    # the lookarounds keep crate names such as thiserror out
    if ($lines[$i] -cmatch '(?i:(?<![\w-])error(?![\w-])|assertion)|panicked|FAIL') {
        for ($j = $i; $j -le [Math]::Min($i + 12, $lines.Count - 1); $j++) { [void]$keep.Add($j) }
    }
}
$useful = if ($keep.Count) { foreach ($i in $keep) { $lines[$i] } } else { $lines | Select-Object -Last 150 }

$chunks = [Collections.Generic.List[string]]::new()
$chunk = ''
foreach ($line in $useful) {
    if ($line.Length -gt 3500) { $line = $line.Substring(0, 3500) }
    if ($chunk -and $chunk.Length + 1 + $line.Length -gt 3500) {
        $chunks.Add($chunk)
        $chunk = ''
    }
    $chunk = if ($chunk) { "$chunk`n$line" } else { $line }
}
if ($chunk) { $chunks.Add($chunk) }

# GitHub shows at most 10 error annotations per step, one of them is the exit code
for ($k = 0; $k -lt [Math]::Min(9, $chunks.Count); $k++) {
    $body = $chunks[$k].Replace('%', '%25').Replace("`r", '%0D').Replace("`n", '%0A')
    Write-Host "::error title=$Name $($k + 1)/$($chunks.Count)::$body"
}
exit $code
