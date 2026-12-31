# Fixed program embedded in the collector. Only mode and an unsigned app ID vary.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
$source = [Console]::In.ReadToEnd()
$mode = $env:AMADEUS_BOOST_MODE
$app = [uint32]$env:AMADEUS_BOOST_APP
$session = (Get-Process -Id $PID).SessionId
$locks = [Collections.Generic.List[IO.FileStream]]::new()

function Verified($file, $hash) {
    $locks.Add([IO.File]::Open($file,'Open','Read','Read'))
    $sig = Get-AuthenticodeSignature -LiteralPath $file
    return ($sig.Status -eq 'Valid' -and
        $sig.SignerCertificate.GetNameInfo(0,0) -eq '雷神（武汉）网络技术有限公司' -and
        (Get-FileHash -LiteralPath $file).Hash -eq $hash)
}

function Clients {
    $live = @{}
    foreach ($p in @(Get-Process -Name leigod -ErrorAction SilentlyContinue)) {
        if ($p.SessionId -ne $session) {throw 'session'}
        try { $live[[string]$p.Id] = $worker::VerifiedStart($p.Id,$exe) }
        catch { if (Get-Process -Id $p.Id -ErrorAction SilentlyContinue) {throw} }
    }
    return $live
}

# A title is accepted only from an exact numeric Steam URI in LeiGod's installed catalog.
function Catalog($folder, $target, $region) {
    $uri = 'steam://rungameid/' + $target
    $games = @{}
    foreach ($f in [IO.Directory]::EnumerateFiles($folder)) {
        $file = [IO.FileInfo]::new($f)
        if ($file.Name -cnotmatch '^[0-9a-f]{32}$' -or $file.Length -gt 8000000) {continue}
        $stream = $file.OpenRead()
        $gzip = [IO.Compression.GzipStream]::new($stream,[IO.Compression.CompressionMode]::Decompress)
        $buffer = [IO.MemoryStream]::new()
        try {
            $chunk = [byte[]]::new(65536)
            while (($n = $gzip.Read($chunk,0,$chunk.Length)) -gt 0) {
                if ($buffer.Length + $n -gt 32000000) {throw 'size'}
                $buffer.Write($chunk,0,$n)
            }
            $data = [Text.Encoding]::UTF8.GetString($buffer.ToArray()) | ConvertFrom-Json
        } catch {continue} finally {$gzip.Dispose(); $stream.Dispose(); $buffer.Dispose()}
        foreach ($game in $data.game_list) {
            $id = [string]$game.id
            if ($game.client_launch_config_v11.Steam -cne $uri -or [string]$game.is_show_v11 -ceq '0' -or
                $id -cnotmatch '^[1-9][0-9]{0,9}\z' -or [long]$id -gt [int]::MaxValue -or
                $game.title -isnot [string] -or $game.title -notmatch '^[^\p{C}]{1,80}\z') {continue}
            $regions = @($game.area.include_region_codes -split ',' | Where-Object {$_})
            if ($null -ne $region -and $regions.Count -and $region -notin $regions) {continue}
            $games[$id] = $game.title
        }
    }
    return $games
}

function ParseEvents($lines, $born, $games, $target) {
    $state = 'unknown'
    $title = $stamp = ''
    foreach ($line in $lines) {
        if ($line -notmatch '^\[(\d+)\]\[([\d :-]+\.\d+)\] \[\w+\] +(.+)$') {continue}
        $key = $Matches[1]
        $time = $Matches[2]
        $event = $Matches[3]
        if (!$born.ContainsKey($key) -or $time -lt $born[$key] -or $time -lt $stamp) {continue}
        if ($event -match '^ipc handle (stop|start)-acc with ') {$stamp=$time; $state='needs_attention'; continue}
        if ($event -notmatch '^notify \[accelerating-status-change\] (.+)$') {continue}
        $stamp = $time
        $state = 'needs_attention'
        try {$item = $Matches[1] | ConvertFrom-Json} catch {continue}
        if ($item.status -ceq 'normal') {$state='not_accelerated'; continue}
        $id = [string]$item.id
        $name = $item.option.game_name
        if ($item.status -ceq 'running' -and $id -match '^[1-9][0-9]{0,9}$' -and
            [string]$item.option.game_id -ceq $id -and $name -is [string] -and $name -match '^[^\p{C}]{1,80}$') {
            if ($target -eq 0 -or $games[$id] -ceq $name) {
                $title = $name
                $state = 'accelerated'
            } else {$state = 'other_game'}
        }
    }
    return @{state=$state; title=$title; stamp=$stamp}
}

