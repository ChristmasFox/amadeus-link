# No Windows process or desktop interaction. Run with pwsh -NoProfile -File test.ps1.
$ErrorActionPreference='Stop'
$err=$null
$ast=[System.Management.Automation.Language.Parser]::ParseInput(
    [IO.File]::ReadAllText([IO.Path]::Combine($PSScriptRoot,'control.ps1')),[ref]$null,[ref]$err)
if ($err) {throw $err[0]}
foreach ($fn in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst]},$false)) {
    . ([scriptblock]::Create($fn.Extent.Text))
}

# Exercise the real Windows PowerShell loader without touching the desktop.
if ($PSVersionTable.PSEdition -eq 'Desktop') {
    $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Window.cs'))
    $worker = LoadWindow
    $flags = [Reflection.BindingFlags]'NonPublic,Static'
    $time = $worker.GetMethod('ElapsedSeconds',$flags)
    $advance = $worker.GetMethod('Advanced',$flags)
    $colon = [char]0xff1a
    if ($time.Invoke($null,@("00 $colon 28 $colon 02")) -ne 1682) {throw 'ocr timer'}
    foreach ($bad in @('00:60:20','00:00:60','00:1O:11','12:30','999:40:30')) {
        if ($time.Invoke($null,@($bad)) -ne -1) {throw 'invalid timer'}
    }
    if (!$advance.Invoke($null,@(59,61,1.7))) {throw 'minute rollover'}
    foreach ($bad in @(57,59,66)) {
        if ($advance.Invoke($null,@(59,$bad,1.7))) {throw 'not a live game timer'}
    }
    $image = [Drawing.Bitmap]::new(1500,938)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
        $clock = $worker.GetMethod('GameClockBox',$flags)
        $graphics.Clear([Drawing.Color]::Navy)
        $graphics.FillRectangle([Drawing.Brushes]::Red,1050,12,110,38)
        if (!$clock.Invoke($null,@($image)).IsEmpty) {throw 'account clock'}
        $graphics.FillRectangle([Drawing.Brushes]::Red,320,480,245,58)
        if (!$clock.Invoke($null,@($image)).Contains(445,512)) {throw 'game clock'}
    } finally {$graphics.Dispose(); $image.Dispose()}
}

# Synthetic desktop. No client, process start, network, or foreground window.
class TestClient {
    static [string] Run([string]$file, [int[]]$ids, [string]$op, [string]$value, [uint32]$app) {
        return (FakeSend $op $value)
    }
}
function FakeSend($op,$value) {
    $script:calls += "$op/$value"
    if ($script:rejectReset -and $op -eq 'open') {return 'locked'}
    $script:online = $true
    $stamp = [datetime]::Now.ToString('yyyy-MM-dd HH:mm:ss.fff')
    $header = "[15][$stamp] [info] "
    if ($op -eq 'check_paused') {
        if ($script:clockPaused) {return 'already_paused'}
        return 'pause_required'
    }
    if ($op -eq 'exit') {
        if (!$script:clockPaused) {return 'pause_required'}
        if (!$script:tray) {$script:online = $false}
        return 'close_sent'
    }
    if ($op -eq 'pause') {
        if ($script:native) {
            $mainEvents = @(
                'ipc handle pause-user-time with [{}]'
                'ipc handle stop-acc with [{"reason":"timePause"}]'
                'notify [accelerating-status-change] {"status":"normal","id":"7"}'
            )
            $wire = @(
                '[socket]: send message {"method":100007,"param":{"game_id":7,"_reason":"timePause"},"id":42}'
                '[socket]: receive {"method":100007,"code":200,"id":42,"data":{"game_id":7}}'
            )
            switch ($script:native) {
                'manual' {$mainEvents[1]=$mainEvents[1].Replace('timePause','stop')}
                'other' {$mainEvents[2]=$mainEvents[2].Replace('"7"','"8"')}
                'restart' {$mainEvents+='ipc handle start-acc with []'}
                'wrongId' {$wire[1]=$wire[1].Replace('42','43')}
                'invalidId' {$wire[0]=$wire[0].Replace('42','"42"')}
                'mismatchedTarget' {$wire[0]=$wire[0].Replace('":7','":8')}
                'wrongGame' {$wire[1]=$wire[1].Replace('":7','":8')}
                'failed' {$wire[1]=$wire[1].Replace('200','500')}
                'wrongReason' {$wire[0]=$wire[0].Replace('timePause','stop')}
                'newRoute' {$wire+='[socket]: receive {"method":100006,"code":200}'}
                'noRequest' {$wire=@($wire[1])}
                'noAck' {$wire=@($wire[0])}
                'noDispatch' {return 'unconfirmed'}
            }
            foreach ($row in $mainEvents) {[IO.File]::AppendAllText($path,$header+$row+[char]10)}
            if ($script:native -eq 'wrongPid') {$header=$header.Replace('[15]','[16]')}
            foreach ($row in $wire) {[IO.File]::AppendAllText($socket,$header+$row+[char]10)}
            return 'pause_sent'
        }
        [IO.File]::AppendAllText($path,$header+"notify [accelerating-status-change] {""status"":""normal"",""id"":""7""}"+[char]10)
        return 'pause_verified'
    }
    [IO.File]::AppendAllText($navigation,$header+"[deepLink] dispatch notify-renderer: open-client-page jump:path=$value"+[char]10)
    if ($value -ceq 'gameDetail/7&auto_speed=1' -and $script:ackRoute) {
        [IO.File]::AppendAllText($socket,$success.Replace('2020-10-30 10:01:00.000',$stamp)+[char]10)
    }
    return 'sent'
}

