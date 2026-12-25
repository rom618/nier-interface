# Usage: e2e.ps1 -First DIR -Second DIR -Fake EXE -Shot PNG
# Scenario 17 runs this script again with -OddProfile, as an account whose profile path has a space and an accent.
# The 17 end-to-end scenarios of Nier for Windows. DIR is a release as package.ps1 writes it, Second newer than First.
# It installs, updates and purges Nier in the current user profile: run it on a throwaway machine only.
param(
    [Parameter(Mandatory)][string]$First,
    [string]$Second,
    [Parameter(Mandatory)][string]$Fake,
    [string]$Shot,
    [switch]$OddProfile
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if ($OddProfile) {
    # A process started for another account can keep the variables of the one that started it.
    $env:USERPROFILE = [Environment]::GetFolderPath('UserProfile')
    $env:APPDATA = [Environment]::GetFolderPath('ApplicationData')
    $env:LOCALAPPDATA = [Environment]::GetFolderPath('LocalApplicationData')
}
$env:TEMP = $env:TMP = "$env:USERPROFILE\AppData\Local\Temp"
$profileDir = $env:USERPROFILE
$work = if ($OddProfile) { "$env:TEMP\e2e" } else { Join-Path $env:RUNNER_TEMP 'e2e' }
$feed = Join-Path $work 'feed'
$claude = Join-Path $work 'claude.exe'
$archive = 'nier-windows-x86_64.tar.gz'
$base = 'http://127.0.0.1:7340'
$feedUrl = 'http://127.0.0.1:8999'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$entryKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nier'
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Nier.lnk'
$firstBuild = (Get-Content -Raw -LiteralPath "$First\pkg\BUILD").Trim()
$state = @{}
$results = [Collections.Generic.List[string]]::new()

function Check($ok, [string]$message) { if (-not $ok) { throw $message } }

function Until([string]$what, [int]$seconds, [scriptblock]$probe) {
    $deadline = [DateTime]::UtcNow.AddSeconds($seconds)
    $last = ''
    while ($true) {
        try { $got = & $probe; if ($got) { return $got } } catch { $last = $_.Exception.Message }
        if ([DateTime]::UtcNow -ge $deadline) { throw "no $what within $seconds s $last" }
        Start-Sleep -Milliseconds 200
    }
}

# A program Nier starts keeps the output files open: they are read while shared.
function ReadShared([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    $stream = [IO.FileStream]::new($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
    try { [IO.StreamReader]::new($stream).ReadToEnd() } finally { $stream.Dispose() }
}

function Run([string]$program, [string[]]$words, [int]$seconds = 300) {
    $id = [Guid]::NewGuid().ToString('N')
    $quoted = $words | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
    $process = Start-Process -FilePath $program -ArgumentList $quoted -RedirectStandardOutput "$work\$id.out" -RedirectStandardError "$work\$id.err" -PassThru -NoNewWindow
    $null = $process.Handle
    if (-not $process.WaitForExit($seconds * 1000)) { $process.Kill(); throw "$program $words did not end within $seconds s" }
    [pscustomobject]@{ code = $process.ExitCode; out = (ReadShared "$work\$id.out"); err = (ReadShared "$work\$id.err"); files = "$work\$id.out", "$work\$id.err" }
}

function Nier([string[]]$words) {
    $ran = Run "$profileDir\.local\bin\nier.cmd" $words
    Write-Host "nier $words`: $($ran.out)$($ran.err)"
    Check ($ran.code -eq 0) "nier $words ended with code $($ran.code): $($ran.err) $($ran.out)"
    $ran
}

function Install([string]$release) {
    $words = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$release\install.ps1", '-Archive', "$release\$archive", '-Url', $feedUrl)
    # Windows PowerShell cannot load its modules from the folders of PowerShell 7.
    $saved = $env:PSModulePath
    $env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')
    try { $ran = Run 'powershell.exe' $words } finally { $env:PSModulePath = $saved }
    Write-Host "install.ps1: $($ran.out)$($ran.err)"
    Check ($ran.code -eq 0) "install.ps1 ended with code $($ran.code): $($ran.err) $($ran.out)"
    $ran.out
}

function Settings([string[]]$more = @()) {
    New-Item -ItemType Directory -Force "$profileDir\.config\nier" | Out-Null
    [IO.File]::WriteAllText("$profileDir\.config\nier\nier.env", ((@("NIER_CLAUDE_BIN=$claude") + $more) -join "`n") + "`n")
}

function Publish([string]$release) {
    foreach ($file in $archive, "$archive.sha256", 'latest-windows.json') { Copy-Item -LiteralPath "$release\$file" $feed -Force }
}

function Key { [IO.File]::ReadAllText("$profileDir\.local\state\nier\client-token").Trim() }

function Web([string]$method, [string]$path, $body) {
    $request = @{ Method = $method; Uri = "$base$path"; Headers = @{ 'x-nier-client' = (Key) }; TimeoutSec = 30; NoProxy = $true; SkipHttpErrorCheck = $true }
    if ($body -is [byte[]]) {
        $request.Body = $body
        $request.ContentType = 'application/octet-stream'
    } elseif ($null -ne $body) {
        $request.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json -Compress -Depth 5))
        $request.ContentType = 'application/json; charset=utf-8'
    }
    Invoke-WebRequest @request
}

function Api([string]$method, [string]$path, $body) {
    $answer = Web $method $path $body
    Check ($answer.StatusCode -lt 300) "$method $path answered $($answer.StatusCode): $($answer.Content)"
    if (-not $answer.Content) { return }
    $value = ([Text.Encoding]::UTF8.GetString($answer.RawContentStream.ToArray())) | ConvertFrom-Json
    return $value
}

function Health { Invoke-RestMethod -Uri "$base/api/health" -TimeoutSec 5 -NoProxy }

function NewTopic([string]$name) {
    $topic = Api POST '/api/topics' @{ name = $name; kind = 'task' }
    $state.topic = $topic.id
    $state.thread = $topic.threads[0].id
    $state.folder = $topic.folder
}

function Events { Api GET "/api/threads/$($state.thread)/events?limit=200" }

function LastSeq { [long](@(Events | ForEach-Object seq) | Measure-Object -Maximum).Maximum }

function Reply([long]$after, [string]$pattern, [int]$seconds) {
    Until "reply matching $pattern" $seconds {
        Events | Where-Object { $_.seq -gt $after -and $_.kind -eq 'assistant_text' -and $_.body.text -match $pattern } | Select-Object -First 1 | ForEach-Object { $_.body.text }
    }
}

# Sends a message to the thread of the topic and returns the reply of the fake Claude that matches.
function Ask([string]$text, [string]$pattern, [int]$seconds = 90) {
    $after = LastSeq
    $null = Api POST "/api/threads/$($state.thread)/messages" @{ text = $text }
    Reply $after $pattern $seconds
}

function PidOf([string]$reply) { [int][regex]::Match($reply, '\[pid (\d+)\]$').Groups[1].Value }

function SameWorker([string]$text) {
    $reply = Ask $text "^ok: $text \[pid \d+\]$"
    Check ((PidOf $reply) -eq $state.worker) "the worker was $($state.worker), the reply is from $(PidOf $reply)"
}

function Permission([string]$choice) {
    $command = "echo e2e-$choice"
    $after = LastSeq
    $null = Api POST "/api/threads/$($state.thread)/messages" @{ text = "fake: permission $command" }
    $item = Until 'permission in /api/pending' 90 { Api GET '/api/pending' | Where-Object { $_.kind -eq 'permission' -and $_.thread_id -eq $state.thread } | Select-Object -First 1 }
    Check (($item | ConvertTo-Json -Depth 8) -match $command) "the pending item does not hold the command: $($item | ConvertTo-Json -Depth 8 -Compress)"
    $null = Api POST "/api/pending/$($item.id)/answer" @{ choice = $choice }
    $null = Reply $after "^permission $choice`: $command " 90
}

function Transcripts { Get-ChildItem -LiteralPath "$profileDir\.claude\projects" -Recurse -Filter *.jsonl | ForEach-Object { (ReadShared $_.FullName) -split "`n" } | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json } }

