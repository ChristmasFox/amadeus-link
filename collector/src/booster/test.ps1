# No Windows process or desktop interaction. Run with pwsh -NoProfile -File test.ps1.
$ErrorActionPreference='Stop'
$err=$null
$ast=[System.Management.Automation.Language.Parser]::ParseInput(
    [IO.File]::ReadAllText([IO.Path]::Combine($PSScriptRoot,'control.ps1')),[ref]$null,[ref]$err)
if ($err) {throw $err[0]}
foreach ($fn in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst]},$false)) {
    if ($fn.Name -in 'Catalog','ParseEvents','Current','LogTail','RouteEvidence') {. ([scriptblock]::Create($fn.Extent.Text))}
}
$root = [IO.Path]::Combine([IO.Path]::GetTempPath(),[guid]::NewGuid().ToString())
[void][IO.Directory]::CreateDirectory($root)
try {
    $sample = '{"game_list":[{"id":7,"title":"Example","client_launch_config_v11":{"Steam":"steam://rungameid/578080"}},{"id":8,"title":"Wrong","client_launch_config_v11":{"Steam":"steam://rungameid/5780800"}}]}'
    $file=[IO.File]::Create([IO.Path]::Combine($root,('a'*32)))
    $gzip=[IO.Compression.GZipStream]::new($file,[IO.Compression.CompressionMode]::Compress)
    $data=[Text.Encoding]::UTF8.GetBytes($sample)
    $gzip.Write($data,0,$data.Length)
    $gzip.Dispose()
    $games=Catalog $root 578080
    if ($games.Count -ne 1 -or $games['7'] -notcontains 'Example'){throw 'catalog'}
    $born=@{'15'='2026-10-30 10:00:00.000'}
    $event='[15][2026-10-30 10:01:00.000] [info] notify [accelerating-status-change] '
    $running=$event+'{"id":"7","status":"running","option":{"game_id":7,"game_name":"Example"}}'
    $stop=$event+'{"status":"normal"}'
    if ((ParseEvents @($running) $born $games 578080).state -ne 'accelerated'){throw 'run'}
    if ((ParseEvents @($running) $born @{} 123).state -ne 'other_game'){throw 'other'}
    if ((ParseEvents @($running,$stop) $born $games 578080).state -ne 'not_accelerated'){throw 'stop'}
    if ((ParseEvents @($running) @{} $games 578080).state -ne 'unknown'){throw 'process'}
    if ((ParseEvents @($running.Replace('10:01','09:00')) $born $games 578080).state -ne 'unknown'){throw 'stale'}
    if ((ParseEvents @($running,($event+'invalid')) $born $games 578080).state -ne 'needs_attention'){throw 'invalid'}
    if ((ParseEvents @($running) $born @{} 0).title -ne 'Example'){throw 'active'}
    $base = $root
    $app = 578080
    $clients = @([pscustomobject]@{Id=15;StartTime=[datetime]'2026-10-30 10:00:00'})
    $dir = [IO.Path]::Combine($root,'resources','llogs')
    [void][IO.Directory]::CreateDirectory($dir)
    $path = [IO.Path]::Combine($dir,('main-'+(Get-Date -Format 'yyyy-MM-dd')+'.log'))
    [IO.File]::WriteAllText($path,$running)
    if ((Current).state -ne 'accelerated'){throw 'log'}
    $now = [datetime]'2026-10-30 10:01:05'
    $prefix = '[15][2026-10-30 10:01:00.000] [info]  [socket]: receive '
    $route = $prefix+'{"method":100008,"notify":7,"code":200,"data":{"game_id":7,"line_delay":20,"timestamp":"1798718291"}}'
    $success = $prefix+'{"method":100008,"notify":1,"code":200,"data":{"game_id":7,"acc_result":0,"accinfo_code":0}}'
    $stopped = $prefix+'{"method":100007,"notify":0,"code":200,"data":{"game_id":7}}'
    $beat = $prefix+'heartbeat'
    if ((RouteEvidence @($route,$beat) $born $games 578080 $now).state -ne 'accelerated') {throw 'route'}
    if ((RouteEvidence @($success) $born $games 578080 $now).state -ne 'accelerated') {throw 'result'}
    if ((RouteEvidence @($route) $born @{} 123 $now).state -ne 'other_game') {throw 'wrong target'}
    if (RouteEvidence @($route,$stopped) $born $games 578080 $now) {throw 'stopped'}
    if (RouteEvidence @($route) $born $games 578080 $now.AddSeconds(8)) {throw 'expired'}
    if (RouteEvidence @($route) $born $games 578080 $now.AddSeconds(-6)) {throw 'future'}
    if (RouteEvidence @($route) @{} $games 578080 $now) {throw 'wrong pid'}
    if (RouteEvidence @($route) @{'15'='2026-10-30 10:01:01.000'} $games 578080 $now) {throw 'reused pid'}
    if (RouteEvidence @($route,($prefix+'{')) $born $games 578080 $now) {throw 'partial'}
    if (RouteEvidence @($beat) $born $games 578080 $now) {throw 'heartbeat'}
    if (RouteEvidence @($success.Replace('"acc_result":0','"acc_result":2')) $born $games 578080 $now) {throw 'failed'}
    if (RouteEvidence @($success.Replace(',"accinfo_code":0','')) $born $games 578080 $now) {throw 'missing code'}
    $mode = 'status'
    $today = [datetime]::Now.ToString('yyyy-MM-dd',[Globalization.CultureInfo]::InvariantCulture)
    $stamp = [datetime]::Now.AddSeconds(-1).ToString('yyyy-MM-dd HH:mm:ss.fff',[Globalization.CultureInfo]::InvariantCulture)
    $clients[0].StartTime = [datetime]::Now.AddMinutes(-2)
    $socket = [IO.Path]::Combine($dir,"socket-$today.log")
    [IO.File]::WriteAllText($socket,$route.Replace('2026-10-30 10:01:00.000',$stamp))
    [IO.File]::Delete($path)
    if ((Current).state -ne 'accelerated') {throw 'missing main log'}
    $mode = 'pause'
    if ((Current).state -ne 'unknown') {throw 'pause requires title'}
    $mode = 'start'
    [IO.File]::WriteAllText($path,$stop.Replace('2026-10-30 10:01:00.000',$stamp))
    if ((Current).state -ne 'not_accelerated') {throw 'explicit stop wins'}
} finally {[IO.Directory]::Delete($root,$true)}

