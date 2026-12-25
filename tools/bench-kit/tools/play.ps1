# The bench kit's launcher: starts the game on Darner (native or classic) with the settings in ..\kit-config.json, and keeps the game's RAM use
# under an adjustable limit.
#
#   .\play.ps1                    play: RAM limit 16 GB, DLSS and frame generation as in kit-config.json
#   .\play.ps1 -RamGB 20          play with another limit (0: no limit)
#   .\play.ps1 -Preload           make every shader and pipeline first, then play (after each update)
#   .\play.ps1 -SetRam 12         change the limit of the game that is running now (0: lift it)
#   .\play.ps1 -Status            show the running game's RAM use and limit
#   .\play.ps1 -Repo X:\other\layer -CacheDir X:\other\cache    start another build with its own cache
# (kit) the default layer, cache, game, DLSS files and display settings come from ..\kit-config.json.
#
# The limit is a hard cap on the game's working set (the RAM it may hold). What does not fit goes to the
# page file, so a low limit costs stutter, not a crash. It does not limit video memory.
param(
    [ValidateRange(0, 128)][int]$RamGB = 16,
    [ValidateSet('off', 'dlaa', 'quality', 'balanced', 'performance')][string]$Dlss = 'quality',
    [ValidateRange(0, 6)][int]$FrameGen = 3,
    [ValidateSet('2160', '4k', '1440', '1080', '720')][string]$Res = '1440',
    [switch]$SeriesS,
    [switch]$Preload,
    # Extra switches for a test run, comma-separated: -Set DARNER_A=1,DARNER_B=2
    [string]$Set = '',
    [int]$SetRam = -1,
    [switch]$Status,
    [switch]$Watch,
    # Another layer's folder (its target\release\darner.exe); default: LayerDir in kit-config.json
    [string]$Repo = '',
    # Another cache folder (created if missing); default: CacheDir in kit-config.json
    [string]$CacheDir = ''
)
$cfg = & (Join-Path $PSScriptRoot '..\kit-config.ps1')   # (kit) paths and display settings from kit-config.json
foreach ($kv in @(@('Dlss', $cfg.Dlss), @('FrameGen', $cfg.FrameGen), @('Res', $cfg.Res))) { if (-not $PSBoundParameters.ContainsKey($kv[0])) { Set-Variable -Name $kv[0] -Value $kv[1] } }
$origRepo = $cfg.LayerDir
$origCache = $cfg.CacheDir
$repo = if ($Repo) { $Repo } else { $origRepo }
$darner = Join-Path $repo $cfg.Exe   # the bench-remote build; KIT_DARNER_EXE: another one, relative to the repo
$env:DARNER_SHADER_REPLACE = Join-Path $repo 'target\shader-replace'   # build.rs always writes them there
$game = $cfg.GameExe
$limitFile = Join-Path $PSScriptRoot 'ram-limit.txt'      # the limit in GB the watcher applies; edited by -SetRam
$watchLog = Join-Path $PSScriptRoot 'ram-limit.log'

Add-Type -Namespace Win -Name Mem -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool CloseHandle(IntPtr h);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool SetProcessWorkingSetSizeEx(IntPtr h, IntPtr min, IntPtr max, uint flags);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessWorkingSetSizeEx(IntPtr h, out IntPtr min, out IntPtr max, out uint flags);
'@

# The game's own processes: `darner.exe play` / `run`, not the shader and pipeline workers.
function Get-Game {
    Get-CimInstance Win32_Process -Filter "Name='darner.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -notmatch '\s(warm|preload|shaders|clear-shaders|get-\w+|native-\w+)(\s|$)' }
}