function FakeLog { (ReadShared "$profileDir\.claude\fake-claude.log") -split "`n" | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json } }

function ShownModel { Until 'model of the status line in /api/workers' 30 { (Api GET '/api/workers')."$($state.thread)".meta.model_name -eq 'Fake Claude' } | Out-Null }

function Programs { Get-CimInstance Win32_Process -Filter "Name='nier.exe' or Name='nierw.exe' or Name='nier-client.exe' or Name='claude.exe' or Name='OpenConsole.exe'" }

function Uninstall([switch]$Purge) {
    $words = @('setup', 'uninstall')
    if ($Purge) { $words += '--purge' }
    $ran = Nier $words
    try {
        Until 'end of the uninstall' 120 {
            $left = @(Programs | Where-Object { $path = $_.ExecutablePath; $path -and ($path -like "$profileDir\.local\lib\nier\*" -or $path -like "$profileDir\.cache\nier\bin\*" -or $path -like "$env:TEMP\nier-uninstall-*" -or $path -eq $claude) })
            $gone = @($entryKey, $shortcut, "$profileDir\.local\bin\nier.cmd", "$profileDir\.local\lib\nier")
            if ($Purge) { $gone += @('.local\share\nier', '.cache\nier', '.config\nier', '.local\state\nier') | ForEach-Object { "$profileDir\$_" } }
            $there = @($gone | Where-Object { Test-Path -LiteralPath $_ })
            if (Get-ItemProperty -LiteralPath $runKey -Name Nier -ErrorAction SilentlyContinue) { $there += 'Run value' }
            if ($left.Count -or $there.Count) { throw "left: $($left | ForEach-Object ExecutablePath) $there" }
            $true
        } | Out-Null
    } catch {
        throw "$($_.Exception.Message); uninstall printed: $($ran.files | ForEach-Object { ReadShared $_ })"
    }
}