# Exercise the real Windows PowerShell loader without touching the desktop.
if ($PSVersionTable.PSEdition -eq 'Desktop') {
    foreach ($fn in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst]},$false)) {
        if ($fn.Name -eq 'LoadWindow') {. ([scriptblock]::Create($fn.Extent.Text))}
    }
    $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Window.cs'))
    LoadWindow
    $flags = [Reflection.BindingFlags]'NonPublic,Static'
    $time = [CollectorLeiGod].GetMethod('ElapsedSeconds',$flags)
    $advance = [CollectorLeiGod].GetMethod('Advanced',$flags)
    $colon = [char]0xff1a
    if ($time.Invoke($null,@("00 $colon 28 $colon 02")) -ne 1682) {throw 'ocr timer'}
    foreach ($bad in @('00:60:20','00:00:60','00:1O:11','12:30','999:40:30')) {
        if ($time.Invoke($null,@($bad)) -ne -1) {throw 'invalid timer'}
    }
    if (!$advance.Invoke($null,@(59,61,1.7))) {throw 'minute rollover'}
    foreach ($bad in @(57,59,66)) {
        if ($advance.Invoke($null,@(59,$bad,1.7))) {throw 'not a live game timer'}
    }
    $detect = [CollectorLeiGod].GetMethod('WinterClose',[Reflection.BindingFlags]'NonPublic,Static')
    $image = [Drawing.Bitmap]::new(1500,938)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
        $clock = [CollectorLeiGod].GetMethod('GameClockBox',$flags)
        $graphics.Clear([Drawing.Color]::Navy)
        $graphics.FillRectangle([Drawing.Brushes]::Red,1050,12,110,38)
        if (!$clock.Invoke($null,@($image)).IsEmpty) {throw 'account clock'}
        $graphics.FillRectangle([Drawing.Brushes]::Red,320,480,245,58)
        if (!$clock.Invoke($null,@($image)).Contains(445,512)) {throw 'game clock'}
        $graphics.Clear([Drawing.Color]::Navy)
        $graphics.FillRectangle([Drawing.Brushes]::Red,650,275,200,16)
        $graphics.FillRectangle([Drawing.Brushes]::Gold,650,650,200,16)
        $pen = [Drawing.Pen]::new([Drawing.Color]::White,2)
        $graphics.DrawEllipse($pen,1075,227,34,34)
        if (!$detect.Invoke($null,@($image)).IsEmpty) {throw 'missing cross'}
        $graphics.DrawLine($pen,1086,238,1098,250)
        $graphics.DrawLine($pen,1098,238,1086,250)
        if ($detect.Invoke($null,@($image)).IsEmpty) {throw 'missing close'}
        $graphics.FillRectangle([Drawing.Brushes]::Blue,650,275,200,16)
        if (!$detect.Invoke($null,@($image)).IsEmpty) {throw 'unrelated dialog'}
    } finally {$pen.Dispose(); $graphics.Dispose(); $image.Dispose()}
}
