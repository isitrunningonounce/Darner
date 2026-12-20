# unattended-runs.ps1: a series of Darner game runs with nobody at the PC, started the way the launcher's PLAY starts
# them: <Repo>\scripts\play-rig.ps1 -Exe <game> -Darner <run folder>\run\darner.exe -Preload no -Yes -Set ...
# A series runs the game on the user's PC: start one only when the user asked for it. Never the launcher, never
# darner.exe directly.
# For game checks only (crashes, logs, switches seen working). Benchmarks and A/B numbers use the bench kit
# (tools/bench-kit, AGENTS.md "Benchmarks"), which starts darner itself; never compare this script's runs with the kit's.
#
#   .\unattended-runs.ps1 -Config <run folder>\runs.psd1 -DryRun        checks and command lines; writes nothing
#   .\unattended-runs.ps1 -Config <run folder>\runs.psd1                runs 1..n of the config's Order
#   .\unattended-runs.ps1 -Config ... -From 3 -To 4                         only runs 3 and 4
#   .\unattended-runs.ps1 -Config ... -RestoreRunsCsv                       also put rig-runs.csv back as it was
#
#   .\unattended-runs.ps1 -Config ... -NoWarmup                             skip the config's warm-up runs
#   .\unattended-runs.ps1 -Config ... -Restore                              after a series that was killed: put
#                                                                           rig-launcher.json back from the backup,
#                                                                           into the folder the series used
#   .\unattended-runs.ps1 -SelfTest                                         the helpers and the plan, no game, no launcher file
#
# Always start a series in the background: it runs longer than a tool call may. If the process is killed, its restore
# never runs and rig-launcher.json keeps pointing at <Root>\run\darner.exe, so the user's next PLAY would start the test
# build. The sign is <Root>\rig-launcher.json.before-<Name> still being there: run -Restore before anything else.
#
# Warm-ups: Warmup = @('main', 'new') in the config runs each named build once before the counted runs, with
# WarmupTimeoutMin (default 20) to reach the world, because a new exe's first start preloads shaders for 13-15 min.
# A warm-up gets the common switches only and no row in results.csv; a warm-up that crashes or never reaches the world
# stops the series.
#
# The config (a .psd1 data file; the kit's README has an example) names the run folder, the builds with their SHA-256 and build
# label, the run order, the switches for every run and for single runs, and the log-header checks.
#
# Each run: stops first if darner, cargo, rustc or clippy-driver runs; copies the build to <Root>\run\darner.exe and
# checks its hash; starts play-rig with DARNER_EXIT_AFTER_WORLD_S so the game ends by itself; checks the new play log's
# header (build label, every -Set switch, no other run's switch, the config's require/forbid lists); waits for the world
# line; collects the Windows crash report; appends a row to <Root>\results.csv. The first problem stops the series.
#
# Files outside the run folder, in darner's folder (DARNER_HOME if set, else %LOCALAPPDATA%\darner, as play-rig picks
# it): rig-launcher.json (play-rig writes its "darner" entry) and rig-runs.csv (play-rig appends a line a run) are
# copied to <Root>\<file>.before-<Name> first; an existing backup is never overwritten. That folder's path goes to
# <Root>\darner-home.before-<Name>, and -Restore writes back into the folder it names, not the current shell's. At the
# end, also after a stop or Ctrl+C, rig-launcher.json is restored and the backups and the note are renamed to
# <file>.restored-<Name>-<stamp> and darner-home.restored-<Name>-<stamp>; the lines the runs added to rig-runs.csv are
# saved to <Root>\rig-runs.added-<Name>.csv and stay in rig-runs.csv unless -RestoreRunsCsv. darner-settings.txt is
# not touched (switches go through -Set). The play logs in that folder's logs are kept.
#
# Windows PowerShell 5.1 or PowerShell 7. ASCII only. Variable names never differ only in case.
[CmdletBinding()]
param(
    [string]$Config,
    [int]$From = 1,
    [int]$To = 0,
    [switch]$DryRun,
    [switch]$RestoreRunsCsv,
    [switch]$NoWarmup,
    [switch]$Restore,
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$inv = [Globalization.CultureInfo]::InvariantCulture
if (-not $SelfTest -and -not $Config) { throw 'pass -Config <runs.psd1> (or -SelfTest)' }
$cfg = if ($SelfTest) {
    @{ Name = 'selftest'; Root = 'C:\selftest-run'; Order = @('main', 'new', 'main'); Builds = @{}; Set = @('DARNER_SKIP_START=1')
       RunSet = @{ 3 = @('DARNER_X=1') }; Warmup = @('main', 'new') }
} else { Import-PowerShellDataFile -LiteralPath $Config }

$seriesName = if ($cfg.Name) { [string]$cfg.Name } else { [IO.Path]::GetFileNameWithoutExtension($Config) }
$root = [string]$cfg.Root
if ($root) { $root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($root) }   # a full path: [IO.File] and the cmdlets agree
$repo = if ($cfg.Repo) { [string]$cfg.Repo } else { [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..')) }   # the checkout this kit is in
$order = @($cfg.Order)
$builds = $cfg.Builds
$common = @($cfg.Set | Where-Object { $_ })
$perRun = if ($cfg.RunSet) { $cfg.RunSet } else { @{} }
$exitAfter = if ($cfg.ExitAfterWorldS) { [int]$cfg.ExitAfterWorldS } else { 60 }
$worldLine = if ($cfg.WorldLine) { [string]$cfg.WorldLine } else { 'the world: the first frame of 500 draws' }
$worldMin = if ($cfg.WorldTimeoutMin) { [int]$cfg.WorldTimeoutMin } else { 10 }
$warmup = @($cfg.Warmup | Where-Object { $_ })
$warmMin = if ($cfg.WarmupTimeoutMin) { [int]$cfg.WarmupTimeoutMin } else { 20 }
$settleS = if ($null -ne $cfg.SettleS) { [int]$cfg.SettleS } else { 30 }
$headerRequire = @($cfg.HeaderRequire | Where-Object { $_ })
$headerForbid = @($cfg.HeaderForbid | Where-Object { $_ })
$parseScript = if ($cfg.ParseScript) { if ([IO.Path]::IsPathRooted($cfg.ParseScript)) { $cfg.ParseScript } else { Join-Path $root $cfg.ParseScript } } else { $null }
if ($To -le 0) { $To = $order.Count }

function Get-DarnerHome { if ($env:DARNER_HOME) { $env:DARNER_HOME } else { Join-Path $env:LOCALAPPDATA 'darner' } }   # as play-rig.ps1 picks it
function Get-RestoreHome($note, $current) { if (Test-Path -LiteralPath $note) { [IO.File]::ReadAllText($note).Trim() } else { $current } }   # the series' folder, whatever DARNER_HOME is now
$darnerHome = Get-DarnerHome
$launcherJson = Join-Path $darnerHome 'rig-launcher.json'
$runsCsv = Join-Path $darnerHome 'rig-runs.csv'
$logsDir = Join-Path $darnerHome 'logs'
$rigPs1 = Join-Path $repo 'scripts\play-rig.ps1'
$runExe = Join-Path $root 'run\darner.exe'
$csv = Join-Path $root 'results.csv'
$progress = Join-Path $root 'runs-progress.txt'
$jsonBackup = Join-Path $root "rig-launcher.json.before-$seriesName"
$csvBackup = Join-Path $root "rig-runs.csv.before-$seriesName"
$csvAdded = Join-Path $root "rig-runs.added-$seriesName.csv"
$homeBackup = Join-Path $root "darner-home.before-$seriesName"   # darner's folder the backups came from

function Write-Say([string]$text) {
    $stamped = '{0:HH:mm:ss} {1}' -f (Get-Date), $text
    Write-Host $stamped   # not Write-Output: callers collect pipeline output
    if (-not $DryRun) { Add-Content -LiteralPath $progress -Value $stamped -Encoding ASCII }
}
function Get-Ours { @(Get-Process darner -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $runExe } catch { $false } }) }
function Format-Value($v) { if ($null -eq $v) { '' } elseif ($v -is [double] -or $v -is [decimal] -or $v -is [single]) { $v.ToString('0.###', $inv) } else { "$v" } }
function Test-Inside([string]$child, [string]$parent) {
    if (-not $parent) { return $false }
    $c = [IO.Path]::GetFullPath($child).TrimEnd('\') + '\'
    $p = [IO.Path]::GetFullPath($parent).TrimEnd('\') + '\'
    return $c.StartsWith($p, [StringComparison]::OrdinalIgnoreCase)
}
function Get-RunSwitches([int]$n) { @($common) + @("DARNER_EXIT_AFTER_WORLD_S=$exitAfter") + @($perRun[$n] | Where-Object { $_ }) }
function Test-Switch([string]$header, [string]$pair) { $header -match ('(?<![A-Z0-9_])' + [regex]::Escape($pair) + '(?![^\s,])') }
function Stop-Tree([int]$procId) {
    $ErrorActionPreference = 'Continue'   # under Stop, taskkill's stderr (process already gone) would throw, even to $null
    & taskkill.exe /PID $procId /T /F 2>$null | Out-Null
}
function Stop-Series([int]$code, [string]$why, $rig) {
    foreach ($p in Get-Ours) { Stop-Tree $p.Id; Write-Say "  ended darner pid $($p.Id)" }
    if ($rig -and -not $rig.HasExited) { Stop-Tree $rig.Id; Write-Say "  ended play-rig pid $($rig.Id)" }
    throw "STOP $code`: $why"
}

# The steps of a series: the warm-ups (not counted), then runs $first..$last of the order.
function Get-Plan([int]$first, [int]$last, [string[]]$warm) {
    $k = 0
    foreach ($w in $warm) {
        $k++
        [pscustomobject]@{ Kind = 'warmup'; N = 0; Tag = "warmup$k"; Label = "warm-up $k of $($warm.Count)"; Build = $w; Switches = @(Get-RunSwitches 0); TimeoutMin = $warmMin }
    }
    foreach ($i in $first..$last) {
        [pscustomobject]@{ Kind = 'run'; N = $i; Tag = "run$i"; Label = "run $i of $($order.Count)"; Build = $order[$i - 1]; Switches = @(Get-RunSwitches $i); TimeoutMin = $worldMin }
    }
}
# Puts a file back from its backup and checks the copy by hash.
function Restore-FromBackup([string]$backup, [string]$target) {
    $want = (Get-FileHash -LiteralPath $backup -Algorithm SHA256).Hash
    Copy-Item -LiteralPath $backup -Destination $target -Force
    return ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -eq $want)
}

if ($SelfTest) {
    $script:fails = 0
    function Assert-That([string]$name, $ok) { if ($ok) { "ok   $name" } else { "FAIL $name"; $script:fails++ } }
    $header = '# darner play version=x-main DARNER_SKIP_START=1, DARNER_XY=1 DARNER_X=10 MY_DARNER_Z=1'
    Assert-That 'a switch is found whole' ((Test-Switch $header 'DARNER_SKIP_START=1') -and (Test-Switch $header 'DARNER_XY=1'))
    Assert-That 'not inside a longer name or a longer value' (-not (Test-Switch $header 'DARNER_X=1') -and -not (Test-Switch $header 'DARNER_Z=1'))
    Assert-That 'a folder is inside its parent, and inside itself, whatever the case' ((Test-Inside 'C:\a\b\c' 'C:\a\b') -and (Test-Inside 'C:\A\B' 'c:\a\b\'))
    Assert-That 'a sibling with a longer name is not inside; no parent is not inside' (-not (Test-Inside 'C:\a\bc' 'C:\a\b') -and -not (Test-Inside 'C:\a' ''))
    Assert-That 'numbers are written with a dot' ((Format-Value ([double]1.23456)) -ceq '1.235' -and (Format-Value 2) -ceq '2' -and (Format-Value $null) -ceq '')
    Assert-That 'run 3 gets its own switch, run 1 does not' (((Get-RunSwitches 3) -join ' ') -ceq 'DARNER_SKIP_START=1 DARNER_EXIT_AFTER_WORLD_S=60 DARNER_X=1' -and ((Get-RunSwitches 1) -join ' ') -ceq 'DARNER_SKIP_START=1 DARNER_EXIT_AFTER_WORLD_S=60')
    $plan = @(Get-Plan 2 3 $warmup)
    Assert-That 'the plan: two warm-ups, then runs 2 and 3' ((($plan | ForEach-Object { $_.Tag }) -join ',') -ceq 'warmup1,warmup2,run2,run3' -and (($plan | ForEach-Object { $_.Build }) -join ',') -ceq 'main,new,new,main')
    Assert-That 'warm-ups get 20 min and the common switches only; runs get 10 min' ((($plan | ForEach-Object { $_.TimeoutMin }) -join ',') -ceq '20,20,10,10' -and ($plan[1].Switches -join ' ') -notmatch 'DARNER_X' -and ($plan[3].Switches -join ' ') -match 'DARNER_X=1')
    Assert-That 'without warm-ups: the runs only' ((@(Get-Plan 1 3 @()) | ForEach-Object { $_.Label }) -join '|' -ceq 'run 1 of 3|run 2 of 3|run 3 of 3')
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('unattended-selftest-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        [IO.File]::WriteAllText("$tmp\backup.json", '{"darner":"C:\\play\\darner.exe"}')
        [IO.File]::WriteAllText("$tmp\live.json", '{"darner":"C:\\selftest-run\\run\\darner.exe"}')
        $okRestore = Restore-FromBackup "$tmp\backup.json" "$tmp\live.json"
        Assert-That 'a restore puts the backup back and checks its hash' ($okRestore -and [IO.File]::ReadAllText("$tmp\live.json") -ceq '{"darner":"C:\\play\\darner.exe"}')
        $noNote = Get-RestoreHome "$tmp\darner-home.before-x" 'C:\now'
        [IO.File]::WriteAllText("$tmp\darner-home.before-x", 'D:\series\darner')
        Assert-That '-Restore: the folder the note names, else the current one' ((Get-RestoreHome "$tmp\darner-home.before-x" 'C:\now') -ceq 'D:\series\darner' -and $noNote -ceq 'C:\now')
    } finally { Remove-Item -Recurse -Force $tmp }
    $savedHome = $env:DARNER_HOME
    try {
        $env:DARNER_HOME = 'D:\elsewhere\darner'
        $setHome = Get-DarnerHome
        Remove-Item Env:\DARNER_HOME
        $unsetHome = Get-DarnerHome
    } finally { if ($null -eq $savedHome) { Remove-Item Env:\DARNER_HOME -ErrorAction SilentlyContinue } else { $env:DARNER_HOME = $savedHome } }
    Assert-That 'darner''s folder: DARNER_HOME when set, else %LOCALAPPDATA%\darner' ($setHome -ceq 'D:\elsewhere\darner' -and $unsetHome -ceq (Join-Path $env:LOCALAPPDATA 'darner'))
    if ($script:fails) { "$($script:fails) failed"; exit 1 } else { 'all passed'; exit 0 }
}

if ($Restore) {
    # After a series that was killed (a tool's time limit, a closed session): its finally block never ran.
    if (-not (Test-Path -LiteralPath $jsonBackup)) { Write-Host "nothing to restore: no $jsonBackup (the last series put rig-launcher.json back itself)"; exit 0 }
    $darnerHome = Get-RestoreHome $homeBackup $darnerHome
    $launcherJson = Join-Path $darnerHome 'rig-launcher.json'
    $runsCsv = Join-Path $darnerHome 'rig-runs.csv'
    $busy = @(Get-Process darner -ErrorAction SilentlyContinue)
    if ($busy.Count) { Write-Host "STOP: darner is running (pid $(($busy | ForEach-Object { $_.Id }) -join ', ')): close it first"; exit 1 }
    if (-not (Restore-FromBackup $jsonBackup $launcherJson)) { Write-Host "RESTORE FAILED: $launcherJson does not match $jsonBackup; the backup is left in place"; exit 1 }
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    Rename-Item -LiteralPath $jsonBackup -NewName "rig-launcher.json.restored-$seriesName-$stamp"
    if (Test-Path -LiteralPath $homeBackup) { Rename-Item -LiteralPath $homeBackup -NewName "darner-home.restored-$seriesName-$stamp" }
    if (Test-Path -LiteralPath $csvBackup) {
        if ($RestoreRunsCsv) { Copy-Item -LiteralPath $csvBackup -Destination $runsCsv -Force }
        Rename-Item -LiteralPath $csvBackup -NewName "rig-runs.csv.restored-$seriesName-$stamp"
    }
    Write-Host "restored $launcherJson from its backup (hash checked); rig-runs.csv $(if ($RestoreRunsCsv) { 'restored too' } else { 'kept as it is' })"
    exit 0
}

# --- checks before anything runs (a dry run reports every problem and carries on) ---------------------------------
$problems = New-Object System.Collections.Generic.List[string]
if (-not $root -or -not (Test-Path -LiteralPath $root -PathType Container)) { $problems.Add("run folder '$root' is missing") }
if (-not (Test-Path -LiteralPath $rigPs1)) { $problems.Add("no play-rig.ps1 at $rigPs1") }
$game = $null
if (Test-Path -LiteralPath $launcherJson) { $game = (Get-Content -LiteralPath $launcherJson -Raw | ConvertFrom-Json).exe } else { $problems.Add("no $launcherJson") }
if (-not $game) { $problems.Add('rig-launcher.json names no game exe') }
if ($root -and (Test-Inside $root $repo)) { $problems.Add("run folder is inside the repo $repo") }
if ($root -and $game -and (Test-Inside $root (Split-Path $game -Parent))) { $problems.Add('run folder is inside the game folder') }
if ($From -lt 1 -or $To -gt $order.Count -or $From -gt $To) { $problems.Add("runs $From..$To are outside 1..$($order.Count)") }
foreach ($key in $perRun.Keys) { if ([int]$key -lt 1 -or [int]$key -gt $order.Count) { $problems.Add("RunSet names run $key, which the order doesn't have") } }
foreach ($b in (@($order) + @($warmup) | Select-Object -Unique)) {
    $info = $builds[$b]
    $exe = Join-Path $root "$b\darner.exe"
    if (-not $info) { $problems.Add("build '$b' is in Order but not in Builds"); continue }
    if (-not $info.Label) { $problems.Add("build '$b' has no Label (its DARNER_BUILD_NAME)") }
    if ($info.Sha256 -notmatch '^[0-9A-Fa-f]{64}$') { $problems.Add("build '$b' has no SHA-256 yet"); continue }
    if (-not (Test-Path -LiteralPath $exe)) { $problems.Add("no $exe"); continue }
    $found = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    if ($found -ne $info.Sha256.ToUpperInvariant()) { $problems.Add("$exe is $found, not the config's $($info.Sha256)") }
}
if (Test-Path -LiteralPath $jsonBackup) { $problems.Add("$jsonBackup already exists: an earlier series was not restored, so rig-launcher.json may still point at the run folder. Run -Restore first") }
elseif (Test-Path -LiteralPath $csvBackup) { $problems.Add("$csvBackup already exists: move it by hand first") }
if ($parseScript -and -not (Test-Path -LiteralPath $parseScript)) { $problems.Add("no parse script $parseScript") }
$busy = @(Get-Process darner, cargo, rustc, clippy-driver -ErrorAction SilentlyContinue)
if ($busy.Count) { $problems.Add('already running: ' + (($busy | ForEach-Object { "$($_.Name) $($_.Id)" }) -join ', ')) }

Write-Say "series '$seriesName': runs $From..$To of $($order.Count) ($($order -join ', ')), exit $exitAfter s after the world"
foreach ($p in $problems) { Write-Say "$(if ($DryRun) { 'WOULD STOP' } else { 'STOP' }): $p" }
if ($problems.Count -and -not $DryRun) { exit 1 }

$planned = foreach ($step in (Get-Plan $From $To $(if ($NoWarmup) { @() } else { $warmup }))) {
    $rigArgs = "-NoProfile -ExecutionPolicy Bypass -File `"$rigPs1`" -Exe `"$game`" -Darner `"$runExe`" -Preload no -Yes -Set $($step.Switches -join ',')"
    Write-Say "$($step.Label): $($step.Build) ($($step.Switches -join ' '))$(if ($step.Kind -eq 'warmup') { ", not counted, up to $($step.TimeoutMin) min to the world" })"
    Write-Say "  powershell.exe $rigArgs   (in $repo)"
    $step | Add-Member -NotePropertyName RigArgs -NotePropertyValue $rigArgs -PassThru
}
if ($DryRun) {
    Write-Say "dry run: would back up $launcherJson -> $jsonBackup and $runsCsv -> $csvBackup, restore rig-launcher.json at the end$(if ($RestoreRunsCsv) { ' and rig-runs.csv' })"
    Write-Say "dry run: $($problems.Count) problem(s); nothing was started or written"
    exit $(if ($problems.Count) { 1 } else { 0 })
}

# --- the series ------------------------------------------------------------------------------------------------------
# Every switch that some run sets and others don't: a run whose header has another run's switch is the wrong run.
$onlySome = @($perRun.Values | ForEach-Object { $_ } | Where-Object { $_ } | Select-Object -Unique)
$runsBefore = if (Test-Path -LiteralPath $runsCsv) { @(Get-Content -LiteralPath $runsCsv).Count } else { 0 }
[IO.File]::WriteAllText($homeBackup, $darnerHome)
Copy-Item -LiteralPath $launcherJson -Destination $jsonBackup
if (Test-Path -LiteralPath $runsCsv) { Copy-Item -LiteralPath $runsCsv -Destination $csvBackup }
$jsonHash = (Get-FileHash -LiteralPath $jsonBackup -Algorithm SHA256).Hash
Write-Say "backed up rig-launcher.json and rig-runs.csv ($runsBefore lines) to $root"
$exitCode = 0
try {
    foreach ($run in $planned) {
        $i = $run.N; $b = $run.Build
        Write-Say "$($run.Label): $b"
        $busy = @(Get-Process darner, cargo, rustc, clippy-driver -ErrorAction SilentlyContinue)
        if ($busy.Count) { Stop-Series 3 ('already running: ' + (($busy | ForEach-Object { "$($_.Name) $($_.Id)" }) -join ', ')) $null }
        Start-Sleep -Seconds $settleS   # the previous run's process and its crash report are gone by now
        New-Item -ItemType Directory -Force (Split-Path $runExe) | Out-Null
        Copy-Item -LiteralPath (Join-Path $root "$b\darner.exe") -Destination $runExe -Force
        $h = (Get-FileHash -LiteralPath $runExe -Algorithm SHA256).Hash
        if ($h -ne $builds[$b].Sha256.ToUpperInvariant()) { Stop-Series 4 "run\darner.exe is $h, not $b" $null }

        $t0 = Get-Date
        $out = Join-Path $root "console-$($run.Tag).txt"
        $rig = Start-Process powershell.exe -ArgumentList $run.RigArgs -WorkingDirectory $repo -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err"
        $log = $null; $headerOk = $false; $worldAt = $null; $goneAt = $null
        while ($true) {
            Start-Sleep -Seconds 3
            if (-not $log) { $log = Get-ChildItem $logsDir -Filter 'darner-play-*.log' -ErrorAction SilentlyContinue | Where-Object { $_.CreationTime -ge $t0 } | Sort-Object CreationTime | Select-Object -First 1 }
            if ($log -and -not $headerOk) {
                $head = [string](Get-Content -LiteralPath $log.FullName -TotalCount 1)
                if ($head.StartsWith('# ')) {
                    $short = $head.Substring(0, [Math]::Min(160, $head.Length))
                    if ($head -notmatch ('version=' + [regex]::Escape($builds[$b].Label) + '(\s|$)')) { Stop-Series 2 "header names another build: $short" $rig }
                    foreach ($pair in $run.Switches) { if (-not (Test-Switch $head $pair)) { Stop-Series 2 "$pair missing from the header" $rig } }
                    foreach ($pair in $onlySome) { if ($run.Switches -notcontains $pair -and (Test-Switch $head $pair)) { Stop-Series 2 "$pair is in the header, but this run doesn't set it" $rig } }
                    foreach ($re in $headerRequire) { if ($head -notmatch $re) { Stop-Series 2 "header lacks /$re/" $rig } }
                    foreach ($re in $headerForbid) { if ($head -match $re) { Stop-Series 2 "header has /$re/" $rig } }
                    $headerOk = $true; Write-Say "  log $($log.Name): header ok"
                }
            }
            if ($log -and -not $worldAt -and (Select-String -LiteralPath $log.FullName -SimpleMatch $worldLine -List -Quiet)) { $worldAt = Get-Date; Write-Say '  world reached' }
            $alive = (Get-Ours).Count
            if (-not $worldAt -and ((Get-Date) - $t0).TotalMinutes -gt $run.TimeoutMin) { Stop-Series 2 "no world within $($run.TimeoutMin) min" $rig }
            if ($worldAt -and $alive -and ((Get-Date) - $worldAt).TotalSeconds -gt $exitAfter + 120) { Stop-Series 2 'darner still running 2 min after its scheduled exit' $rig }
            if (-not $alive -and -not $goneAt -and ($worldAt -or $rig.HasExited)) { $goneAt = Get-Date }
            if ($rig.HasExited -and -not $alive) { break }
            if ($goneAt -and ((Get-Date) - $goneAt).TotalMinutes -gt 3) { Stop-Series 2 'play-rig still running 3 min after darner ended' $rig }
        }
        if (-not $log) { Stop-Series 5 'no play log for this run' $null }
        if (-not $headerOk) { Stop-Series 6 'the play log never got its header line' $null }
        # The crash report, if any: Application Error 1000 for run\darner.exe since this start.
        $crash = $null
        $until = (Get-Date).AddSeconds(60)
        do {
            $crash = Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000; StartTime = $t0 } -ErrorAction SilentlyContinue | Where-Object { $_.Message -match [regex]::Escape($runExe) } | Select-Object -First 1
            if ($crash) { Start-Sleep -Seconds 5; break }   # WER's 1001 follows within seconds
            Start-Sleep -Seconds 5
        } while ((Get-Date) -lt $until)
        $offset = if ($crash -and $crash.Message -match 'Exception code: (0x[0-9a-f]+)[\s\S]*Fault offset: (0x[0-9a-f]+)') { "$($Matches[1])@$($Matches[2])" } else { '' }

        if ($run.Kind -eq 'warmup') {
            if ($crash) { Stop-Series 8 "the warm-up of $b crashed ($offset)" $null }
            if (-not $worldAt) { Stop-Series 7 'the world line never appeared in the warm-up' $null }
            Write-Say '  warm-up done, not counted'
            continue
        }
        $record = [ordered]@{
            run = $i; build = $b; sha256 = $h; switches = ($run.Switches -join ' '); log = $log.Name
            start = $t0.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ', $inv)
            world_seen_s = $(if ($worldAt) { Format-Value ([math]::Round(($worldAt - $t0).TotalSeconds, 1)) } else { '' })
            exit_crash = $(if ($crash) { 'yes' } else { 'no' }); crash_offset = $offset
        }
        if ($parseScript) {
            $parsed = & $parseScript -Log $log.FullName -Object
            foreach ($prop in $parsed.PSObject.Properties) { if (-not $record.Contains($prop.Name)) { $record[$prop.Name] = Format-Value $prop.Value } }
        }
        [pscustomobject]$record | Export-Csv -LiteralPath $csv -Append -NoTypeInformation -Force -Encoding ASCII
        Write-Say ("ROW " + (($record.Values | ForEach-Object { "$_" }) -join ','))
        if (-not $worldAt) { Stop-Series 7 'the world line never appeared' $null }
    }
    Write-Say 'done'
}
catch {
    $text = "$($_.Exception.Message)"
    $exitCode = if ($text -match '^STOP (\d+):') { [int]$Matches[1] } else { 1 }
    Write-Say $(if ($text.StartsWith('STOP')) { $text } else { "STOP 1: unexpected error: $text" })
}
finally {
    # The restore comes first, and every later step has its own try, so nothing can skip it.
    $restoredOk = $false
    try {
        Copy-Item -LiteralPath $jsonBackup -Destination $launcherJson -Force
        $restoredOk = (Get-FileHash -LiteralPath $launcherJson -Algorithm SHA256).Hash -eq $jsonHash
    } catch { Write-Say "RESTORE FAILED for rig-launcher.json: $($_.Exception.Message); the backup is $jsonBackup" }
    try { foreach ($p in Get-Ours) { Stop-Tree $p.Id } } catch { Write-Say "could not end darner: $($_.Exception.Message)" }
    $nowLines = @()
    try {
        $nowLines = if (Test-Path -LiteralPath $runsCsv) { @(Get-Content -LiteralPath $runsCsv) } else { @() }
        if ($nowLines.Count -gt $runsBefore) { $nowLines[$runsBefore..($nowLines.Count - 1)] | Add-Content -LiteralPath $csvAdded -Encoding ASCII }
        if ($RestoreRunsCsv -and (Test-Path -LiteralPath $csvBackup)) { Copy-Item -LiteralPath $csvBackup -Destination $runsCsv -Force }
    } catch { Write-Say "rig-runs.csv step failed: $($_.Exception.Message); the backup is $csvBackup" }
    try {
        $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
        if ($restoredOk) {
            # Kept, renamed, so the next series can make its own backup.
            Rename-Item -LiteralPath $jsonBackup -NewName "rig-launcher.json.restored-$seriesName-$stamp"
            if (Test-Path -LiteralPath $csvBackup) { Rename-Item -LiteralPath $csvBackup -NewName "rig-runs.csv.restored-$seriesName-$stamp" }
            Rename-Item -LiteralPath $homeBackup -NewName "darner-home.restored-$seriesName-$stamp"
        }
    } catch { Write-Say "could not rename the backups: $($_.Exception.Message)" }
    Write-Say ("restored rig-launcher.json: $(if ($restoredOk) { 'ok' } else { 'HASH MISMATCH, backup left in place' }); " +
        "rig-runs.csv: $(if ($RestoreRunsCsv) { 'restored' } else { 'kept' }), $([Math]::Max(0, $nowLines.Count - $runsBefore)) line(s) added, copied to $csvAdded")
}
exit $exitCode
