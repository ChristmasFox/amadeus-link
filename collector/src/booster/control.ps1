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
    foreach ($p in @(Get-Process -Name leigod -ErrorAction SilentlyContinue)) {
        if ($p.SessionId -ne $session) {throw 'session'}
        if ($mode -eq 'status') {
            [pscustomobject]@{Id=$p.Id;StartTime=[CollectorLeiGod]::VerifiedStart($p.Id,$exe)}
            continue
        }
        if ($p.Path -ne $exe) {throw 'session'}
        $p
    }
}

# A title is accepted only from an exact numeric Steam URI in LeiGod's installed catalog.
function Catalog($folder, $target) {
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
            if ($game.client_launch_config_v11.Steam -ceq $uri -and $id -match '^[1-9][0-9]{0,9}$' -and
                $game.title -is [string] -and $game.title -match '^[^\p{C}]{1,80}$') {
                $games[$id] = @($games[$id]) + $game.title
            }
        }
    }
    return $games
}

function ParseEvents($lines, $born, $games, $target) {
    $state = 'unknown'
    $title = ''
    foreach ($line in $lines) {
        if ($line -notmatch '^\[(\d+)\]\[([\d :-]+\.\d+)\] \[\w+\] +(.+)$') {continue}
        $key = $Matches[1]
        $event = $Matches[3]
        if (!$born.ContainsKey($key) -or $Matches[2] -lt $born[$key]) {continue}
        if ($event -match '^ipc handle (stop|start)-acc with ') {$state = 'needs_attention'}
        if ($event -notmatch '^notify \[accelerating-status-change\] (.+)$') {continue}
        $state = 'needs_attention'
        try {$item = $Matches[1] | ConvertFrom-Json} catch {continue}
        if ($item.status -ceq 'normal') {$state='not_accelerated'; continue}
        $id = [string]$item.id
        $name = $item.option.game_name
        if ($item.status -ceq 'running' -and $id -match '^[1-9][0-9]{0,9}$' -and
            [string]$item.option.game_id -ceq $id -and $name -is [string] -and $name -match '^[^\p{C}]{1,80}$') {
            if ($target -eq 0 -or $games[$id] -ccontains $name) {
                $title = $name
                $state = 'accelerated'
            } else {$state = 'other_game'}
        }
    }
    return @{state=$state; title=$title}
}

function Current {
    $born = @{}
    foreach ($p in $clients) {$born[[string]$p.Id]=$p.StartTime.ToString('yyyy-MM-dd HH:mm:ss.fff')}
    $log = [IO.Path]::Combine($base,'resources','llogs',('main-'+(Get-Date -Format 'yyyy-MM-dd')+'.log'))
    if (![IO.File]::Exists($log)) {return @{state='unknown'}}
    $stream = [IO.File]::Open($log,'Open','Read','ReadWrite')
    try {
        $stream.Position = [Math]::Max([long]0, $stream.Length-2000000)
        $reader = [IO.StreamReader]::new($stream,[Text.Encoding]::UTF8)
        $lines = $reader.ReadToEnd() -split '\r?\n'
        return ParseEvents $lines $born $games $app
    } finally {$stream.Dispose()}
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
        if ($build.Errors.HasErrors -or !$build.CompiledAssembly.GetType('CollectorLeiGod')) {throw 'window compilation'}
    } finally {$compiler.Dispose()}
}

function Run {
    $exe = $env:AMADEUS_BOOST_EXE
    $base = [IO.Path]::GetDirectoryName($exe)
    if (!(Verified $exe 'E1F34E1D7587E7A00DFDD67747EB3ACE8F9CDDBB952966B497FD71B1162C0D8A')) {return 'unsupported'}
    LoadWindow
    $clients = @(Clients)
    if ($mode -eq 'status' -and !$clients.Count) {return 'client_not_running'}
    $games = @{}
    if ($app) {
        $games = Catalog ([IO.Path]::Combine($base,'resources','static')) $app
        if (!$games.Count) {return 'no_matching_title'}
    }
    if (!$clients.Count) {
        if ($mode -eq 'pause') {return 'client_not_running'}
        if (@(Clients).Count -or (Get-Process leigod_launcher -ErrorAction SilentlyContinue)) {return 'client_starting'}
        $launcher = [IO.Path]::Combine($base,'leigod_launcher.exe')
        if (!(Verified $launcher 'EF8F7BA8EC0B5C241826650ED76CA2A6E97CFA9EF64453945A770432C985B1DF')) {return 'unsupported'}
        $result = [CollectorLeiGod]::Run($launcher,@(),@('launch'))
        if ($result -ne 'client_starting') {return $result}
        $clients = @(Clients)
        if (!$clients.Count) {return 'client_starting'}
    }
    if ($mode -eq 'open' -and !$app) {return 'client_running'}
    $before = Current
    if ($mode -eq 'status') {return $before.state}
    if ($mode -eq 'pause') {
        if ($before.state -ne 'accelerated') {return 'target_not_confirmed'}
        $labels = @($before.title)
    } else {
        if ($before.state -notin 'not_accelerated','unknown') {return $before.state}
        $labels = @(foreach ($names in $games.Values) {foreach ($name in $names) {if ($name) {$name}}})
        if (!$labels.Count) {return 'no_matching_title'}
    }
    $result = [CollectorLeiGod]::Run($exe,$clients.Id,(@($mode)+$labels))
    if ($result -notin 'clicked','pause_verified') {return $result}
    for ($i=0;$i -lt 12;$i++) {
        if (Compare-Object @($clients.Id) @((Clients).Id)) {return 'unconfirmed'}
        $after = Current
        if ($mode -eq 'start' -and $after.state -eq 'accelerated') {return 'accelerated'}
        if ($mode -eq 'pause' -and $result -eq 'pause_verified' -and $after.state -eq 'not_accelerated') {return 'paused'}
        Start-Sleep -Milliseconds 400
    }
    return 'unconfirmed'
}

try { $out = Run }
catch { $out = 'unconfirmed' }
finally { foreach ($file in $locks) {$file.Dispose()} }
exit (100 + [Array]::IndexOf(($env:AMADEUS_BOOST_RESULTS -split ','),$out))