# What a failed scenario left running would answer in place of the next installation.
function StopLeftovers { Programs | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }

function Tail([string]$path, [int]$lines) {
    Write-Host "--- $path"
    (ReadShared $path) -split "`n" | Select-Object -Last $lines | ForEach-Object { Write-Host $_ }
}

function Diagnose {
    try {
        Tail "$profileDir\.local\state\nier\logs\serve.log" 40
        Tail "$profileDir\.local\state\nier\logs\update.log" 30
        Tail "$profileDir\.claude\fake-claude.log" 15
        Write-Host '--- processes'
        Programs | ForEach-Object { Write-Host "$($_.ProcessId) from $($_.ParentProcessId) $($_.ExecutablePath)" }
    } catch { Write-Host "diagnose: $($_.Exception.Message)" }
}

function Step([int]$number, [string]$title, [scriptblock]$body) {
    Write-Host "== scenario $number, $title"
    try {
        & $body
        $results.Add("PASS scenario $number, $title")
    } catch {
        $line = "FAIL scenario $number, $title`: $($_.Exception.Message)"
        Write-Host $line
        Write-Host $_.ScriptStackTrace
        $results.Add($line)
        Diagnose
    }
}

if ($OddProfile) {
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new()
    try {
        Check ($profileDir -like '*\Zoé Test') "the profile of this account is $profileDir"
        New-Item -ItemType Directory -Force $work | Out-Null
        Copy-Item -LiteralPath $Fake $claude
        Settings
        $null = Install $First
        NewTopic 'odd path'
        $null = Ask 'hello from an odd path' '^ok: hello from an odd path \[pid \d+\]$'
        $start = FakeLog | Where-Object { $_.event -eq 'start' } | Select-Object -Last 1
        Check ($start.home -eq $profileDir -and $start.cwd -like "$profileDir\*") "the worker ran with home $($start.home) in $($start.cwd)"
        ShownModel
        Uninstall -Purge
    } catch {
        Write-Host "FAIL as $env:USERNAME`: $($_.Exception.Message)"
        Write-Host $_.ScriptStackTrace
        Diagnose
        StopLeftovers
        exit 1
    }
    exit 0
}