# Sets (gb > 0) or lifts (gb = 0) the hard working-set cap of one process. True when Windows took it.
function Set-Limit([int]$ProcessId, [int]$Gb) {
    $h = [Win.Mem]::OpenProcess(0x0100 -bor 0x0400, $false, $ProcessId)      # SET_QUOTA | QUERY_INFORMATION
    if ($h -eq [IntPtr]::Zero) { return $false }
    try {
        if ($Gb -gt 0) {
            # min 64 MB, not enforced; max enforced (QUOTA_LIMITS_HARDWS_MIN_DISABLE | HARDWS_MAX_ENABLE)
            [Win.Mem]::SetProcessWorkingSetSizeEx($h, [IntPtr](64MB), [IntPtr]([int64]$Gb * 1GB), 0x2 -bor 0x4)
        } else {
            # no hard maximum (HARDWS_MIN_DISABLE | HARDWS_MAX_DISABLE). The soft maximum is the PC's whole
            # RAM: a small one would make Windows trim the game's memory at this call.
            $all = [int64](Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
            [Win.Mem]::SetProcessWorkingSetSizeEx($h, [IntPtr](64MB), [IntPtr]$all, 0x2 -bor 0x8)
        }
    } finally { [void][Win.Mem]::CloseHandle($h) }
}

function Get-Limit([int]$ProcessId) {
    $h = [Win.Mem]::OpenProcess(0x0400, $false, $ProcessId)
    if ($h -eq [IntPtr]::Zero) { return 'unknown' }
    try {
        $min = [IntPtr]::Zero; $max = [IntPtr]::Zero; $flags = 0
        if (-not [Win.Mem]::GetProcessWorkingSetSizeEx($h, [ref]$min, [ref]$max, [ref]$flags)) { return 'unknown' }
        if ($flags -band 0x4) { '{0:N1} GB' -f ($max.ToInt64() / 1GB) } else { 'none' }
    } finally { [void][Win.Mem]::CloseHandle($h) }
}

function Show-Status {
    $g = @(Get-Game)
    if (-not $g) { 'The game is not running.'; return }
    foreach ($p in $g) {
        $x = Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue
        if (-not $x) { continue }
        'game pid {0}: RAM in use {1:N1} GB (peak {2:N1} GB), committed {3:N1} GB, limit {4}' -f $p.ProcessId,
            ($x.WorkingSet64 / 1GB), ($x.PeakWorkingSet64 / 1GB), ($x.PrivateMemorySize64 / 1GB), (Get-Limit $p.ProcessId)
        if ($x.MainWindowTitle) { '  ' + $x.MainWindowTitle }
    }
}

if ($Status) { Show-Status; return }

if ($SetRam -ge 0) {
    Set-Content -LiteralPath $limitFile -Value $SetRam -Encoding ascii
    $g = @(Get-Game)
    if (-not $g) { "Saved: the limit will be $SetRam GB at the next start (0: none). The game is not running now."; return }
    foreach ($p in $g) { "pid $($p.ProcessId): " + $(if (Set-Limit $p.ProcessId $SetRam) { "limit now $(if ($SetRam) { "$SetRam GB" } else { 'lifted' })" } else { 'Windows refused the change' }) }
    Show-Status
    return
}

if ($Watch) {
    # Runs hidden beside the game: applies the limit in ram-limit.txt to every game process (the F1 menu's
    # restart makes a new one), again whenever the file changes, and ends a minute after the last one is gone.
    $done = @{}; $seen = $false; $quiet = 0
    "{0:HH:mm:ss} watching" -f (Get-Date) | Set-Content $watchLog
    while ($true) {
        $gb = 0; [void][int]::TryParse(("$(Get-Content -LiteralPath $limitFile -ErrorAction SilentlyContinue)").Trim(), [ref]$gb)
        $any = [bool](Get-Process darner -ErrorAction SilentlyContinue)
        foreach ($p in @(Get-Game)) {
            if ($done[$p.ProcessId] -ne $gb) {
                $ok = Set-Limit $p.ProcessId $gb
                if (-not $ok -and -not (Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue)) { continue }   # gone already
                "{0:HH:mm:ss} pid {1}: limit {2} GB {3}" -f (Get-Date), $p.ProcessId, $gb, $(if ($ok) { 'set' } else { 'REFUSED' }) | Add-Content $watchLog
                if ($ok) { $done[$p.ProcessId] = $gb }
            }
        }
        if ($any) { $seen = $true; $quiet = 0 } else { $quiet++ }
        if (($seen -and $quiet -gt 30) -or (-not $seen -and $quiet -gt 150)) { break }
        Start-Sleep 2
    }
    "{0:HH:mm:ss} ended" -f (Get-Date) | Add-Content $watchLog
    return
}

# --- play ---
if (-not (Test-Path -LiteralPath $darner)) { "No ${darner}: build it first (cargo build --release --locked -p darner --features bench-remote)."; return }
if (-not (Test-Path -LiteralPath $game)) { "No $game."; return }
if (Get-Game) { 'The game is already running. Close it first, or use -SetRam / -Status.'; return }

Set-Content -LiteralPath $limitFile -Value $RamGB -Encoding ascii
Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Watch'

# Where things are kept: the cache folder and the NVIDIA DLSS files (see kit-config.json).
$cache = if ($CacheDir) { $CacheDir } else { $origCache }
if (-not (Test-Path -LiteralPath $cache)) { [void](New-Item -ItemType Directory -Path $cache -Force) }
$env:DARNER_CACHE_DIR = $cache
# (kit) the NVIDIA files: the given -Repo's own nvidia-sdk when it has one, else StreamlineDir from kit-config.json
# (empty there: LayerDir\nvidia-sdk\Streamline\bin\x64, filled by the layer's Get-NVIDIA-DLSS.cmd)
$nvRepo = if ($Repo -and (Test-Path -LiteralPath (Join-Path $repo 'nvidia-sdk'))) { $repo } else { $origRepo }
$env:DARNER_STREAMLINE_DIR = if ($nvRepo -ne $origRepo) { Join-Path $nvRepo 'nvidia-sdk\Streamline\bin\x64' } else { $cfg.StreamlineDir }

# The settings of a run go in as environment switches, which win over F1's files and settings.ini, so the player's own
# stay as they are. The log is kept as LogsDir\darner-play-<time>.log (Classic), or by native itself (*-native.log).
if ($SeriesS) { 'REFUSED: -SeriesS is not set up in this kit.'; return }
$env:NO_COLOR = '1'   # the log without colour codes (the kit reads each line's time from its first 19 characters)
$env:DARNER_RESOLUTION = switch ($Res) { { $_ -in '2160', '4k' } { '3840x2160' } '1440' { '2560x1440' } '1080' { '1920x1080' } '720' { '1280x720' } }
$env:DARNER_UPSCALER = if ($Dlss -eq 'off') { 'off' } else { 'dlss' }
if ($Dlss -ne 'off') { $env:DARNER_UPSCALER_SCALE = $(if ($Dlss -eq 'dlaa') { 'native' } else { $Dlss }) }   # Darner calls DLAA "native"
$env:DARNER_FRAME_RATE = '1000'
$env:DARNER_FRAME_GENERATION = if ($FrameGen -ge 2) { "${FrameGen}x" } else { 'off' }
$env:DARNER_HDR = '0'
$env:DARNER_DISPLAY_MODE = 'windowed'   # both engines, whatever the player has now: a window and pad controls, as every run before
$env:DARNER_CONTROLS = 'pad'
if ($cfg.Engine -eq 'native') { $env:DARNER_MNK = '0' }   # TrueKeys counts a pad only while the game's window is in front, and leaves the kit's presses out else
if ($cfg.Engine -eq 'native' -and $Dlss -eq 'off') { $env:DARNER_PC_SCALE = '1' }   # else native draws 2/3 of the width and height; Classic draws every pixel at 2560x1440
if ($env:DARNER_STREAMLINE_DIR) { $env:DARNER_DLSS_PATH = $env:DARNER_STREAMLINE_DIR }
$sets = @($cfg.LayerSettings) + @($Set -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '^DARNER_[A-Z0-9_]+=' })
foreach ($s in $sets) { if ("$s" -match '^([A-Z0-9_]+)=(.*)$') { Set-Item -Path "Env:$($Matches[1])" -Value $Matches[2] } }
if ($sets) { "Switches: $($sets -join '  ')" }
# The numbers panel (-NoPanel of bench.ps1): Darner opens it at the start with DARNER_PERF_OVERLAY
if ($env:DARNER_PANEL -eq '1') { $env:DARNER_PERF_OVERLAY = '1' } elseif ($env:DARNER_PANEL -eq '0') { $env:DARNER_PERF_OVERLAY = '0' }
"$($cfg.Engine): resolution $env:DARNER_RESOLUTION  upscaler $env:DARNER_UPSCALER  frame generation $env:DARNER_FRAME_GENERATION  cache $cache"
$logDir = $cfg.LogsDir
if (-not (Test-Path -LiteralPath $logDir)) { [void](New-Item -ItemType Directory -Path $logDir -Force) }
$log = Join-Path $($logDir) ('darner-play-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date))
# The button presses of the start: tape-remote.py plays them through the remote block's scripted pads, its clock from the
# game's first poll of the pads. DARNER_INPUT_REPLAY names the tape for that script only; Darner does not read it.
if ($env:DARNER_INPUT_REPLAY -and $env:DARNER_REMOTE) {
    $tapeOut = [IO.Path]::ChangeExtension($log, '.tape.txt')
    Start-Process -FilePath $cfg.Python -ArgumentList "-u `"$PSScriptRoot\tape-remote.py`" `"$env:DARNER_INPUT_REPLAY`" $env:DARNER_REMOTE" -WindowStyle Hidden -RedirectStandardOutput $tapeOut -RedirectStandardError ([IO.Path]::ChangeExtension($log, '.tape.err'))
    "tape: played through the remote block ($tapeOut)"
}
Push-Location $repo
if ($cfg.Engine -eq 'native') {
    # The native program: a bare start with a Darner folder of the kit's own (native\: data, settings, logs), so the
    # player's saves and settings are not touched. settings.ini beside kit-config.json is what every run starts with.
    $title = Join-Path $cfg.DataDir '7952987A'
    [void](New-Item -ItemType Directory -Path $title -Force)
    Copy-Item -LiteralPath $cfg.Settings -Destination (Join-Path $title 'settings.ini') -Force
    $env:DARNER_ENGINE = 'native'
    $env:DARNER_GAME_DIR = Split-Path $game
    $env:DARNER_HOME = $cfg.HomeDir
    $env:DARNER_DATA_DIR = $cfg.DataDir
    $env:DARNER_NO_MODS = '1'
    Remove-Item Env:DARNER_INPUT_REPLAY -ErrorAction SilentlyContinue
    $log = [IO.Path]::ChangeExtension($log, '.console.txt')
    try { cmd /c "`"$darner`" > `"$log`" 2>&1" } finally { Pop-Location }
    return
}
$env:DARNER_ENGINE = 'classic'
try { cmd /c "`"$darner`" run `"$game`" --execute > `"$log`" 2>&1" } finally { Pop-Location }