# Protocol records only. Never export a log line or infer success from a clock button.
function RouteEvidence($lines, $born, $games, $target, [datetime]$now) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $format = "yyyy-MM-dd HH:mm:ss.fff"
    $cutoff = $now.AddSeconds(-12).ToString($format,$culture)
    $upper = $now.ToString($format,$culture)
    for ($i=$lines.Length-1; $i -ge 0; $i--) {
        if ($lines[$i] -notmatch '^\[(\d+)\]\[([\d :-]+\.\d+)\] \[\w+\] +\[socket\]: receive (.+)$') {continue}
        $key = $Matches[1]
        $stamp = $Matches[2]
        $payload = $Matches[3]
        if ($payload -ceq "heartbeat") {continue}
        if (!$born.ContainsKey($key) -or $stamp -lt $born[$key]) {continue}
        if ($stamp -gt $upper) {return}
        try {
            [void][datetime]::ParseExact($stamp,$format,$culture)
            $record = $payload | ConvertFrom-Json -ErrorAction Stop
        } catch {return}
        if ($record.method -notin 100006,100007,100008) {continue}
        $pending = @{state='needs_attention'; stamp=$stamp}
        if ($record.code -ne 200 -or $record.method -eq 100006) {
            if ($stamp -ge $cutoff) {return $pending}
            return
        }
        if ($record.method -eq 100007) {
            $id = [string]$record.data.game_id
            if ($id -ne '-1' -and ($id -notmatch '^[1-9][0-9]*$' -or ($target -and !$games.ContainsKey($id)))) {return $pending}
            return @{state='not_accelerated'; stamp=$stamp}
        }
        if ($stamp -lt $cutoff) {return}
        # Notification 7 is a live route sample, 1 is the acceleration result.
        if ($record.notify -eq 7) {
            if ([string]$record.data.delay -notmatch '^[0-9]+$' -and
                ($null -eq $record.data.line_delay -or $null -eq $record.data.timestamp)) {return $pending}
        } elseif ($record.notify -eq 1) {
            if (($record.data.acc_result -isnot [long] -and $record.data.acc_result -isnot [int]) -or
                ($record.data.accinfo_code -isnot [long] -and $record.data.accinfo_code -isnot [int]) -or
                $record.data.acc_result -ne 0 -or $record.data.accinfo_code -ne 0) {return $pending}
        } else {continue}
        $id = [string]$record.data.game_id
        if ($id -notmatch '^[1-9][0-9]{0,9}$') {return}
        if ($target -and !$games.ContainsKey($id)) {return @{state='other_game'; stamp=$stamp}}
        return @{state='accelerated'; stamp=$stamp}
    }
}

# Use the region of the installed client, not the selected game server.
function ClientRegion($folder) {
    try {
        $file = [IO.DirectoryInfo]::new($folder).GetFiles('*.json') | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if (!$file -or $file.Length -gt 2MB) {return}
        $data = [IO.File]::ReadAllText($file.FullName) | ConvertFrom-Json
        foreach ($event in $data.events) {
            if ($event.name -ceq 'renderer.game_list_init.start' -and [string]$event.detail.regionCode -match '^\d+$') {
                return [string]$event.detail.regionCode
            }
        }
    } catch {return}
}

# The file name may still refer to the day the client started.
function LogFiles($kind) {
    foreach ($dir in $logDirs) {
        if (![IO.Directory]::Exists($dir)) {continue}
        [IO.DirectoryInfo]::new($dir).GetFiles("$kind-*.log") |
            Where-Object Name -Match '^(log|main|socket)-\d{4}-\d{1,2}-\d{1,2}\.log$' |
            Sort-Object LastWriteTimeUtc | Select-Object -Last 2
    }
}