$secondBuild = (Get-Content -Raw -LiteralPath "$Second\pkg\BUILD").Trim()
$secondTime = (Get-Content -Raw -LiteralPath "$Second\latest-windows.json" | ConvertFrom-Json).committed_at
New-Item -ItemType Directory -Force $work, $feed | Out-Null
Copy-Item -LiteralPath $Fake $claude
Publish $First
$server = Start-Process python -ArgumentList '-m', 'http.server', '8999', '--bind', '127.0.0.1', '--directory', $feed -RedirectStandardOutput "$work\feed.out" -RedirectStandardError "$work\feed.err" -PassThru -NoNewWindow
Until 'update feed' 30 { Invoke-RestMethod "$feedUrl/latest-windows.json" -NoProxy -TimeoutSec 5 } | Out-Null

Step 1 'install from the built archive' {
    Settings
    $printed = Install $First
    Check ($printed -match 'register nier in your Claude Code') 'setup did not register nier in Claude Code'
    $health = Until 'health answer' 30 { Health }
    Check ($health.build -eq $firstBuild) "the server is build $($health.build), not $firstBuild"
}

Step 2 'second install changes nothing' {
    $printed = Install $First
    $other = @($printed -split "`r?`n" | Where-Object { $_ -and $_ -ne 'nothing to change' -and $_ -notlike 'note: installed: *' })
    Check ($printed -match '(?m)^nothing to change\r?$' -and $other.Count -eq 0) "the second install printed: $printed"
}

Step 3 'topic, message, reply' {
    NewTopic 'end to end'
    $reply = Ask 'hello from the run' '^ok: hello from the run \[pid \d+\]$'
    $state.worker = PidOf $reply
    ShownModel
}