$temp = [IO.Path]::GetTempPath()
if ($IsMacOS -and $temp.StartsWith('/var/')) {$temp = '/private'+$temp}
$root = [IO.Path]::Combine($temp,[guid]::NewGuid().ToString())
[void][IO.Directory]::CreateDirectory($root)
try {
    $base = [IO.Path]::Combine($root,'Test Apps','LeiGod_Acc')
    $diagnostics = @{}
    $env:APPDATA = $root
    $env:LOCALAPPDATA = Join-Path $root 'local'
    $env:ProgramData = Join-Path $root 'common'
    # A region-specific catalog with the same Steam app on two shards and a hidden event.
    $static = [IO.Path]::Combine($base,'resources','static')
    $metrics = [IO.Path]::Combine($root,'leigod','startup-metrics')
    [void][IO.Directory]::CreateDirectory($static)
    [void][IO.Directory]::CreateDirectory($metrics)
    $regionFile = Join-Path $metrics 'sample.json'
    $entries = foreach ($entry in @(@('7','1','1'),@('9','0','1'),@('10','1','0'),@('7&auto_speed=1','1','1'))) {
        @{id=$entry[0];title='Example';area=@(@{include_region_codes=','+$entry[1]+','})
          is_show_v11=$entry[2];client_launch_config_v11=@{Steam='steam://rungameid/578080'}}
    }
    $entries += @{id='8';title='Wrong';client_launch_config_v11=@{Steam='steam://rungameid/5780800'}}
    $file=[IO.File]::Create([IO.Path]::Combine($static,('b'*32)))
    $gzip=[IO.Compression.GZipStream]::new($file,[IO.Compression.CompressionMode]::Compress)
    $data=[Text.Encoding]::UTF8.GetBytes((@{game_list=$entries} | ConvertTo-Json -Depth 6))
    $gzip.Write($data,0,$data.Length)
    $gzip.Dispose()
    if ((Catalog $static 578080).Count -ne 2) {throw 'hidden or invalid id'}
    if ((Catalog $static 578080 '0').Keys -join ',' -ne '9') {throw 'region zero'}
    [IO.File]::WriteAllText($regionFile,'{"events":[{"name":"renderer.game_list_init.start","detail":{"regionCode":"1"}}]}')
    $games=Catalog $static 578080 (ClientRegion $metrics)
    if ($games.Count -ne 1 -or $games['7'] -cne 'Example') {throw 'catalog or region'}
    $born=@{'15'='2020-10-30 10:00:00.000'}
    $event='[15][2020-10-30 10:01:00.000] [info] notify [accelerating-status-change] '
    $running=$event+'{"id":"7","status":"running","option":{"game_id":7,"game_name":"Example"}}'
    $stop=$event+'{"status":"normal"}'
    if ((ParseEvents @($running) $born $games 578080).state -ne 'accelerated'){throw 'run'}
    if ((ParseEvents @($running) $born @{} 123).state -ne 'other_game'){throw 'other'}
    if ((ParseEvents @($running,$stop) $born $games 578080).state -ne 'not_accelerated'){throw 'stop'}
    if ((ParseEvents @($running) @{} $games 578080).state -ne 'unknown'){throw 'process'}
    if ((ParseEvents @($running.Replace('10:01','09:00')) $born $games 578080).state -ne 'unknown'){throw 'stale'}
    if ((ParseEvents @($running,($event+'invalid')) $born $games 578080).state -ne 'needs_attention'){throw 'invalid'}
    if ((ParseEvents @($running) $born @{} 0).title -ne 'Example'){throw 'active'}
    $app = 578080
    $clients = @{'15'=[datetime]'2020-10-30 10:00:00'}
    $dir = [IO.Path]::Combine($base,'resources','llogs')
    $logRoots = LogRoots $base $env:APPDATA $env:LOCALAPPDATA $env:ProgramData
    [void][IO.Directory]::CreateDirectory($dir)
    $path = [IO.Path]::Combine($dir,('main-'+(Get-Date -Format 'yyyy-MM-dd')+'.log'))
    [IO.File]::WriteAllText($path,$running)
    if ((Current).state -ne 'accelerated'){throw 'log'}
    $now = [datetime]'2020-10-30 10:01:05'
    $prefix = '[15][2020-10-30 10:01:00.000] [info]  [socket]: receive '
    $route = $prefix+'{"method":100008,"notify":7,"code":200,"data":{"game_id":7,"line_delay":20,"timestamp":"1798718291"}}'
    $success = $prefix+'{"method":100008,"notify":1,"code":200,"data":{"game_id":7,"acc_result":0,"accinfo_code":0}}'
    $stopped = $prefix+'{"method":100007,"notify":0,"code":200,"data":{"game_id":7}}'
    $beat = $prefix+'heartbeat'
    if ((RouteEvidence @($route,$beat) $born $games 578080 $now).state -ne 'accelerated') {throw 'route'}
    if ((RouteEvidence @($success) $born $games 578080 $now).state -ne 'accelerated') {throw 'result'}
    if ((RouteEvidence @($route) $born @{} 123 $now).state -ne 'other_game') {throw 'wrong target'}
    if ((RouteEvidence @($route,$stopped) $born $games 578080 $now).state -ne 'not_accelerated') {throw 'stopped'}
    if ((RouteEvidence @($route,$stopped) $born $games 578080 $now.AddMinutes(2)).state -ne 'not_accelerated') {throw 'stale success after stop'}
    if ((RouteEvidence @($success,($success.Replace('"notify":1','"notify":5'))) $born $games 578080 $now).state -ne 'accelerated') {throw 'progress hides success'}
    if (RouteEvidence @($route) $born $games 578080 $now.AddSeconds(8)) {throw 'expired'}
    if (RouteEvidence @($route) $born $games 578080 $now.AddSeconds(-6)) {throw 'future'}
    if (RouteEvidence @($route) @{} $games 578080 $now) {throw 'wrong pid'}
    if (RouteEvidence @($route) @{'15'='2020-10-30 10:01:01.000'} $games 578080 $now) {throw 'reused pid'}
    if (RouteEvidence @($route,($prefix+'{')) $born $games 578080 $now) {throw 'partial'}
    if (RouteEvidence @($beat) $born $games 578080 $now) {throw 'heartbeat'}
    if ((RouteEvidence @($success.Replace('"acc_result":0','"acc_result":2')) $born $games 578080 $now).state -ne 'needs_attention') {throw 'failed'}
    if ((RouteEvidence @($success.Replace(',"accinfo_code":0','')) $born $games 578080 $now).state -ne 'needs_attention') {throw 'missing code'}
    foreach ($localStamp in '10-30-2020 10:01:00.000','30-10-2020 10:01:00.000',
             '10/30/2020, 10:01:00.000 AM','10/30/2020 10:01:00 AM.000') {
        $localEvent = $running.Replace('2020-10-30 10:01:00.000',$localStamp)
        $localRoute = $route.Replace('2020-10-30 10:01:00.000',$localStamp)
        if ((ParseEvents @($localEvent) $born $games 578080 @{} $now).state -ne 'accelerated') {throw 'localized main event'}
        if ((RouteEvidence @($localRoute) $born $games 578080 $now).state -ne 'accelerated') {throw 'localized route'}
        if (RouteEvidence @($localRoute) $born $games 578080 $now.AddSeconds(8)) {throw 'localized stale route'}
        if ((ParseEvents @($localEvent) $born $games 578080 @{} $now.AddSeconds(-6)).state -ne 'unknown') {throw 'future main event'}
    }
    if ((RecordTime '12/31/2026, 11:47:10.250 PM') -ne '2026-12-31 23:47:10.250') {throw 'US clock'}
    if (RecordTime '2-29-2026 25:90:01.000') {throw 'invalid date'}
    $mode = 'status'
    $today = [datetime]::Now.ToString('yyyy-MM-dd',[Globalization.CultureInfo]::InvariantCulture)
    $stamp = [datetime]::Now.AddSeconds(-1).ToString('yyyy-MM-dd HH:mm:ss.fff',[Globalization.CultureInfo]::InvariantCulture)
    $clients['15'] = [datetime]::Now.AddMinutes(-2)
    $socket = [IO.Path]::Combine($dir,"socket-$today.log")
    [IO.File]::WriteAllText($socket,$route.Replace('2020-10-30 10:01:00.000',$stamp))
    [IO.File]::Delete($path)
    if ((Current).state -ne 'accelerated') {throw 'missing main log'}
    $mode = 'pause'
    if ((Current).state -ne 'unknown') {throw 'pause requires title'}
    $mode = 'start'
    [IO.File]::WriteAllText($path,$stop.Replace('2020-10-30 10:01:00.000',$stamp))
    if ((Current).state -ne 'not_accelerated') {throw 'explicit stop wins'}

    $navigation = Join-Path $dir "log-$today.log"
    [IO.File]::WriteAllText($navigation,"[15][$stamp] [info] [deepLink] dispatch notify-renderer: open-client-page jump:path=home"+[char]10)
    $mark = Mark
    if ((Dispatched 'home' $mark) -or (Current $mark).state -ne 'unknown') {throw 'stale logs'}
    $mark.since = [datetime]::Now.AddSeconds(-5)
    $piece = "[15][$stamp] [info] [deepLink] dispatch notify-renderer: open-client-page jump:path="
    [IO.File]::AppendAllText($navigation,$piece+'gameDetail/7&auto_speed=1'+[char]10)
    if (Dispatched 'gameDetail/7' $mark) {throw 'start mistaken for reset'}
    [IO.File]::AppendAllText($navigation,($piece+'gameDetail/70'+[char]10+$piece+'gameDetail/7'))
    if (Dispatched 'gameDetail/7' $mark) {throw 'partial or longer path'}
    [IO.File]::AppendAllText($navigation,[string][char]10)
    if (!(Dispatched 'gameDetail/7' $mark)) {throw 'fresh dispatch'}
    $rotated = Join-Path $dir 'socket-2026-2-1.log'
    $zero = $route.Replace('2020-10-30 10:01:00.000',$stamp).Replace('"line_delay":20,"timestamp":"1798718291"','"delay":0')
    [IO.File]::WriteAllText($rotated,$zero+[char]10)
    if ((Current $mark).state -ne 'accelerated') {throw 'rotated file or zero delay'}
    [IO.File]::Delete($rotated)
    [IO.File]::Delete($socket)
    [IO.File]::Delete($path)
    [IO.File]::Delete($navigation)

    # Dated US filenames can coexist with ISO records and rotated files.
    $mode='status'
    $env:AMADEUS_BOOST_RESULTS='client_not_running,client_starting,client_running,accelerated'
    $usMain = Join-Path $dir 'main-12-31-2026.log'
    $usSocket = Join-Path $dir 'socket-12-31-2026.txt'
    $usJump = Join-Path $dir 'log-12-31-2026.log'
    $old = '2020-10-30 10:01:00.000'
    [IO.File]::WriteAllText($usMain,$running.Replace($old,$stamp))
    [IO.File]::WriteAllText($usSocket,$route.Replace($old,$stamp))
    if ((Current).state -ne 'accelerated' -or (ExitCode 'accelerated') -ne 0x4c9c9c67) {throw 'US logs and receipt'}
    [IO.File]::WriteAllText($usSocket,$stopped.Replace($old,$stamp))
    if ((Current).state -ne 'not_accelerated') {throw 'same-time stop wins across sources'}
    [IO.File]::WriteAllText($usSocket,$route.Replace($old,$stamp))
    $mode='start'
    if ((ExitCode 'accelerated') -ne 103) {throw 'write result must stay plain'}
    $mark = Mark
    $mark.since = [datetime]::Now.AddSeconds(-10)
    [IO.File]::WriteAllText($usJump,$piece+'home'+[char]10)
    if (!(Dispatched 'home' $mark)) {throw 'US navigation'}
    [IO.File]::Delete($usJump)
    $mode='status'
    $alt=[IO.Path]::Combine($env:LOCALAPPDATA,'leigod','client-logs')
    [void][IO.Directory]::CreateDirectory($alt)
    $other=Join-Path $alt 'socket-1-2-2027.log'
    $recent=[datetime]::Now.ToString('yyyy-MM-dd HH:mm:ss.fff',[cultureinfo]::InvariantCulture)
    [IO.File]::WriteAllText($other,$stopped.Replace($old,$recent))
    [IO.File]::SetLastWriteTime($other,[datetime]::Now.AddHours(-1))
    if ((Current).state -ne 'not_accelerated' -or $diagnostics.socket -ne 0xdd) {throw 'new stop outranks file mtime'}
    [IO.File]::Delete($usMain)
    [IO.File]::Delete($usSocket)
    [IO.File]::WriteAllText($other,$route.Replace($old,$recent))
    if ((Current).state -ne 'accelerated' -or $diagnostics.socket -ne 0xdc -or $diagnostics.main) {throw 'local route only'}
    [IO.File]::WriteAllText($other,$route.Replace('[15]','[16]').Replace($old,$recent))
    if ((Current).state -ne 'unknown' -or $diagnostics.socket -ne 0xd6) {throw 'non-session diagnostic'}
    [IO.File]::WriteAllText($other,$route.Replace($old,'invalid'))
    if ((Current).state -ne 'unknown' -or $diagnostics.socket -ne 0xd8) {throw 'invalid time diagnostic'}
    [IO.File]::WriteAllText($other,$route.Replace($old,[datetime]::Now.AddSeconds(-25).ToString('yyyy-MM-dd HH:mm:ss.fff')))
    if ((Current).state -ne 'unknown' -or $diagnostics.socket -ne 0xda) {throw 'expired diagnostic'}
    [IO.File]::WriteAllText($other,$route.Replace($old,[datetime]::Now.AddHours(-1).ToString('yyyy-MM-dd HH:mm:ss.fff')))
    if ((Current).state -ne 'unknown' -or $diagnostics.socket -ne 0xd7) {throw 'before session diagnostic'}
    [IO.File]::Delete($other)
    $unexpected=Join-Path $alt 'socket-private.log'
    [IO.File]::WriteAllText($unexpected,$route.Replace($old,$recent))
    if ((Current).state -ne 'unknown' -or $diagnostics.socket -ne 0x51) {throw 'non-date filename'}
    [IO.File]::Delete($unexpected)
    if ((Current).state -ne 'unknown' -or $diagnostics.main -or $diagnostics.socket) {throw 'missing logs'}
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        $virtual = [IO.Path]::Combine($env:LOCALAPPDATA,'VirtualStore',$base.Substring(3),'resources\llogs')
        [void][IO.Directory]::CreateDirectory($virtual)
        $vfile=Join-Path $virtual 'main-12-31-2026.log'
        [IO.File]::WriteAllText($vfile,$running.Replace($old,$stamp))
        $lock = [IO.File]::Open($vfile,'Open','Read','None')
        try {
            if ((Current).state -ne 'unknown' -or $diagnostics.main -ne 0xf3) {throw 'unreadable file'}
        } finally {$lock.Dispose()}
        if ((Current).state -ne 'accelerated' -or $diagnostics.main -ne 0xfc) {throw 'virtual store'}
        [IO.File]::Delete($vfile)
    }
    if ($IsMacOS -or $IsLinux) {
        $outside=Join-Path $root 'outside'
        [void][IO.Directory]::CreateDirectory($outside)
        [IO.File]::WriteAllText((Join-Path $outside 'main-12-31-2026.log'),$running.Replace($old,$stamp))
        $link=Join-Path $base 'logs'
        [void][IO.Directory]::CreateSymbolicLink($link,$outside)
        if ((Current).state -ne 'unknown' -or $diagnostics.main -ne 0x32) {throw 'directory redirect'}
        [IO.Directory]::Delete($link)
        [void][IO.File]::CreateSymbolicLink($usMain,(Join-Path $outside 'main-12-31-2026.log'))
        if ((Current).state -ne 'unknown' -or $diagnostics.main -ne 0x12) {throw 'file redirect'}
        [IO.File]::Delete($usMain)
    }
    $mode='start'
    function LoadWindow {return [TestClient]}
    function Verified {return $true}
    function Clients {if ($script:online) {return $client.Clone()}; return @{}}
    function Get-Process {}
    function Start-Sleep($Milliseconds) {
        if ($Milliseconds -ne 350) {return}
        if ($script:ackRoute) {throw 'unexpected poll'}
        Set-Variable -Scope 1 -Name timer -Value @{ElapsedMilliseconds=29000}
    }
    $client = $clients
    $env:AMADEUS_BOOST_EXE = Join-Path $base 'leigod.exe'
    $script:calls = @()
    $script:online = $false
    $script:ackRoute = $true
    if ((Run) -ne 'accelerated' -or ($calls -join ',') -cne 'open/home,start/gameDetail/7&auto_speed=1,open/gameDetail/7') {throw 'cold start'}
    $script:calls = @()
    if ((Run) -ne 'accelerated' -or $calls.Count) {throw 'duplicate start'}
    [IO.File]::Delete($socket)
    $script:rejectReset = $true
    if ((Run) -ne 'reset_unconfirmed' -or ($calls -join ',') -cne 'start/gameDetail/7&auto_speed=1,open/gameDetail/7') {throw 'reset failure'}
    $script:rejectReset = $false
    $script:calls = @()
    [IO.File]::WriteAllText($socket,$zero.Replace('"game_id":7','"game_id":8')+[char]10)
    if ((Run) -ne 'other_game' -or $calls.Count) {throw 'switched game'}
    [IO.File]::Delete($socket)
    $mode = 'open'
    if ((Run) -ne 'detail_requested' -or ($calls -join ',') -cne 'open/gameDetail/7') {throw 'open only'}
    $mode = 'start'
    $script:calls = @()
    $script:ackRoute = $false
    if ((Run) -ne 'unconfirmed' -or ($calls -join ',') -cne 'start/gameDetail/7&auto_speed=1,open/gameDetail/7') {throw 'dispatch alone or retry'}
    $script:calls = @()
    [IO.File]::Delete($regionFile)
    if ((Run) -ne 'ambiguous_game' -or $calls.Count) {throw 'guessed region'}
    $mode = 'pause'
    if ((Run) -ne 'pause_required' -or ($calls -join ',') -cne 'check_paused/') {throw 'blind pause'}
    $script:calls = @()
    [IO.File]::WriteAllText($path,$running.Replace('2020-10-30 10:01:00.000',$stamp)+[char]10)
    $mode = 'exit'
    if ((Run) -ne 'pause_required' -or $calls.Count) {throw 'exit while active'}
    $mode = 'pause'
    foreach ($case in 'ok','manual','other','restart','wrongId','invalidId','mismatchedTarget','wrongGame','failed','wrongReason','wrongPid','noRequest','noAck','newRoute','noDispatch') {
        $script:native = $case
        $script:calls = @()
        [IO.File]::WriteAllText($path,$running.Replace($old,$stamp)+[char]10)
        $expected = if ($case -eq 'ok') {'paused'} else {'unconfirmed'}
        $result = Run
        if ($result -ne $expected -or ($calls -join ',') -cne 'pause/Example') {throw "native pause $case returned $result"}
    }
    $script:native = $null
    $script:calls = @()
    [IO.File]::Delete($socket)
    [IO.File]::WriteAllText($path,$running.Replace($old,$stamp)+[char]10)
    if ((Run) -ne 'paused' -or ($calls -join ',') -cne 'pause/Example') {throw 'verified pause'}
    $script:calls = @()
    $app = 0
    $mode = 'exit'
    if ((Run) -ne 'pause_required' -or ($calls -join ',') -cne 'exit/') {throw 'trusted an old pause'}
    $script:clockPaused = $true
    $mode = 'pause'
    if ((Run) -ne 'already_paused') {throw 'toggled a paused clock'}
    $mode = 'exit'
    $script:tray = $true
    if ((Run) -ne 'paused_exit_unconfirmed') {throw 'tray counted as exit'}
    function Start-Sleep($Milliseconds) {}
    $script:tray = $false
    if ((Run) -ne 'booster_exited') {throw 'missed exit'}
    if ((Run) -ne 'client_not_running' -or ($calls -join ',') -cne 'exit/,check_paused/,exit/,exit/') {throw 'exit relaunched client'}
} finally {[IO.Directory]::Delete($root,$true)}
