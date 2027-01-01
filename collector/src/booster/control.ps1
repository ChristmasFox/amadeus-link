# Fixed program embedded in the collector. Only mode and an unsigned app ID vary.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
$source = [Console]::In.ReadToEnd()
$mode = $env:AMADEUS_BOOST_MODE
$app = [uint32]$env:AMADEUS_BOOST_APP
$session = (Get-Process -Id $PID).SessionId
$locks = [Collections.Generic.List[IO.FileStream]]::new()
$diagnostics = @{}

function Verified($file, $hash) {
    $locks.Add([IO.File]::Open($file,'Open','Read','Read'))
    $sig = Get-AuthenticodeSignature -LiteralPath $file
    return ($sig.Status -eq 'Valid' -and
        $sig.SignerCertificate.GetNameInfo(0,0) -eq '雷神（武汉）网络技术有限公司' -and
        (Get-FileHash -LiteralPath $file).Hash -eq $hash)
}

function Clients {
    $live = @{}
    foreach ($p in [Diagnostics.Process]::GetProcessesByName('leigod')) {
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

# File dates are for rotation only. Session checks always use the record time.
function RecordTime($text) {
    $text = $text.Replace('/','-') -replace ',(?=\s)',''
    $date = 'yyyy-M-d'
    if ($text -match '^(\d{1,2})-(\d{1,2})-\d{4} ') {
        $dayFirst = [int]$Matches[1] -gt 12 -or
            ([int]$Matches[2] -le 12 -and [cultureinfo]::CurrentCulture.DateTimeFormat.ShortDatePattern -cmatch '^d')
        $date = if ($dayFirst) {'d-M-yyyy'} else {'M-d-yyyy'}
    }
    $value = [datetime]::MinValue
    $formats = [string[]]@("$date H:mm:ss.fff","$date h:mm:ss.fff tt","$date h:mm:ss tt.fff")
    $culture = [cultureinfo]::InvariantCulture
    if ([datetime]::TryParseExact($text,$formats,$culture,'AllowWhiteSpaces',[ref]$value)) {
        return $value.ToString('yyyy-MM-dd HH:mm:ss.fff',$culture)
    }
}

function SessionTime($key,$text,$born,$upper,$probe) {
    if (!$born.ContainsKey($key)) {$probe.reason='pid'; return}
    $stamp = RecordTime $text
    if (!$stamp) {$probe.reason='invalid'; return}
    if ($stamp -lt $born[$key]) {$probe.reason='before'; return}
    if ($stamp -gt $upper) {$probe.reason='future'; return}
    return $stamp
}

function ParseEvents($lines, $born, $games, $target, $probe=@{}, [datetime]$now=[datetime]::Now) {
    $state = 'unknown'
    $title = $stamp = $client = $game = $pauseClient = ''
    $timePause = $false
    $upper = $now.ToString('yyyy-MM-dd HH:mm:ss.fff',[cultureinfo]::InvariantCulture)
    foreach ($line in $lines) {
        if ($line -notmatch '^\[(\d+)\]\[([^\]]{1,48})\] \[\w+\] +(?:ipc handle ((?:stop|start)-acc) with (.*)|notify \[accelerating-status-change\] (.+))$') {continue}
        $op = $Matches[3]
        $argsJson = $Matches[4]
        $payload = $Matches[5]
        $key = $Matches[1]
        $time = SessionTime $Matches[1] $Matches[2] $born $upper $probe
        if (!$time -or $time -lt $stamp) {continue}
        $stamp = $time
        $state = 'needs_attention'
        $client = $key
        $game = ''
        $timePause = $false
        if (!$payload) {
            $pauseClient = ''
            if ($op -ceq 'stop-acc') {
                try {$stop = $argsJson | ConvertFrom-Json -ErrorAction Stop} catch {continue}
                if ($stop.reason -is [string] -and $stop.reason -ceq 'timePause') {$pauseClient = $key}
            }
            continue
        }
        $timePause = $pauseClient -ceq $key
        $pauseClient = ''
        try {$item = $payload | ConvertFrom-Json} catch {continue}
        $game = [string]$item.id
        if ($item.status -ceq 'normal') {$state='not_accelerated'; continue}
        $id = $game
        $name = $item.option.game_name
        if ($item.status -ceq 'running' -and $id -match '^[1-9][0-9]{0,9}$' -and
            [string]$item.option.game_id -ceq $id -and $name -is [string] -and $name -match '^[^\p{C}]{1,80}$') {
            if ($target -eq 0 -or $games[$id] -ceq $name) {
                $title = $name
                $state = 'accelerated'
            } else {$state = 'other_game'}
        }
    }
    return @{state=$state; title=$title; stamp=$stamp; client=$client; game=$game; timePause=$timePause}
}

# A stop acknowledgement alone does not prove billing was paused. Correlate
# the client's request by process, request id and game within the new tail.
function PauseRequest($lines,$index,$client,$stamp,$born,$reply) {
    if (($reply.id -isnot [int] -and $reply.id -isnot [long]) -or $reply.id -le 0) {return $false}
    for ($j=$index-1; $j -ge 0; $j--) {
        if ($lines[$j] -notmatch '^\[(\d+)\]\[([^\]]{1,48})\] \[\w+\] +\[socket\]: send message (.+)$') {continue}
        if ($Matches[1] -cne $client) {continue}
        $payload = $Matches[3]
        if (!(SessionTime $client $Matches[2] $born $stamp @{})) {return $false}
        try {$request = $payload | ConvertFrom-Json -ErrorAction Stop} catch {return $false}
        if ($request.method -notin 100006,100007) {continue}
        return ($request.method -eq 100007 -and ($request.id -is [int] -or $request.id -is [long]) -and
            $request.id -eq $reply.id -and $request.param._reason -is [string] -and
            $request.param._reason -ceq 'timePause' -and [string]$request.param.game_id -ceq [string]$reply.data.game_id)
    }
    return $false
}

# Protocol records only. Never export a log line or infer success from a clock button.
function RouteEvidence($lines, $born, $games, $target, [datetime]$now, $probe=@{}) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $format = "yyyy-MM-dd HH:mm:ss.fff"
    $cutoff = $now.AddSeconds(-12).ToString($format,$culture)
    $upper = $now.ToString($format,$culture)
    for ($i=$lines.Length-1; $i -ge 0; $i--) {
        if ($lines[$i] -notmatch '^\[(\d+)\]\[([^\]]{1,48})\] \[\w+\] +\[socket\]: receive (.+)$') {continue}
        $payload = $Matches[3]
        if ($payload -ceq "heartbeat") {continue}
        $client = $Matches[1]
        $stamp = SessionTime $Matches[1] $Matches[2] $born $upper $probe
        if (!$stamp) {
            if ($probe.reason -in 'future','invalid') {return}
            continue
        }
        try {$record = $payload | ConvertFrom-Json -ErrorAction Stop}
        catch {$probe.reason='invalid'; return}
        if ($record.method -notin 100006,100007,100008) {continue}
        $pending = @{state='needs_attention'; stamp=$stamp}
        if ($record.code -ne 200 -or $record.method -eq 100006) {
            if ($stamp -ge $cutoff) {return $pending}
            $probe.reason='expired'; return
        }
        if ($record.method -eq 100007) {
            $id = [string]$record.data.game_id
            if ($id -ne '-1' -and ($id -notmatch '^[1-9][0-9]*$' -or ($target -and !$games.ContainsKey($id)))) {return $pending}
            $paused = $mode -eq 'pause' -and (PauseRequest $lines $i $client $stamp $born $record)
            return @{state='not_accelerated'; stamp=$stamp; client=$client; game=$id; timePause=$paused}
        }
        if ($stamp -lt $cutoff) {$probe.reason='expired'; return}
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
        if ($id -notmatch '^[1-9][0-9]{0,9}$') {$probe.reason='invalid'; return}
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

# Search only the verified installation and LeiGod-specific data roots.
function LogRoots($base,$roaming,$local,$common) {
    $roots = [ordered]@{}
    $roots[[IO.Path]::Combine($base,'resources')] = 'resources'
    $roots[$base] = 'install'
    $locations = [ordered]@{roaming=$roaming; local=$local; common=$common}
    foreach ($scope in $locations.Keys) {
        $parent = $locations[$scope]
        if (!$parent) {continue}
        foreach ($name in 'leigod','LeiGod_Acc') {$roots[[IO.Path]::Combine($parent,$name)]=$scope}
    }
    if ($local -and $base -match '^[A-Za-z]:\\.+') {
        $mirror = [IO.Path]::Combine($local,'VirtualStore',$base.Substring(3))
        $roots[$mirror] = $roots[[IO.Path]::Combine($mirror,'resources')] = 'virtual'
    }
    return $roots
}

function PlainFolder($path) {
    if ([IO.Path]::DirectorySeparatorChar -eq '\' -and $path -notmatch '^[A-Za-z]:\\') {return $false}
    $dir = [IO.DirectoryInfo]::new($path)
    if (!$dir.Parent -or [IO.DriveInfo]::new($dir.Root.FullName).DriveType -ne 'Fixed') {return $false}
    $chain = [Collections.Generic.Stack[string]]::new()
    for ($d=$dir; $d.Parent; $d=$d.Parent) {$chain.Push($d.FullName)}
    foreach ($part in $chain) {
        $attr = [IO.File]::GetAttributes($part)
        if ($attr -band [IO.FileAttributes]::ReparsePoint) {return $false}
    }
    return $true
}

function LogFolders($probe) {
    foreach ($root in $logRoots.Keys) {
        $area = $logRoots[$root]
        try {
            if (!(PlainFolder $root)) {$probe.area=$area; $probe.reason='blocked'; continue}
            $dir = [IO.DirectoryInfo]::new($root)
            @{dir=$dir; area=$area}
            # One level, no recursive walk through Electron caches or other apps.
            foreach ($sub in ($dir.EnumerateDirectories('*log*') | Select-Object -First 16)) {
                $site = if ($area -eq 'resources' -and $sub.Name -eq 'llogs') {'default'} else {$area}
                if ($sub.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                    $probe.area=$site; $probe.reason='blocked'; continue
                }
                @{dir=$sub; area=$site}
            }
        } catch [IO.DirectoryNotFoundException] {} catch [IO.FileNotFoundException] {}
        catch {$probe.area=$area; $probe.reason='unreadable'}
    }
}

# A file may still be named for the day the client started. Locale can put
# the year at either end. Neither filename nor mtime proves acceleration.
function LogFiles($kind,$probe=@{}) {
    $files = foreach ($folder in LogFolders $probe) {
        try {
            $matchesInDir = foreach ($file in ($folder.dir.EnumerateFiles("$kind-*") | Select-Object -First 1024)) {
                if ($file.Name -notmatch "^$kind-(?:[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}|[0-9]{1,2}-[0-9]{1,2}-[0-9]{4})\.(?:log|txt)\z") {
                    $probe.area=$folder.area; $probe.reason='filename'; continue
                }
                if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                    $probe.area=$folder.area; $probe.reason='blocked'; continue
                }
                @{file=$file; area=$folder.area; modified=$file.LastWriteTimeUtc}
            }
            $matchesInDir | Sort-Object modified -Descending | Select-Object -First 2
        } catch {$probe.area=$folder.area; $probe.reason='unreadable'}
    }
    $files | Sort-Object modified -Descending | Select-Object -First 8
}

function Mark {
    $cursor = @{}
    foreach ($kind in 'main','socket','log') {
        foreach ($item in LogFiles $kind) {$cursor[$item.file.FullName] = $item.file.Length}
    }
    $cursor.since = [datetime]::Now
    return $cursor
}

function LogTail($file,$mark,$limit) {
    $stream = [IO.File]::Open($file.FullName,'Open','Read','ReadWrite,Delete')
    try {
        $offset = if ($mark) {[long]$mark[$file.FullName]} else {0L}
        $size = $stream.Length
        if ($offset -gt $size) {$offset = 0L}
        $stream.Position = [Math]::Max($offset,$size-$limit)
        $bytes = [IO.BinaryReader]::new($stream).ReadBytes([int]($size-$stream.Position))
        $text = [Text.Encoding]::UTF8.GetString($bytes)
        if ($mark) {$text = $text.Substring(0,$text.LastIndexOf([char]10)+1)}
        $text -split '\r?\n'
    } finally {$stream.Dispose()}
}

# One byte per source. Only these categories can reach a status receipt.
function LogCode($probe) {
    $areas = 'none','default','resources','install','roaming','local','common','virtual'
    $reasons = 'missing','filename','blocked','unreadable','empty','no_event','pid','before',
               'invalid','future','expired','needs_attention','accelerated','not_accelerated','other_game'
    $area = [Array]::IndexOf($areas,$probe.area)
    $reason = [Array]::IndexOf($reasons,$probe.reason)
    if ($area -lt 0 -or $reason -lt 0) {throw 'diagnostic'}
    return ($area -shl 4) -bor $reason -bor ([int][bool]$probe.yearLast -shl 7)
}

function Newer($result,$best) {
    return $result.stamp -and (!$best -or $result.stamp -gt $best.stamp -or
        ($result.stamp -eq $best.stamp -and $result.state -eq 'not_accelerated'))
}

function Evidence($kind,$mark,$born) {
    $probe = @{area='none'; reason='missing'}
    $best = $null
    $limit = if ($kind -eq 'main') {2000000} else {65536}
    foreach ($item in LogFiles $kind $probe) {
        $check = @{area=$item.area; yearLast=$item.file.Name -match '-[0-9]{4}\.'; reason='no_event'}
        try {
            $lines = @(LogTail $item.file $mark $limit)
            if (!$item.file.Length) {$check.reason='empty'}
        } catch [IO.FileNotFoundException] {continue}
        catch {
            if ($mode -ne 'status') {throw}
            $check.reason='unreadable'
            $lines=@()
        }
        if ($kind -eq 'main') {$result = ParseEvents $lines $born $games $app $check}
        else {$result = RouteEvidence $lines $born $games $app ([datetime]::Now) $check}
        if (Newer $result $best) {
            $best = $result
            $check.reason = $result.state
            $probe = $check
        } elseif (!$best -and !$probe.ContainsKey('yearLast')) {$probe = $check}
    }
    if ($mode -eq 'status') {$diagnostics[$kind] = LogCode $probe}
    return $best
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
    $state = Evidence 'main' $mark $born
    if (!$state) {$state=@{state='unknown'; stamp=''}}
    if ($mode -in 'pause','exit') {return $state}
    $route = Evidence 'socket' $mark $born
    if (Newer $route $state) {return $route}
    return $state
}

function Dispatched($path,$mark) {
    $born = SessionStarts $mark
    $jump = 'jump:path=' + [regex]::Escape($path) + '(?![a-zA-Z0-9_&/=])'
    foreach ($item in LogFiles 'log') {
        try {$lines = @(LogTail $item.file $mark 65536)}
        catch [IO.FileNotFoundException] {continue}
        $upper = [datetime]::Now.ToString('yyyy-MM-dd HH:mm:ss.fff',[cultureinfo]::InvariantCulture)
        foreach ($line in $lines) {
            if ($line -cmatch '^\[(\d+)\]\[([^\]]{1,48})\] \[\w+\] +\[deepLink\] dispatch notify-renderer:.*open-client-page' -and
                (SessionTime $Matches[1] $Matches[2] $born $upper @{}) -and $line -cmatch $jump) {return $true}
        }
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
function Issue($action,$value,$target) {
    $original = $clients
    $openingHome = $action -eq 'open' -and $value -ceq 'home'
    $mark = Mark
    $result = $worker::Run($exe,[int[]]@($clients.Keys),$action,$value)
    if ($action -eq 'pause') {
        if ($result -notin 'pause_sent','pause_verified') {return $result}
    } elseif ($result -ne 'sent') {return $result}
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
            if ($action -eq 'pause' -and $after.state -eq 'not_accelerated') {
                if ($after.client -cne $target.client -or $after.game -cne $target.game) {return 'unconfirmed'}
                if ($result -eq 'pause_verified') {return 'paused'}
                if ($after.timePause) {
                    $ack = Evidence 'socket' $mark (SessionStarts $mark)
                    if ($ack.timePause -and $ack.client -ceq $target.client -and $ack.game -ceq $target.game -and
                        $ack.stamp -ge $after.stamp) {return 'paused'}
                }
            }
        }
        Start-Sleep -Milliseconds 350
    } while ($timer.ElapsedMilliseconds -lt 28000)
    if ($openingHome) {return 'client_starting'}
    if ($action -eq 'start') {return 'sent'}
    return 'unconfirmed'
}

# Exiting never toggles billing. Re-read the clock in the client even if a
# previous, separately authorized pause returned a successful receipt.
function ExitClient {
    $result = $worker::Run($exe,[int[]]@($clients.Keys),'exit','')
    if ($result -ne 'close_sent') {return $result}
    $absent = 0
    do {
        Start-Sleep -Milliseconds 350
        $remaining = Clients
        if (!$remaining.Count) {
            if (++$absent -ge 2) {return 'booster_exited'}
        } else {
            $absent = 0
            foreach ($id in $remaining.Keys) {
                if ($remaining[$id] -ne $clients[$id]) {return 'unconfirmed'}
            }
        }
    } while ($timer.ElapsedMilliseconds -lt 12000)
    return 'paused_exit_unconfirmed'
}

function Run {
    if ($mode -notin 'open','start','pause','exit','status' -or ($mode -eq 'start' -and !$app)) {return 'declined'}
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $exe = $env:AMADEUS_BOOST_EXE
    $base = [IO.Path]::GetDirectoryName($exe)
    if (!(Verified $exe 'E1F34E1D7587E7A00DFDD67747EB3ACE8F9CDDBB952966B497FD71B1162C0D8A')) {return 'unsupported'}
    $worker = LoadWindow
    $clients = Clients
    $profileDir = [IO.Path]::Combine($env:APPDATA,'leigod')
    $logRoots = LogRoots $base $env:APPDATA $env:LOCALAPPDATA $env:ProgramData
    if (!$clients.Count) {
        if ($mode -in 'status','pause','exit') {return 'client_not_running'}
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
    if ($mode -in 'pause','exit') {
        if ($before.state -in 'other_game','needs_attention') {return $before.state}
        if ($before.state -eq 'accelerated') {
            if ($mode -eq 'exit') {return 'pause_required'}
            return Issue 'pause' $before.title $before
        }
        if ($mode -eq 'exit') {return ExitClient}
        return $worker::Run($exe,[int[]]@($clients.Keys),'check_paused','')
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

function ExitCode($result) {
    $index = [Array]::IndexOf(($env:AMADEUS_BOOST_RESULTS -split ','),$result)
    if ($index -lt 0) {return 1}
    $code = 100 + $index
    if ($mode -eq 'status' -and $diagnostics.Count -eq 2) {
        return 0x4c000000 -bor ($diagnostics.socket -shl 16) -bor ($diagnostics.main -shl 8) -bor $code
    }
    return $code
}

try { $out = Run }
catch { $out = if ($mode -eq 'status') {'status_unavailable'} else {'unconfirmed'} }
finally { foreach ($file in $locks) {$file.Dispose()} }
exit (ExitCode $out)