function Mark {
    $cursor = @{}
    foreach ($kind in 'main','socket','log') {
        foreach ($file in LogFiles $kind) {$cursor[$file.FullName] = $file.Length}
    }
    $cursor.since = [datetime]::Now
    return $cursor
}

function LogTail($kind,$mark) {
    $limit = if ($kind -eq 'main') {2000000} else {65536}
    foreach ($file in (LogFiles $kind | Sort-Object LastWriteTimeUtc)) {
        try {
            $stream = [IO.File]::Open($file.FullName,'Open','Read','ReadWrite,Delete')
            $offset = if ($mark) {[long]$mark[$file.FullName]} else {0L}
            if ($offset -gt $stream.Length) {$offset = 0L}
            $stream.Position = [Math]::Max($offset,$stream.Length-$limit)
            $reader = [IO.StreamReader]::new($stream,[Text.Encoding]::UTF8)
            $text = $reader.ReadToEnd()
            if ($mark) {$text = $text.Substring(0,$text.LastIndexOf([char]10)+1)}
            $text -split '\r?\n'
        } catch [IO.FileNotFoundException] {continue}
        finally {if ($stream) {$stream.Dispose()}}
    }
}

function SessionStarts($mark) {
    $born = @{}
    foreach ($id in $clients.Keys) {
        $start = if ($clients[$id] -lt $mark.since) {$mark.since} else {$clients[$id]}
        $born[$id]=$start.ToString('yyyy-MM-dd HH:mm:ss.fff',[Globalization.CultureInfo]::InvariantCulture)
    }
    return $born
}

function Current($mark) {
    $born = SessionStarts $mark
    $state = ParseEvents @(LogTail 'main' $mark) $born $games $app
    if ($mode -eq 'pause') {return $state}
    $route = RouteEvidence @(LogTail 'socket' $mark) $born $games $app ([datetime]::Now)
    if ($route -and $route.stamp -gt $state.stamp) {return $route}
    return $state
}

function Dispatched($path,$mark) {
    $born = SessionStarts $mark
    $jump = 'jump:path=' + [regex]::Escape($path) + '(?![a-zA-Z0-9_&/=])'
    foreach ($line in LogTail 'log' $mark) {
        if ($line -cmatch '^\[(\d+)\]\[([\d :-]+\.\d+)\] \[\w+\] +\[deepLink\] dispatch notify-renderer:.*open-client-page' -and
            $born.ContainsKey($Matches[1]) -and $Matches[2] -ge $born[$Matches[1]] -and $line -cmatch $jump) {return $true}
    }
    return $false
}

function LoadWindow {
    $fw = [Runtime.InteropServices.RuntimeEnvironment]::GetRuntimeDirectory()
    $refs = @('System.Drawing.dll','System.dll','System.Core.dll',
              ($fw+'System.Runtime.WindowsRuntime.dll'),($fw+'System.Runtime.dll'))
    foreach ($name in 'Foundation','Storage','Media','Graphics','Globalization') {
        $refs += [IO.Path]::Combine([Environment]::SystemDirectory,'WinMetadata',('Windows.'+$name+'.winmd'))
    }
    # Windows PowerShell Add-Type tries to load .winmd as managed assemblies.
    # Pass metadata to the Framework compiler as references only.
    $compiler = [Microsoft.CSharp.CSharpCodeProvider]::new()
    try {
        $options = [CodeDom.Compiler.CompilerParameters]::new()
        $options.GenerateInMemory = $true
        $options.ReferencedAssemblies.AddRange([string[]]$refs)
        $build = $compiler.CompileAssemblyFromSource($options, [string[]]@($source))
        if ($build.Errors.HasErrors) {throw 'window compilation'}
        return $build.CompiledAssembly.GetType('CollectorLeiGod',$true)
    } finally {$compiler.Dispose()}
}

