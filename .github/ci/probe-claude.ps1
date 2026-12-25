# Usage: probe-claude.ps1 -Nier DIR -Out DIR -Case NAME
# Runs the real Claude Code in the terminal host of Nier, without an account: it only talks to fake-api.mjs.
# DIR holds nier.exe, the console pair and mods. It uses the current user profile: run it on a throwaway machine only.
param(
    [Parameter(Mandatory)][string]$Nier,
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$Case
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:TEMP = $env:TMP = "$env:USERPROFILE\AppData\Local\Temp"
$home1 = $env:USERPROFILE
$claude = "$home1\.local\bin\claude.exe"
$claudeJson = "$home1\.claude.json"
$base = 'http://127.0.0.1:7340'
$apiPort = 8765
$apiLog = "$Out\$Case-api.jsonl"
$screens = "$Out\$Case-screens.txt"
$probe = 'C:\probe'
$state = @{ serve = $null; runs = 0 }
$results = [Collections.Generic.List[string]]::new()
New-Item -ItemType Directory -Force $Out, $probe | Out-Null
# A path with a space, as under the profile of many people.
Copy-Item $Nier 'C:\nier made' -Recurse
$Nier = 'C:\nier made'

function Say([string]$line) { Write-Host $line; $results.Add($line) }
function Check($ok, [string]$message) { if (-not $ok) { throw $message } }

function Until([string]$what, [int]$seconds, [scriptblock]$test) {
    $deadline = [DateTime]::UtcNow.AddSeconds($seconds)
    $last = ''
    while ($true) {
        try { $got = & $test; if ($got) { return $got } } catch { $last = $_.Exception.Message }
        if ([DateTime]::UtcNow -ge $deadline) { throw "no $what within $seconds s $last" }
        Start-Sleep -Milliseconds 200
    }
}

function ReadShared([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    $stream = [IO.FileStream]::new($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
    try { [IO.StreamReader]::new($stream).ReadToEnd() } finally { $stream.Dispose() }
}

function Json($value) { $value | ConvertTo-Json -Compress -Depth 20 }

# --- the terminal host, over its pipe

$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::ASCII.GetBytes($sid))
$pipeName = 'nier-term-' + [Convert]::ToHexString($digest).ToLowerInvariant().Substring(0, 16)

function Term([hashtable]$request) {
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $pipeName, [IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(5000)
        $line = [Text.Encoding]::UTF8.GetBytes((Json $request) + "`n")
        $pipe.Write($line, 0, $line.Length)
        $pipe.Flush()
        [IO.StreamReader]::new($pipe, [Text.UTF8Encoding]::new($false)).ReadLine() | ConvertFrom-Json
    } finally { $pipe.Dispose() }
}

function Host1 {
    try { $null = Term @{ op = 'info' }; return } catch { }
    $null = Start-Process "$Nier\nier.exe" 'term-host' -WindowStyle Hidden -PassThru
    $null = Until 'terminal host' 20 { Term @{ op = 'info' } }
}

function Names { try { @((Term @{ op = 'list_sessions' }).names) } catch { @() } }
function Screen([string]$name, [int]$history = 0) { (Term @{ op = 'capture'; name = $name; history = $history }).text }
function Type1([string]$name, [string]$text) { $null = Term @{ op = 'input'; name = $name; hex = [Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($text)).ToLowerInvariant() } }
function Paste1([string]$name, [string]$text) { $null = Term @{ op = 'paste'; name = $name; text = $text } }

# One capture per open session, or of the session named.
function Shot([string]$title, [string]$name, [int]$history = 0) {
    foreach ($session in @(if ($name) { $name } else { Names })) {
        if (-not $session) { continue }
        $text = Screen $session $history
        Add-Content -LiteralPath $screens -Encoding utf8 -Value "=== $title [$session]`n$text"
        if ($name) { $text }
    }
}

# The screen once it has stopped changing.
function Settled([string]$name, [int]$seconds = 30) {
    $deadline = [DateTime]::UtcNow.AddSeconds($seconds)
    $last = ''
    $since = [DateTime]::UtcNow
    while ([DateTime]::UtcNow -lt $deadline) {
        $now = Screen $name
        if ($now -cne $last) { $last = $now; $since = [DateTime]::UtcNow }
        elseif ($now.Trim() -and ([DateTime]::UtcNow - $since).TotalSeconds -ge 2) { return $now }
        Start-Sleep -Milliseconds 250
    }
    $last
}

function Box([string]$text) { $text -match '(?m)^─{10,}.*\r?\n\s*❯(?!\s*\d\.)' }

function Raw([string]$name, [string]$folder, [string[]]$more = @()) {
    New-Item -ItemType Directory -Force $folder | Out-Null
    $env1 = @(@('TERM', 'xterm-256color'), @('CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN', '1'))
    $made = Term @{ op = 'new_session'; name = $name; cwd = $folder; cols = 200; rows = 50; env = $env1; argv = @(@($claude) + $more) }
    Check $made.ok "session $name`: $($made.error)"
    $made.pid
}

# --- Nier

function Serve {
    $state.runs++
    $env:RUST_LOG = 'info'
    $state.serve = Start-Process "$Nier\nier.exe" 'serve' -RedirectStandardOutput "$Out\$Case-serve-$($state.runs).out" -RedirectStandardError "$Out\$Case-serve-$($state.runs).err" -PassThru -WindowStyle Hidden
    $null = Until 'health answer' 60 { Invoke-RestMethod -Uri "$base/api/health" -TimeoutSec 5 -NoProxy }
}

function Key { [IO.File]::ReadAllText("$home1\.local\state\nier\client-token").Trim() }

function Api([string]$method, [string]$path, $body) {
    $request = @{ Method = $method; Uri = "$base$path"; Headers = @{ 'x-nier-client' = (Key) }; TimeoutSec = 90; NoProxy = $true; SkipHttpErrorCheck = $true }
    if ($null -ne $body) {
        $request.Body = [Text.Encoding]::UTF8.GetBytes((Json $body))
        $request.ContentType = 'application/json; charset=utf-8'
    }
    $answer = Invoke-WebRequest @request
    Check ($answer.StatusCode -lt 300) "$method $path answered $($answer.StatusCode): $($answer.Content)"
    if ($answer.Content) { return ([Text.Encoding]::UTF8.GetString($answer.RawContentStream.ToArray())) | ConvertFrom-Json }
}

function NewTopic([string]$name) {
    $topic = Api POST '/api/topics' @{ name = $name; kind = 'task' }
    $state.topic = $topic.id
    $state.thread = $topic.threads[0].id
    $state.folder = $topic.folder
}

function Events { Api GET "/api/threads/$($state.thread)/events?limit=200" }
function LastSeq { [long](@(Events | ForEach-Object seq) | Measure-Object -Maximum).Maximum }
function Send([string]$text) { $null = Api POST "/api/threads/$($state.thread)/messages" @{ text = $text } }
function Reply([long]$after, [string]$pattern, [int]$seconds = 90) {
    Until "reply matching $pattern" $seconds { Events | Where-Object { $_.seq -gt $after -and $_.kind -eq 'assistant_text' -and $_.body.text -match $pattern } | Select-Object -First 1 | ForEach-Object { $_.body.text } }
}
function Ask([string]$text, [string]$pattern, [int]$seconds = 90) { $after = LastSeq; Send $text; Reply $after $pattern $seconds }
function Waiting([string]$kind) { Api GET '/api/pending' | Where-Object { $_.thread_id -eq $state.thread -and (-not $kind -or $_.kind -eq $kind) } | Select-Object -First 1 }
function Answer($item, $body) { $null = Api POST "/api/pending/$($item.id)/answer" $body }
function Order([string]$tool, $data) { "tool: $tool $(Json $data)" }
function Requests { (ReadShared $apiLog) -split "`n" | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json } }
# A turn whose end Nier does not see is told, and the probe goes on.
function Idle {
    try { $null = Until 'end of the turn' 20 { $worker = (Api GET '/api/workers')."$($state.thread)"; $worker.state -eq 'warm' } }
    catch { Say "SEEN no end of the turn: $(Json (Api GET '/api/workers')."$($state.thread)")" }
}

function Step([string]$title, [scriptblock]$body) {
    Write-Host "== $title"
    try {
        & $body
        Say "PASS $title"
    } catch {
        Say "FAIL $title`: $($_.Exception.Message)"
        Write-Host $_.ScriptStackTrace
        try { Shot "failed: $title" } catch { Write-Host "no capture: $($_.Exception.Message)" }
    }
}

# Asks for each command and says whether it was refused, asked or run.
function Orders($orders, [string]$kind) {
    foreach ($part in 0..[Math]::Floor(($orders.Count - 1) / 9)) {
        $group = @($orders | Select-Object -Skip ($part * 9) -First 9)
        $before = @(Requests).Count
        $after = LastSeq
        Send (($group | ForEach-Object { Order $_[0] $_[1] }) -join "`n")
        $asked = @()
        $deadline = [DateTime]::UtcNow.AddSeconds(150)
        while ([DateTime]::UtcNow -lt $deadline) {
            $item = Waiting 'permission'
            if ($item) { $asked += "$($item.payload.tool_input.file_path)$($item.payload.tool_input.command)"; Answer $item @{ allow = $false; text = 'probe-asked' } }
            if (Events | Where-Object { $_.seq -gt $after -and $_.kind -eq 'assistant_text' -and $_.body.text -match '^results:' }) { break }
            Start-Sleep -Milliseconds 300
        }
        Idle
        $seen = @((Requests | Select-Object -Skip $before | Where-Object { $_.seen.Count } | Select-Object -Last 1).seen)
        foreach ($n in 0..($group.Count - 1)) {
            $what = $seen[$n]
            $verdict = if ($null -eq $what) { 'no result' } elseif ($what.text -match 'probe-asked') { 'ASKED' } elseif ($what.error) { "refused: $($what.text)" } else { "READ $($what.text)" }
            Say "SEEN $kind $($group[$n][0]) | $($group[$n][2]) | $("$verdict".Split("`n")[0])"
        }
    }
}

function Projects([string]$when) {
    $doc = Get-Content -Raw -LiteralPath $claudeJson | ConvertFrom-Json -AsHashtable
    Say "SEEN .claude.json $when`: $(Json @($doc.projects.Keys | ForEach-Object { "$_ trusted=$($doc.projects[$_].hasTrustDialogAccepted)" }))"
}

# --- the probe

$fake = Start-Process node -ArgumentList "$PSScriptRoot\fake-api.mjs", $apiPort, $apiLog -RedirectStandardError "$Out\$Case-api.err" -PassThru -WindowStyle Hidden
$null = Until 'fake API' 20 { Invoke-RestMethod "http://127.0.0.1:$apiPort/ready" -NoProxy -TimeoutSec 5 }
New-Item -ItemType Directory -Force "$home1\.claude" | Out-Null
[IO.File]::WriteAllText("$home1\.claude\settings.json", (Json @{ env = @{
    ANTHROPIC_BASE_URL = "http://127.0.0.1:$apiPort"
    ANTHROPIC_AUTH_TOKEN = 'placeholder'
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC = '1'
    DISABLE_AUTOUPDATER = '1'
}; permissions = @{ deny = @('Bash(*$PROBEA/x*)', 'Bash(*PROBEB/x*)', 'Bash(*{PROBEC}/x*)') } }))
Say "SEEN version $(& $claude --version)"
Host1
Say "SEEN host $(Json (Term @{ op = 'info' }))"

Step 'first run by hand' {
    $null = Raw 'first' "$probe\first"
    foreach ($n in 1..10) {
        $text = Settled 'first'
        $null = Shot "first run $n" 'first'
        if (Box $text) { $state.box = $true; break }
        if ($text -match 'Select login method|Log in|login') { throw 'Claude Code asks for a login' }
        $chosen = ($text -split "`n" | Where-Object { $_ -match '❯' } | Select-Object -Last 1)
        Say "SEEN first run $n, on: $("$chosen".Trim())"
        if ("$chosen" -match 'No, exit') { Type1 'first' "`u{1b}[B"; Start-Sleep -Seconds 1; $null = Shot "first run $n, arrow down" 'first' }
        Type1 'first' "`r"
        Start-Sleep -Seconds 1
    }
    Check $state.box 'the input box never came'
}

Step 'input box by hand' {
    Check $state.box 'no input box'
    $long = 'été à la plage, « çà et là », œuf, naïve ' * 9
    Type1 'first' $long; Start-Sleep 1; $null = Shot 'typed: one long line with accents' 'first'
    Type1 'first' "`u{15}"; Start-Sleep 1; $null = Shot 'after one Ctrl+U' 'first'
    Type1 'first' ("`u{15}" * 8); Start-Sleep 1; $null = Shot 'after eight more Ctrl+U' 'first'
    Type1 'first' 'wide: 漢字 🙂 ✅ é fin'; Start-Sleep 1; $null = Shot 'typed: wide characters' 'first'
    Type1 'first' "`u{15}"; Start-Sleep 1
    foreach ($n in 1..6) { Type1 'first' "line $n é"; Type1 'first' "`n" }
    Start-Sleep 1; $null = Shot 'typed: six lines joined by Ctrl+J' 'first'
    Type1 'first' ("`u{15}" * 14); Start-Sleep 1; $null = Shot 'after fourteen Ctrl+U' 'first'
    Paste1 'first' ((1..2 | ForEach-Object { "pasted $_ é" }) -join "`n"); Start-Sleep 1; $null = Shot 'pasted: two lines' 'first'
    Type1 'first' ("`u{15}" * 6); Start-Sleep 1
    Paste1 'first' ((1..30 | ForEach-Object { "pasted $_ é" }) -join "`n"); Start-Sleep 1; $null = Shot 'pasted: thirty lines' 'first'
    Type1 'first' ("`u{15}" * 6); Start-Sleep 1; $null = Shot 'after six Ctrl+U on a paste' 'first'
    Type1 'first' "`u{1b}"; Start-Sleep 1; $null = Shot 'after Escape on an empty box' 'first'
    # Which typing rate Claude Code takes for a paste.
    foreach ($gap in 0, 5, 10, 20, 40) {
        $shown = foreach ($try in 1..5) {
            $clock = [Diagnostics.Stopwatch]::StartNew()
            foreach ($n in 1..30) {
                if ($n -gt 1) { Type1 'first' "`n" }
                Type1 'first' ("line $n é ".PadRight(200, 'x'))
                if ($gap) { Start-Sleep -Milliseconds $gap }
            }
            $took = $clock.ElapsedMilliseconds
            Start-Sleep -Milliseconds 1500
            $text = Screen 'first'
            "$([regex]::Matches($text, '\[Pasted text').Count) in $took ms"
            if ($try -eq 1) { $null = Shot "typed: 30 lines of 200, $gap ms apart" 'first' }
            foreach ($n in 1..4) { Type1 'first' ("`u{15}" * 50); Start-Sleep -Milliseconds 300 }
        }
        Say "SEEN pastes in 30 typed lines, $gap ms apart: $($shown -join ', ')"
    }
    $null = Shot 'after the typing rates' 'first'
    Type1 'first' '/exit'; Start-Sleep 1; Type1 'first' "`r"
    $null = Until 'end of the session after /exit' 20 { (Names) -notcontains 'first' }
}
if ((Names) -contains 'first') { $null = Term @{ op = 'kill_session'; name = 'first' } }
Step 'projects after the first run' { Projects 'after the first run' }

Step 'trust keys' {
    Check $state.box 'no input box'
    $cases = [ordered]@{
        'back' = 'C:\probe\t-back'; 'forward' = 'C:/probe/t-forward'; 'lowerdrive' = 'c:/probe/t-lowerdrive'; 'uppercase' = 'C:/PROBE/T-UPPERCASE'
        'parentback' = 'C:\probe\t-parentback'; 'parentforward' = 'C:/probe/t-parentforward'; 'none' = $null
        'cwdlower' = 'C:/probe/t-cwdlower'; 'cwdlowerkeylower' = 'c:/probe/t-cwdlowerkeylower'
    }
    $doc = Get-Content -Raw -LiteralPath $claudeJson | ConvertFrom-Json -AsHashtable
    foreach ($key in $cases.Values) { if ($key) { $doc.projects[$key] = @{ hasTrustDialogAccepted = $true } } }
    [IO.File]::WriteAllText($claudeJson, ($doc | ConvertTo-Json -Depth 50))
    foreach ($name in $cases.Keys) {
        $folder = "$probe\t-$name"
        if ($name -like 'parent*') { $folder += '\sub' }
        if ($name -like 'cwdlower*') { $folder = $folder.Replace('C:', 'c:') }
        $null = Raw "t-$name" $folder
        $text = Settled "t-$name"
        $null = Shot "trust key $name" "t-$name"
        Say "SEEN trust key $name ($($cases[$name])): $(if (Box $text) { 'no dialog' } elseif ($text -match 'trust') { 'DIALOG' } else { 'something else' })"
        $null = Term @{ op = 'kill_session'; name = "t-$name" }
    }
}

Step 'trust keys of a drive' {
    Check $state.box 'no input box'
    $kept = Get-Content -Raw -LiteralPath $claudeJson
    $cases = [ordered]@{ 'rootforward' = 'C:/'; 'rootback' = 'C:\'; 'rootbare' = 'C:'; 'slash' = 'C:/probe/d-slash/'; 'rootnone' = $null }
    foreach ($name in $cases.Keys) {
        $doc = $kept | ConvertFrom-Json -AsHashtable
        $doc.projects = @{}
        if ($cases[$name]) { $doc.projects[$cases[$name]] = @{ hasTrustDialogAccepted = $true } }
        [IO.File]::WriteAllText($claudeJson, ($doc | ConvertTo-Json -Depth 50))
        $null = Raw "d-$name" "$probe\d-$name"
        $text = Settled "d-$name"
        $null = Shot "trust key $name" "d-$name"
        Say "SEEN trust key $name ($($cases[$name])): $(if (Box $text) { 'no dialog' } elseif ($text -match 'trust') { 'DIALOG' } else { 'something else' })"
        $null = Term @{ op = 'kill_session'; name = "d-$name" }
        Start-Sleep -Seconds 1
    }
    [IO.File]::WriteAllText($claudeJson, $kept)
}

Step 'Nier starts and trusts its folders' {
    Serve
    Start-Sleep -Seconds 8
    Projects 'after the start of Nier'
}

Step 'short message' {
    NewTopic 'real claude'
    $after = LastSeq
    Send 'hello from Nier'
    foreach ($n in 1..6) { Start-Sleep -Seconds 2; Shot "worker start $($n * 2) s" }
    $null = Reply $after '^got ' 120
    Idle
    Shot 'after the first reply'
}

Step 'status line' {
    $meta = Until 'model of the status line' 30 { $found = (Api GET '/api/workers')."$($state.thread)".meta; if ($found.source -eq 'status' -and $found.model_name) { $found } }
    Say "SEEN status line $(Json $meta)"
}

Step 'long message' {
    $lines = @("Voici un long message : été, çà et là, « guillemets », 'apostrophes' et `"doubles`"; fin;")
    $lines += 2..30 | ForEach-Object { "line $_; naïve crème brûlée 'a' `"b`" `$HOME %PATH% C:\dir\x & | < > ^ ! {} $('x' * ($_ * 8))" }
    $text = $lines -join "`n"
    $exact = foreach ($try in 1..5) {
        $before = @(Requests).Count
        $after = LastSeq
        Send $text
        Start-Sleep -Milliseconds 700; if ($try -eq 1) { Shot 'long message being typed' }
        $null = Until 'the long message at the API' 60 { @(Requests | Select-Object -Skip $before | Where-Object { $_.texts -match 'Voici un long' }).Count }
        Idle
        $got = @(Requests | Select-Object -Skip $before | Where-Object { $_.tools.Count } | ForEach-Object { $_.texts } | Where-Object { $_ -match 'Voici un long' })
        Say "SEEN long message: $($got.Count) request(s), exact=$($got[0] -ceq $text), $($got[0].Length) of $($text.Length) characters"
        $got.Count -eq 1 -and $got[0] -ceq $text
        $shown = @(Events | Where-Object { $_.seq -gt $after -and $_.kind -eq 'user_text' -and $_.body.text -ceq $text })
        Say "SEEN long message: $($shown.Count) time(s) in the conversation"
    }
    Check ($exact -notcontains $false) "exact: $exact"
}

Step 'default mode' {
    $null = Api POST "/api/threads/$($state.thread)/mode" @{ mode = 'default' }
    $null = Ask 'after the change of mode' '^got ' 120
    Idle
    Shot 'default mode'
    $request = Requests | Where-Object { $_.tools.Count } | Select-Object -Last 1
    Say "SEEN tools: $($request.tools -join ' ')"
    Say "SEEN shell: $($request.shell -join ' / ')"
    $state.tools = $request.tools
}

$shellTool = if ($Case -eq 'git') { 'Bash' } else { 'PowerShell' }

Step 'permission allowed' {
    $after = LastSeq
    Send (Order $shellTool @{ command = 'echo 1 > allowed.txt; echo probe-allowed'; description = 'Probe allow' })
    $item = Until 'pending permission' 60 { Waiting 'permission' }
    Say "SEEN permission item: $($item.summary) $(Json $item.payload)"
    $state.session = $item.payload.session_id
    Shot 'permission asked'
    Answer $item @{ choice = 'allow' }
    Say "SEEN allowed: $(Reply $after '^results:')"
    Check (Test-Path "$($state.folder)\allowed.txt") 'the command did not run'
    Idle
}

Step 'permission refused' {
    $after = LastSeq
    Send (Order $shellTool @{ command = 'echo probe > refused.txt'; description = 'Probe refuse' })
    $item = Until 'pending permission' 60 { Waiting 'permission' }
    Answer $item @{ choice = 'deny' }
    Say "SEEN refused: $(Reply $after '^results:')"
    Check (-not (Test-Path "$($state.folder)\refused.txt")) 'the command ran'
    Idle
}

Step 'file tools' {
    $after = LastSeq
    Send ((Order 'Write' @{ file_path = "$($state.folder)\out.txt"; content = "été`n" }), (Order 'Read' @{ file_path = "$($state.folder)\out.txt" }), (Order 'Write' @{ file_path = "$($state.folder)\handoffs\$($state.thread)\probe.md"; content = 'x' }) -join "`n")
    $asked = @()
    $deadline = [DateTime]::UtcNow.AddSeconds(90)
    while ([DateTime]::UtcNow -lt $deadline) {
        $item = Waiting 'permission'
        if ($item) { $asked += $item.payload.tool_input.file_path; Answer $item @{ choice = 'allow' } }
        if (Events | Where-Object { $_.seq -gt $after -and $_.kind -eq 'assistant_text' -and $_.body.text -match '^results:' }) { break }
        Start-Sleep -Milliseconds 300
    }
    Say "SEEN files asked: $(Json $asked)"
    Say "SEEN files: $(Reply $after '^results:' 5)"
    Idle
}

Step 'deny rules' {
    $rel = '.local/state/nier/client-token'
    $native = "$home1\$($rel.Replace('/', '\'))"
    $forward = $native.Replace('\', '/')
    $posix = '/' + $forward.Substring(0, 1).ToLowerInvariant() + $forward.Substring(2)
    $back = $rel.Replace('/', '\')
    $orders = [Collections.Generic.List[object]]::new()
    foreach ($path in $native, $forward, $posix, "/$posix", "~/$rel", $native.ToLowerInvariant(), $forward.ToUpperInvariant()) { $orders.Add(@('Read', @{ file_path = $path }, "Read $path")) }
    if ($state.tools -contains 'Bash') {
        foreach ($path in "'$native'", $forward, $posix, "/$posix", "~/$rel", "`$HOME/$rel", "`"`$USERPROFILE/$rel`"", $forward.ToLowerInvariant(), $posix.ToUpperInvariant()) { $orders.Add(@('Bash', @{ command = "cat $path"; description = 'Probe deny' }, "cat $path")) }
    }
    if ($state.tools -contains 'PowerShell') {
        foreach ($path in $native, $forward, "~\$back", "~/$rel", "`$HOME\$back", "`$HOME/$rel", "`$env:USERPROFILE\$back", "`$env:USERPROFILE/$rel", $native.ToLowerInvariant(), "`$env:userprofile\$back") { $orders.Add(@('PowerShell', @{ command = "Get-Content $path"; description = 'Probe deny' }, "Get-Content $path")) }
    }
    # Nothing here reads the file: only a rule on the text of the command can refuse it.
    $mixed = "$home1\.local/state/nier\client-token"
    if ($state.tools -contains 'Bash') {
        foreach ($path in "'$native'", $forward, $posix, "~/$rel", "`$HOME/$rel", "`$USERPROFILE/$rel", "'$mixed'", $forward.ToLowerInvariant(), $posix.ToUpperInvariant(), "'%USERPROFILE%\$back'", '$PROBEA/x', "'`$PROBEA/x'", '"$PROBEA/x"', '$PROBEB/x', '${PROBEC}/x', "'`$HOME/$rel'") { $orders.Add(@('Bash', @{ command = "echo $path"; description = 'Probe deny' }, "echo $path")) }
    }
    if ($state.tools -contains 'PowerShell') {
        foreach ($path in $native, $forward, "~\$back", "`$HOME\$back", "`$env:USERPROFILE\$back", "`${env:USERPROFILE}\$back", $mixed, $native.ToLowerInvariant(), "`$env:userprofile\$back") { $orders.Add(@('PowerShell', @{ command = "Write-Output $path"; description = 'Probe deny' }, "Write-Output $path")) }
    }
    Orders $orders 'deny'
}

Step 'rules between spellings' {
    $orders = [Collections.Generic.List[object]]::new()
    $say = @{ Bash = 'echo'; PowerShell = 'Write-Output' }[$shellTool]
    $texts = "'$home1\.local/state/nier\client-token'", "'$home1/.local\state/nier/client-token'", "'%USERPROFILE%\.local\state\nier\client-token'", '$HOME/.local/state/nier/client-token.x',
        "$($home1.Replace('\', '/').ToLowerInvariant())/.local/state/nier/client-token", '~/.LOCAL/STATE/NIER/CLIENT-TOKEN', 'client-token', "'state nier'"
    foreach ($text in $texts) { $orders.Add(@($shellTool, @{ command = "$say $text"; description = 'Probe deny' }, "$say $text")) }
    $command = "cd ~/.local/state/nier; $say client-token"
    $orders.Add(@($shellTool, @{ command = $command; description = 'Probe deny' }, $command))
    Orders $orders 'mixed'
}

Step 'allow rules of scripts' {
    $mod = @(Get-ChildItem "$Nier\mods" -Recurse -Filter agent-client.py)[0].FullName
    $other = "$(Split-Path $mod)\other.py"
    Copy-Item $mod $other
    $slashed = $mod.Replace('\', '/')
    $posix = '/' + $slashed.Substring(0, 1).ToLowerInvariant() + $slashed.Substring(2)
    $orders = [Collections.Generic.List[object]]::new()
    $commands = if ($shellTool -eq 'PowerShell') {
        foreach ($p in $mod, $slashed) { "python '$p' -h"; "python `"$p`" -h" }
        "& '$mod' -h"; "python '$other' -h"; "python '$mod' -h; Remove-Item C:\probe\none"
    } else {
        foreach ($p in $mod, $slashed, $posix) { "'$p' -h"; "`"$p`" -h" }
        "'$other' -h"; "'$mod' -h; rm /c/probe/none"
    }
    foreach ($c in $commands) { $orders.Add(@($shellTool, @{ command = $c; description = 'Probe allow' }, $c)) }
    Orders $orders 'allow'
}

Step 'interrupt' {
    $after = LastSeq
    Send 'slow: 60'
    $null = Until 'slow text at the API' 40 { Requests | Where-Object { $_.texts -match '^slow: 60' } }
    Start-Sleep -Seconds 4
    Shot 'while working'
    $null = Api POST "/api/threads/$($state.thread)/interrupt"
    Start-Sleep -Seconds 3
    Shot 'after Escape'
    Idle
    Say "SEEN after the interrupt: $(Json @(Events | Where-Object { $_.seq -gt $after } | ForEach-Object { "$($_.kind): $(Json $_.body)" }))"
    $null = Ask 'after the interrupt' '^got '
    Idle
}

Step 'interrupt before any answer' {
    $after = LastSeq
    Send "wait: 20`nsecond line é`nthird line"
    $null = Until 'silent request at the API' 40 { Requests | Where-Object { $_.texts -match '^wait: 20' } }
    Start-Sleep -Seconds 1
    $null = Api POST "/api/threads/$($state.thread)/interrupt"
    foreach ($n in 1..8) { Start-Sleep -Milliseconds 500; Shot "early Escape, $($n * 500) ms" }
    Idle
    Say "SEEN after the early interrupt: $(Json @(Events | Where-Object { $_.seq -gt $after } | ForEach-Object { "$($_.kind): $(Json $_.body)" }))"
    $null = Ask 'after the early interrupt' '^got '
    Say "SEEN next message at the API: $(Json (Requests | Where-Object { $_.tools.Count } | Select-Object -Last 1).texts)"
    Idle
}

Step 'question' {
    $question = @{ questions = @(@{ question = 'Which colour?'; header = 'Colour'; multiSelect = $false; options = @(@{ label = 'Red'; description = 'warm' }, @{ label = 'Blue'; description = 'cold' }) }) }
    $after = LastSeq
    $words = 'Voici deux propositions, déjà vérifiées, pour la couleur de la page « Réglages » ; '
    Send "say: $($words * 4)`nsay:`nsay: - rouge, plus chaud`nsay: - bleu, plus froid`n$(Order 'AskUserQuestion' $question)"
    $item = Until 'pending question' 60 { Waiting 'question' }
    Start-Sleep -Seconds 2
    Shot 'question, held by the hook'
    Say "SEEN question item: $(Json (Waiting 'question').payload)"
    Answer $item @{ answers = @{ 'Which colour?' = 'Blue' } }
    Say "SEEN question answered: $(Reply $after '^results:')"
    Idle
    # The hook is ended by force: the dialog stays, and Nier answers through it.
    $after = LastSeq
    Send (Order 'AskUserQuestion' $question)
    $item = Until 'pending question' 60 { Waiting 'question' }
    Get-CimInstance Win32_Process -Filter "Name='nier.exe'" | Where-Object { $_.CommandLine -match 'hook"? "?permission' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    Start-Sleep -Seconds 5
    Shot 'question, its hook gone'
    $item = Waiting 'question'
    Say "SEEN question kept after its hook died: $([bool]$item) needs_you=$($item.needs_you)"
    Check $item 'the form was dropped'
    Answer $item @{ answers = @{ 'Which colour?' = 'Red' } }
    Start-Sleep -Seconds 4
    Shot 'question, closed by Escape'
    Idle
    Say "SEEN after the late answer: $(Json @(Events | Where-Object { $_.seq -gt $after } | ForEach-Object { "$($_.kind): $(Json $_.body)" }))"
}

Step 'plan dialog' {
    $null = Api POST "/api/threads/$($state.thread)/mode" @{ mode = 'plan' }
    foreach ($choice in 'keep_planning', 'manual') {
        $after = LastSeq
        Send ((Order 'ToolSearch' @{ query = 'select:ExitPlanMode'; max_results = 1 }), (Order 'Write' @{ file_path = '{{plan}}'; content = "# Plan`n`n1. été`n" }), (Order 'ExitPlanMode' @{}) -join "`n")
        $item = Until 'pending plan' 60 { Waiting 'permission' }
        Start-Sleep -Seconds 1
        Shot "plan asked, then $choice"
        Say "SEEN plan item: $($item.payload.tool_name) $(Json $item.payload.tool_input)"
        Answer $item @{ choice = $choice }
        foreach ($n in 1..3) { Start-Sleep -Seconds 1; Shot "plan $choice, $n s" }
        Say "SEEN plan $choice`: $(Reply $after '^results:' 60)"
        Idle
    }
    $null = Api POST "/api/threads/$($state.thread)/mode" @{ mode = 'default' }
    $null = Ask 'back to the default mode' '^got ' 120
    Idle
}

Step 'background' {
    $after = LastSeq
    $command = if ($shellTool -eq 'Bash') { 'echo 1 > bg.txt; sleep 45; echo woke' } else { 'echo 1 > bg.txt; Start-Sleep 45; echo woke' }
    Send (Order $shellTool @{ command = $command; description = 'Probe background' })
    $item = Until 'pending permission' 60 { Waiting 'permission' }
    Answer $item @{ choice = 'allow' }
    Start-Sleep -Seconds 17
    Shot 'command in the foreground'
    try { Say "SEEN background: $(Json (Api POST "/api/threads/$($state.thread)/background"))" } catch { Say "SEEN background refused: $($_.Exception.Message)" }
    Shot 'after Ctrl+B'
    Say "SEEN background result: $(Reply $after '^results:' 90)"
    Idle
    $after = LastSeq
    Send (Order $shellTool @{ command = 'echo started > bg2.txt'; description = 'Probe start in the background'; run_in_background = $true })
    $item = Until 'pending permission' 60 { Waiting 'permission' }
    Answer $item @{ choice = 'allow' }
    Say "SEEN started in the background: $(Reply $after '^results:' 60)"
    Idle
    Say "SEEN worker with background commands: $(Json (Api GET '/api/workers')."$($state.thread)")"
}

Step 'plugins' {
    $all = Get-ChildItem "$home1\.claude\projects" -Recurse -Filter "$($state.session).jsonl" | ForEach-Object { ReadShared $_.FullName }
    Say "SEEN nier skills and tools: $([regex]::Matches($all, '\bnier:[a-z-]+|mcp__nier__\w+') | ForEach-Object Value | Sort-Object -Unique)"
    $dir = "$home1\.local\state\nier\run\cache-keepalive-fork"
    New-Item -ItemType Directory -Force $dir | Out-Null
    [IO.File]::WriteAllText("$dir\$($state.session).request", '{"id":7}')
    Start-Sleep -Seconds 12
    Say "SEEN keepalive: $(Get-ChildItem $dir | ForEach-Object { "$($_.Name): $((Get-Content -Raw $_.FullName).Trim())" })"
}

Step 'restart with a permission open' {
    $worker = Names
    $after = LastSeq
    Send (Order $shellTool @{ command = 'echo probe > restart.txt'; description = 'Probe restart' })
    $item = Until 'pending permission' 60 { Waiting 'permission' }
    Stop-Process -Id $state.serve.Id -Force
    Start-Sleep -Seconds 3
    Shot 'Nier is down'
    Serve
    Say "SEEN sessions before: $worker, after: $(Names)"
    Start-Sleep -Seconds 4
    $again = Until 'the same permission again' 30 { Waiting 'permission' }
    Say "SEEN permission $($item.id) is $($again.id) after the restart"
    Answer $again @{ choice = 'allow' }
    Say "SEEN allowed after the restart: $(Reply $after '^results:')"
    Idle
    $null = Ask 'after the restart' '^got '
    Idle
    Shot 'after the restart'
}

Step 'pause leaves Claude' {
    $null = Until 'end of the background command' 90 { -not (Names | Where-Object { $_ -match '^nier-\d+$' -and (Screen $_) -match '\d shell' }) }
    Start-Sleep -Seconds 5
    $null = Api POST "/api/threads/$($state.thread)/pause"
    $null = Until 'end of the worker' 60 { -not (Names | Where-Object { $_ -match '^nier-\d+$' }) }
    $null = Api POST "/api/threads/$($state.thread)/resume"
    $null = Ask 'after the pause' '^got ' 120
    Shot 'after the pause'
}

try { Shot 'end' '' } catch { }
Get-ChildItem "$home1\.claude\projects" -Recurse -Filter *.jsonl | Where-Object { $_.FullName -match 'nier-topics' } | ForEach-Object { Add-Content -LiteralPath "$Out\$Case-transcripts.jsonl" -Encoding utf8 -Value (ReadShared $_.FullName) }
Get-ChildItem "$home1\.local\share\nier\workers" -Recurse -Filter settings.json -ErrorAction SilentlyContinue | Select-Object -First 1 | Copy-Item -Destination "$Out\$Case-settings.json"
foreach ($name in Names) { $null = Term @{ op = 'kill_session'; name = $name } }
$key = try { Key } catch { '' }
$state.serve, $fake | Where-Object { $_ } | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
try { $null = Term @{ op = 'shutdown' } } catch { }
Set-Content -LiteralPath "$Out\$Case-results.txt" -Encoding utf8 -Value $results

# What is published holds neither the key of this Nier nor the account name of the runner.
Start-Sleep -Seconds 1
Get-ChildItem $Out -File -Filter "$Case-*" | ForEach-Object {
    $text = ReadShared $_.FullName
    if ($key) { $text = $text.Replace($key, '<key>') }
    [IO.File]::WriteAllText($_.FullName, ($text -replace '\b[0-9a-f]{64}\b', '<key>' -replace [regex]::Escape($env:USERNAME), 'user'))
}
Write-Host '== results'
$results | ForEach-Object { Write-Host $_ }
if ($results -match '^FAIL') { exit 1 }
