# check-kit.ps1: the kit's parts without the game: every script parses, both engines' settings resolve, the readers know both logs.
$bad = 0
function Say($ok, $what) { "$(if ($ok) { 'ok    ' } else { 'FAILED' }) $what"; if (-not $ok) { $script:bad++ } }
foreach ($f in Get-ChildItem $PSScriptRoot -Filter *.ps1) { $e = $null; $null = [Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$null, [ref]$e); Say (-not $e) "parses: $($f.Name) $($e | Select-Object -First 1)" }
$was = $env:KIT_ENGINE
$tmp = Join-Path ([IO.Path]::GetTempPath()) "kit-check-$PID"; $null = New-Item -ItemType Directory -Force $tmp
foreach ($engine in 'native', 'classic') {
    $env:KIT_ENGINE = $engine
    $cfg = & (Join-Path $PSScriptRoot '..\kit-config.ps1')
    Say ($cfg.Engine -eq $engine) "$engine`: saves $($cfg.LiveSavesDir); logs $($cfg.LogsDir) $($cfg.LogFilter); cache $($cfg.CacheDir)"
    Say (Test-Path -LiteralPath (Join-Path $cfg.LayerDir $cfg.Exe)) "$engine`: the program is there"
    Say (Test-Path -LiteralPath $cfg.StreamlineDir) "$engine`: NVIDIA's files are there"
    Say (Test-Path -LiteralPath $cfg.GameExe) "$engine`: the game is there"
    & $cfg.Python -c "import sys; sys.path.insert(0, r'$PSScriptRoot'); import noclip as n, foot, camfly, vremote, rclient; sys.exit(0 if n.native() == ('$engine' == 'native') else 1)"
    Say ($LASTEXITCODE -eq 0) "$engine`: the Python tools load and know the engine"
}
# A config from before native, or a resolution Darner does not know, is refused. (Only the settings are read here, nothing is started.)
$copy = Join-Path $tmp 'kit'; $null = New-Item -ItemType Directory -Force $copy
Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\kit-config.ps1') -Destination $copy
function Refused($engine, [scriptblock]$change) {
    $c = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '..\kit-config.json') | ConvertFrom-Json; & $change $c
    $c | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $copy 'kit-config.json') -Encoding utf8
    $env:KIT_ENGINE = $engine; try { $null = & (Join-Path $copy 'kit-config.ps1') 3>$null; $false } catch { $true }
}
Say (Refused native { param($c) $c.PSObject.Properties.Remove('Native') }) 'native is refused without "Native" in kit-config.json'
Say (Refused native { param($c) $c.Native.LiveSavesDir = '' }) 'native is refused without a saves folder of its own'
Say (-not (Refused classic { param($c) $c.PSObject.Properties.Remove('Native') })) 'classic takes such an older kit-config.json'
Say (Refused classic { param($c) $c.Res = '1080to1440' }) 'a resolution Darner does not know is refused'
Say (-not (Refused classic { param($c) $c.Res = '4k' })) '4k is taken'
$workers = 'darner.exe native-later a b', 'darner.exe native-prepare a', 'darner.exe native-card', 'darner.exe preload x'
$games = '"C:\x\darner.exe"', 'darner.exe run g.exe --execute', '"C:\x\native\darner.exe"'
foreach ($f in 'bench.ps1', 'play.ps1', 'start-game-car.ps1') {
    $rules = @([regex]::Matches((Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot $f)), "CommandLine -notmatch '([^']+)'") | ForEach-Object { $_.Groups[1].Value })
    $wrong = @(foreach ($r in $rules) { $workers -notmatch $r; $games -match $r })
    Say ($rules.Count -and -not $wrong.Count) "$f`: workers are not taken for the game"
}
$env:KIT_ENGINE = $was
$lines = 'head', "2026-12-24T21:06:32.140475Z  INFO darner_gpu::host: 40.0 fps, 25.0 ms/frame, 7524 draws/frame", "2026-12-24T21:06:32.140475Z  INFO darner_gpu::host: times between presents over 200 frames: shortest 20.0 ms, median 24.0, 95th percentile 28.0, 99th 30.0, longest 41.0", "2026-12-24T21:06:32.140480Z  INFO darner_gpu::host: card memory: the card's own in use 13000 MB of a budget of 14600 MB, the PC's shared with the card in use 1768 MB"
$lines | Set-Content -LiteralPath (Join-Path $tmp 'a-20261224-210600-native.log') -Encoding utf8
$score = @(& (Join-Path $PSScriptRoot 'score-run.ps1') -Dir $tmp -From 21:06:00 -To 21:07:00)
Say ([bool]($score -match '^fps med\s+40\b') -and [bool]($score -match '^card MB\s+13000') -and [bool]($score -match '^worst ms\s+41')) 'the scorecard reads a native log'
Remove-Item -LiteralPath $tmp -Recurse -Force
& (& (Join-Path $PSScriptRoot '..\kit-config.ps1')).Python (Join-Path $PSScriptRoot 'vremote.py') selftest 2>&1 | Select-Object -Last 1
if ($bad) { "$bad check(s) FAILED"; exit 1 } else { 'all checks passed'; exit 0 }