Step 4 'long message kept exact' {
    $lines = @("Voici un long message : été, çà et là, « guillemets », 'apostrophes' et `"doubles`"; fin.")
    $lines += 2..30 | ForEach-Object { "line $_; naïve crème brûlée 'a' `"b`" `$HOME %PATH% C:\dir\x & | < > ^ ! {}" }
    $text = $lines -join "`n"
    $null = Ask $text '^ok: Voici un long message'
    $stored = @(Transcripts | Where-Object { $_.type -eq 'user' -and $_.message.content -is [string] -and $_.message.content -like '*Voici un long message*' })
    Check ($stored.Count -eq 1 -and $stored[0].message.content -ceq $text) "the transcript holds: $($stored.message.content | ConvertTo-Json -Compress)"
    $shown = @(Events | Where-Object { $_.kind -eq 'user_text' -and $_.body.text -ceq $text })
    Check ($shown.Count -eq 1) 'the conversation does not hold the exact text'
}

Step 5 'permission allowed, then refused' {
    Permission 'allow'
    Permission 'deny'
}

Step 6 'the person key is refused to an agent' {
    $reply = Ask 'fake: leak' '^(leak |failed:)'
    Check ($reply -match '^leak self=403 child=403 ') "from inside the worker: $reply"
    Check ($reply -match "Nier's own key was sent by an agent's process") "from inside the worker: $reply"
    $status = (Web GET '/api/topics').StatusCode
    Check ($status -eq 200) "the same key from the runner answered $status"
}

Step 7 'restart keeps the worker' {
    $before = (Health).pid
    $null = Nier @('service', 'restart', 'nier')
    $null = Until 'new server' 60 { $health = Health; if ($health.pid -ne $before) { $health } }
    SameWorker 'after the restart'
}

Step 8 'a killed server comes back alone' {
    $before = (Health).pid
    Stop-Process -Id $before -Force
    $null = Until 'server back by itself' 60 { $health = Health; if ($health.pid -ne $before) { $health } }
    Check (Get-Process -Id $state.worker -ErrorAction SilentlyContinue) 'the worker is gone'
    SameWorker 'after the server was killed'
}

Step 9 'a killed host is shown, then replaced' {
    $hosts = @(Programs | Where-Object { $_.Name -eq 'nier.exe' -and $_.ExecutablePath -like "$profileDir\.local\lib\nier\host\*" })
    Check ($hosts.Count -eq 1) "$($hosts.Count) terminal hosts run"
    Stop-Process -Id $hosts[0].ProcessId -Force
    Until 'end of the worker process' 60 { -not (Get-Process -Id $state.worker -ErrorAction SilentlyContinue) } | Out-Null
    Until 'worker shown as stopped' 120 { $workers = Api GET '/api/workers'; -not $workers."$($state.thread)" } | Out-Null
    $reply = Ask 'after the host was killed' '^ok: after the host was killed \[pid \d+\]$'
    Check ((PidOf $reply) -ne $state.worker) 'the reply is from the dead worker'
    $state.worker = PidOf $reply
}

Step 10 'update with a worker open' {
    Publish $Second
    $null = Api POST '/api/update'
    $update = Until "end of the update to $secondBuild" 300 { $now = (Api GET '/api/update').state; if ($now.build -eq $secondBuild -and $now.state -ne 'running') { $now } }
    Check ($update.state -eq 'done') "the update is $($update.state) at $($update.step): $($update.error)"
    $null = Until "server of build $secondBuild" 60 { $health = Health; if ($health.build -eq $secondBuild) { $health } }
    SameWorker 'after the update'
}

Step 11 'update to a build that does not start' {
    $third = Join-Path $work 'third'
    & "$PSScriptRoot\package.ps1" -Out $third -Build 'e2e-broken' -Commit ('0' * 40) -CommittedAt ($secondTime + 100) -Subject 'a build that does not start' `
        -Nier "$env:SystemRoot\System32\where.exe" -Nierw "$Second\pkg\nierw.exe" -Client "$Second\pkg\nier-client.exe" -Web "$Second\pkg\web" -Conpty "$Second\pkg"
    Publish $third
    $null = Api POST '/api/update'
    $update = Until 'end of the broken update' 300 { $now = (Api GET '/api/update').state; if ($now.build -eq 'e2e-broken' -and $now.state -ne 'running') { $now } }
    Check ($update.state -eq 'rolled_back') "the update is $($update.state) at $($update.step): $($update.error)"
    $null = Until 'previous server' 90 { $health = Health; if ($health.build -eq $secondBuild) { $health } }
    SameWorker 'after the rollback'
}

Step 12 'topic files and script items' {
    $folder = "/api/topics/$($state.topic)/folder"
    Check (@(Api GET "$folder`?dir=in").Count -eq 0) 'the in folder of a new topic is not empty'
    $content = [Text.Encoding]::UTF8.GetBytes("déposé`n")
    $answer = Web PUT "$folder/in/$([uri]::EscapeDataString('Réponse été.txt'))" $content
    Check ($answer.StatusCode -eq 201) "upload answered $($answer.StatusCode): $($answer.Content)"
    New-Item -ItemType Directory -Force "$($state.folder)\in\sub" | Out-Null
    [IO.File]::WriteAllText("$($state.folder)\in\sub\deep.txt", 'deep')
    $listed = @(Api GET "$folder`?dir=in" | ForEach-Object path | Sort-Object)
    Check ($listed.Count -eq 2 -and $listed -ccontains 'in/Réponse été.txt' -and $listed -ccontains 'in/sub/deep.txt') "listed: $listed"
    $raw = Web GET "$folder/raw?path=$([uri]::EscapeDataString('in/Réponse été.txt'))"
    Check ($raw.StatusCode -eq 200 -and [Convert]::ToHexString($raw.RawContentStream.ToArray()) -eq [Convert]::ToHexString($content)) "raw read answered $($raw.StatusCode)"
    foreach ($name in 'CON', 'con.txt', 'a:b.txt', 'x?y', 'trail. ') {
        $answer = Web PUT "$folder/in/$([uri]::EscapeDataString($name))" $content
        Check ($answer.StatusCode -eq 400) "the name '$name' answered $($answer.StatusCode): $($answer.Content)"
    }
    $items = @()
    foreach ($case in @(@{ name = 'ok.ps1'; body = "Write-Output 'ran ok'`nexit 0`n"; state = 'done'; code = 0 }, @{ name = 'bad.ps1'; body = "Write-Output 'ran bad'`nexit 3`n"; state = 'failed'; code = 3 })) {
        New-Item -ItemType Directory -Force "$($state.folder)\pending" | Out-Null
        $path = Join-Path $state.folder "pending\$($case.name)"
        [IO.File]::WriteAllText($path, $case.body)
        $null = Ask "fake: script $path" "^script $([regex]::Escape($case.name)): " 90
        $item = Until "item of $($case.name)" 30 { Api GET "/api/items?topic=$($state.topic)&all=true" | Where-Object { $_.cmd -eq $path } | Select-Object -First 1 }
        $null = Api POST "/api/items/$($item.id)/run"
        $items += $item.id
        $run = Until "end of $($case.name)" 90 { $found = (Api GET "/api/items?topic=$($state.topic)&all=true" | Where-Object { $_.id -eq $item.id }).run; if ($found.state -in 'done', 'failed') { $found } }
        Check ($run.state -eq $case.state -and $run.exit_code -eq $case.code) "$($case.name): $($run.state), exit $($run.exit_code), $($run.lines)"
        Check ((ReadShared $run.log_path) -match "ran $($case.name -replace '\.ps1$')") "$($case.name): the log $($run.log_path) holds $(ReadShared $run.log_path)"
    }
    foreach ($id in $items) {
        $null = Until "result of item $id in the conversation" 60 { Events | Where-Object { $_.kind -eq 'results' -and $_.body.items.id -contains $id } }
    }
    $null = Ask 'after the scripts' '^ok: after the scripts \[pid \d+\]$'
    foreach ($id in $items) {
        $times = @(Events | Where-Object { $_.kind -eq 'results' -and $_.body.items.id -contains $id }).Count
        Check ($times -eq 1) "the result of item $id was given $times times to the agent"
    }
}

Step 13 'Claude Code is the only engine' {
    $engines = @(Api GET '/api/engines')
    Check ($engines.Count -eq 1 -and $engines[0].name -eq 'claude-code') "engines: $($engines.name)"
    $answer = Web POST '/api/topics' @{ name = 'other engine'; kind = 'task'; engine = 'codex' }
    Check ($answer.StatusCode -eq 400 -and $answer.Content -match 'is not available in Nier on Windows yet') "a codex topic answered $($answer.StatusCode): $($answer.Content)"
}

Step 14 'desktop client' {
    $client = Start-Process "$profileDir\.local\lib\nier\nier-client.exe" -PassThru
    # The scenario asks for the window 20 s after the start.
    Start-Sleep -Seconds 20
    $client.Refresh()
    Check (-not $client.HasExited) "the client ended with code $($client.ExitCode)"
    Check ($client.MainWindowHandle -ne [IntPtr]::Zero) 'no window 20 s after the start'
    Add-Type -AssemblyName System.Drawing
    Add-Type -Namespace E2E -Name Window -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(System.IntPtr window, System.IntPtr dc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr window, out Rect rect);
public struct Rect { public int Left, Top, Right, Bottom; }
'@
    $rect = [E2E.Window+Rect]::new()
    Check ([E2E.Window]::GetWindowRect($client.MainWindowHandle, [ref]$rect)) 'the window has no rectangle'
    $bitmap = [Drawing.Bitmap]::new($rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try { $drawn = [E2E.Window]::PrintWindow($client.MainWindowHandle, $dc, 2) } finally { $graphics.ReleaseHdc($dc) }
    $bitmap.Save($Shot, [Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose()
    $bitmap.Dispose()
    Check $drawn 'the window could not be captured'
}

Step 15 'uninstall keeps the data, purge removes it' {
    Uninstall
    Check (Test-Path -LiteralPath "$profileDir\.local\share\nier\nier.db") 'the database is gone'
    $null = Install $First
    Check (@(Events | Where-Object { $_.kind -eq 'user_text' }).Count -gt 0) 'the conversation is gone after a new install'
    Uninstall -Purge
}

Step 16 'without Git Bash' {
    StopLeftovers
    Remove-Item -LiteralPath "$profileDir\.claude\fake-claude.log" -ErrorAction SilentlyContinue
    # Workers get the PATH Windows records, so Git leaves it there.
    $lists = foreach ($key in 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment', 'HKCU:\Environment') {
        [pscustomobject]@{ key = $key; path = (Get-Item -LiteralPath $key).GetValue('Path', $null, 'DoNotExpandEnvironmentNames') }
    }
    $lists = @($lists | Where-Object path)
    try {
        foreach ($list in $lists) {
            $gitless = ($list.path -split ';' | Where-Object { $_ -and $_ -notmatch '\\git(\\|$)' }) -join ';'
            Set-ItemProperty -LiteralPath $list.key -Name Path -Value $gitless -Type ExpandString
        }
        Settings
        $null = Install $First
        NewTopic 'without git bash'
        $null = Ask 'hello without git' '^ok: hello without git \[pid \d+\]$'
        Permission 'allow'
        Permission 'deny'
        $line = FakeLog | Where-Object { $_.event -eq 'statusline' } | Select-Object -Last 1
        Check ($line.how -eq 'powershell' -and $line.code -eq 0) "status line: $($line | ConvertTo-Json -Compress)"
        ShownModel
        Uninstall -Purge
    } finally {
        foreach ($list in $lists) { Set-ItemProperty -LiteralPath $list.key -Name Path -Value $list.path -Type ExpandString }
    }
}

Step 17 'a profile path with a space and an accent' {
    StopLeftovers
    $account = 'Zoé Test'
    # The account reads neither the runner's folders nor its temporary files.
    $stage = 'C:\nier-e2e-odd'
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item -LiteralPath $PSCommandPath "$stage\e2e.ps1"
    Copy-Item -LiteralPath $Fake "$stage\fake-claude.exe"
    Copy-Item -LiteralPath $First "$stage\release" -Recurse
    $granted = Run 'icacls.exe' @($stage, '/grant', '*S-1-5-32-545:(OI)(CI)F', '/T')
    Check ($granted.code -eq 0) "icacls: $($granted.out) $($granted.err)"
    $password = "Aa1!$([Guid]::NewGuid().ToString('N').Substring(0, 10))"
    & net.exe user $account $password /add | Out-Null
    Check ($LASTEXITCODE -eq 0) 'the account was not made'
    $credential = [pscredential]::new("$env:COMPUTERNAME\$account", (ConvertTo-SecureString $password -AsPlainText -Force))
    $words = '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$stage\e2e.ps1", '-OddProfile', '-First', "$stage\release", '-Fake', "$stage\fake-claude.exe"
    $child = Start-Process (Get-Process -Id $PID).Path -ArgumentList $words -Credential $credential -LoadUserProfile -WorkingDirectory $stage `
        -RedirectStandardOutput "$work\odd.out" -RedirectStandardError "$work\odd.err" -PassThru
    $null = $child.Handle
    $ended = $child.WaitForExit(600000)
    Write-Host (ReadShared "$work\odd.out") (ReadShared "$work\odd.err")
    Check $ended "the run as $account did not end within 600 s"
    Check ($child.ExitCode -eq 0) "the run as $account ended with code $($child.ExitCode)"
}

Stop-Process -Id $server.Id -Force
# A program left running would hold the output of this step open.
StopLeftovers
Write-Host '== results'
$results | ForEach-Object { Write-Host $_ }
if ($results -match '^FAIL') { exit 1 }
