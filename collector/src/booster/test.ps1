# No Windows process or desktop interaction. Run with pwsh -NoProfile -File test.ps1.
$ErrorActionPreference='Stop'
$err=$null
$ast=[System.Management.Automation.Language.Parser]::ParseInput(
    [IO.File]::ReadAllText([IO.Path]::Combine($PSScriptRoot,'control.ps1')),[ref]$null,[ref]$err)
if ($err) {throw $err[0]}
foreach ($fn in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst]},$false)) {
    if ($fn.Name -in 'Catalog','ParseEvents','Current') {. ([scriptblock]::Create($fn.Extent.Text))}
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
} finally {[IO.Directory]::Delete($root,$true)}

# Exercise the real Windows PowerShell loader without touching the desktop.
if ($PSVersionTable.PSEdition -eq 'Desktop') {
    foreach ($fn in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst]},$false)) {
        if ($fn.Name -eq 'LoadWindow') {. ([scriptblock]::Create($fn.Extent.Text))}
    }
    $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Window.cs'))
    LoadWindow
    $detect = [CollectorLeiGod].GetMethod('WinterClose',[Reflection.BindingFlags]'NonPublic,Static')
    $image = [Drawing.Bitmap]::new(1500,938)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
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