# Take one snapshot, perform one operation, then only observe. A dispatched
# navigation alone never confirms that time is being consumed for the game.
function Issue($action,$value) {
    $original = $clients
    $openingHome = $action -eq 'open' -and $value -ceq 'home'
    $mark = Mark
    $result = $worker::Run($exe,[int[]]@($clients.Keys),$action,$value)
    if ($result -notin 'sent','pause_verified') {return $result}
    do {
        $clients = Clients
        if ($original.Count) {
            foreach ($id in @($clients.Keys)) {
                if ($clients[$id] -ne $original[$id]) {$clients.Remove($id)}
            }
            if (!$clients.Count) {return 'unconfirmed'}
        }
        if ($action -eq 'open') {
            if (Dispatched $value $mark) {
                if ($openingHome) {return 'client_running'}
                return 'detail_requested'
            }
        } else {
            $after = Current $mark
            if ($action -eq 'start' -and $after.state -in 'accelerated','other_game') {return $after.state}
            if ($action -eq 'pause' -and $after.state -eq 'not_accelerated') {return 'paused'}
        }
        Start-Sleep -Milliseconds 350
    } while ($timer.ElapsedMilliseconds -lt 28000)
    if ($openingHome) {return 'client_starting'}
    if ($action -eq 'start') {return 'sent'}
    return 'unconfirmed'
}

function Run {
    if ($mode -notin 'open','start','pause','status' -or ($mode -eq 'start' -and !$app)) {return 'declined'}
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $exe = $env:AMADEUS_BOOST_EXE
    $base = [IO.Path]::GetDirectoryName($exe)
    if (!(Verified $exe 'E1F34E1D7587E7A00DFDD67747EB3ACE8F9CDDBB952966B497FD71B1162C0D8A')) {return 'unsupported'}
    $worker = LoadWindow
    $clients = Clients
    $profileDir = [IO.Path]::Combine($env:APPDATA,'leigod')
    $logDirs = @([IO.Path]::Combine($base,'resources','llogs'),
                 [IO.Path]::Combine($profileDir,'llogs'),[IO.Path]::Combine($profileDir,'logs'))
    if (!$clients.Count) {
        if ($mode -in 'status','pause') {return 'client_not_running'}
        if ((Clients).Count -or (Get-Process leigod_launcher -ErrorAction SilentlyContinue)) {return 'client_starting'}
        $result = Issue 'open' 'home'
        if ($result -ne 'client_running' -or !$app) {return $result}
        Start-Sleep -Milliseconds 1500
        $clients = Clients
        if (!$clients.Count) {return 'client_not_running'}
    }
    if ($mode -eq 'open' -and !$app) {return 'client_running'}
    $games = @{}
    if ($app) {
        $region = ClientRegion ([IO.Path]::Combine($profileDir,'startup-metrics'))
        $games = Catalog ([IO.Path]::Combine($base,'resources','static')) $app $region
        if (!$games.Count) {return 'no_matching_title'}
    }
    $before = Current
    if ($mode -eq 'status') {
        if ($before.state -ne 'unknown') {return $before.state}
        if (!$app) {return 'no_session_evidence'}
        return $worker::ConfirmTimer($exe,[int[]]@($clients.Keys),[string[]]@($games.Values))
    }
    if ($mode -eq 'pause') {
        if ($before.state -ne 'accelerated') {return 'target_not_confirmed'}
        return Issue 'pause' $before.title
    }
    if ($before.state -notin 'not_accelerated','unknown') {return $before.state}
    if ($games.Count -ne 1) {return 'ambiguous_game'}
    if ($timer.ElapsedMilliseconds -ge 22000) {return 'client_starting'}
    $path = 'gameDetail/' + @($games.Keys)[0]
    if ($mode -eq 'open') {return Issue 'open' $path}
    $result = Issue 'start' ($path + '&auto_speed=1')
    if ($result -notin 'accelerated','sent') {return $result}
    # Clear auto_speed even on timeout: leaving it set can restart billing after a pause.
    $reset = Issue 'open' $path
    if ($result -eq 'sent') {return 'unconfirmed'}
    if ($reset -ne 'detail_requested') {return 'reset_unconfirmed'}
    return 'accelerated'
}

try { $out = Run }
catch { $out = if ($mode -eq 'status') {'status_unavailable'} else {'unconfirmed'} }
finally { foreach ($file in $locks) {$file.Dispose()} }
exit (100 + [Array]::IndexOf(($env:AMADEUS_BOOST_RESULTS -split ','),$out))
