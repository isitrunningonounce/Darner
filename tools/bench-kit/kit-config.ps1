# kit-config.ps1: reads kit-config.json (next to this file) and returns one object with every path filled in.
# Used by every PowerShell script in tools\:  $cfg = & (Join-Path $PSScriptRoot '..\kit-config.ps1')
# Edit kit-config.json, not this file. The repository ships kit-config.example.json; the first run copies it to
# kit-config.json, which holds your own paths and is never committed.
$kit = $PSScriptRoot
# Rule #1: the kit writes records, pictures and save copies next to itself, and Darner refuses pictures inside its
# source tree. So it runs from a copy outside the repository (README.md, "Set-up"), never from tools\bench-kit.
for ($d = [IO.DirectoryInfo]$kit; $d; $d = $d.Parent) {
    if (Test-Path -LiteralPath (Join-Path $d.FullName '.darner-root')) {
        throw "the bench kit is inside the Darner repository ($($d.FullName)). Copy it out first, for example: robocopy `"$kit`" C:\bench\darner-bench-kit /E (README.md, Set-up step 1)"
    }
}
$json = Join-Path $kit 'kit-config.json'
if (-not (Test-Path -LiteralPath $json)) {
    $example = Join-Path $kit 'kit-config.example.json'
    if (-not (Test-Path -LiteralPath $example)) { throw "kit-config.json not found next to $PSCommandPath" }
    Copy-Item -LiteralPath $example -Destination $json
    Write-Warning "kit-config.json made from kit-config.example.json: fill it in (README.md, Set-up step 3)"
}
$c = Get-Content -Raw -LiteralPath $json | ConvertFrom-Json
function Resolve-KitPath([string]$p) {
    if (-not $p) { return '' }
    $p = [Environment]::ExpandEnvironmentVariables($p)
    if (-not [IO.Path]::IsPathRooted($p)) { $p = [IO.Path]::Combine($kit, $p) }
    return $p
}
# -Engine of bench.ps1 (KIT_ENGINE; else "Engine" in kit-config.json, classic where an older one has none): native or classic. What
# native keeps elsewhere (its own data folder, so nobody's saves are touched) is in "Native" and wins over the same key above.
$engine = if ($env:KIT_ENGINE) { "$env:KIT_ENGINE" } elseif ($c.Engine) { "$($c.Engine)" } else { 'classic' }
if ($engine -notin 'native', 'classic') { throw "kit-config.json: Engine is '$engine'; it is native or classic" }
$dataDir = ''
$res = if ($c.Res) { "$($c.Res)" } else { '1440' }
if ($res -eq '4k') { $res = '2160' }
if ($res -notin '2160', '1440', '1080', '720') { throw "kit-config.json: Res is '$res'; it is 2160 (or 4k), 1440, 1080 or 720" }
if ($engine -eq 'native') {
    # Without these a native run would use the player's own data folder and saves: a kit-config.json from before native has none.
    $lacks = @('DataDir', 'LiveSavesDir', 'LogsDir', 'SaveBackupDir' | Where-Object { -not $c.Native.$_ })
    if ($lacks) { throw "kit-config.json: `"Native`" has no $($lacks -join ', '), so a native run would use your own saves. Copy the `"Native`" part of kit-config.example.json into it, or run with -Engine classic." }
    foreach ($p in $c.Native.PSObject.Properties) { if ($p.Name -eq 'DataDir') { $dataDir = Resolve-KitPath $p.Value } else { if ($p.Value) { $c | Add-Member -NotePropertyName $p.Name -NotePropertyValue $p.Value -Force } } }
}
$layer = Resolve-KitPath $c.LayerDir
$unset = @('GameExe', 'LayerDir', 'CacheDir' | Where-Object { "$($c.$_)" -match '^X:\\path\\to' -or -not $c.$_ })
foreach ($key in $unset) { Write-Warning "kit-config.json: set $key first (see README.md, Set-up step 3)" }
# Python: a bare command name (python, py) is kept as it is and found on PATH; only a value with \ or / is a path.
$pyCmd = if (-not $c.Python) { 'python' } elseif ("$($c.Python)" -notmatch '[\\/]') { [Environment]::ExpandEnvironmentVariables("$($c.Python)") } else { Resolve-KitPath $c.Python }
$sl = Resolve-KitPath $c.StreamlineDir
if (-not $sl -and $layer) { $sl = [IO.Path]::Combine($layer, 'nvidia-sdk\Streamline\bin\x64') }
[pscustomobject]@{
    KitDir        = $kit
    Engine        = $engine
    Exe           = $(if ($env:KIT_DARNER_EXE) { $env:KIT_DARNER_EXE } elseif ($c.Exe) { "$($c.Exe)" } else { 'target\release\darner.exe' })
    DataDir       = $dataDir
    HomeDir       = $(if ($dataDir) { Split-Path $dataDir } else { '' })   # native's Darner folder: the one the data folder is in
    Settings      = [IO.Path]::Combine($kit, 'settings.ini')
    LogFilter     = $(if ($engine -eq 'native') { '*-native.log' } else { '*play*.log' })
    ToolsDir      = [IO.Path]::Combine($kit, 'tools')
    RoutesDir     = [IO.Path]::Combine($kit, 'routes')
    SaveDir       = [IO.Path]::Combine($kit, 'save')
    GameExe       = Resolve-KitPath $c.GameExe
    LayerDir      = $layer
    CacheDir      = Resolve-KitPath $c.CacheDir
    Python        = $pyCmd
    StreamlineDir = $sl
    LiveSavesDir  = $(if ($c.LiveSavesDir) { Resolve-KitPath $c.LiveSavesDir } else { [IO.Path]::Combine($env:LOCALAPPDATA, 'darner\data\7952987A\saves') })
    LogsDir       = $(if ($c.LogsDir) { Resolve-KitPath $c.LogsDir } else { [IO.Path]::Combine($env:LOCALAPPDATA, 'darner\logs') })
    ResultsDir    = $(if ($c.ResultsDir) { Resolve-KitPath $c.ResultsDir } else { [IO.Path]::Combine($kit, 'results') })
    SaveBackupDir = $(if ($c.SaveBackupDir) { Resolve-KitPath $c.SaveBackupDir } else { [IO.Path]::Combine($kit, 'save-backups') })
    Res           = $res
    Dlss          = $(if ($c.Dlss) { "$($c.Dlss)" } else { 'quality' })
    FrameGen      = $(if ($null -ne $c.FrameGen) { [int]$c.FrameGen } else { 0 })
    LayerSettings = @($c.LayerSettings | Where-Object { $_ })
    AltLayerDir   = Resolve-KitPath $c.AltLayerDir
    AltCacheDir   = Resolve-KitPath $c.AltCacheDir
    Unset         = $unset   # the must-set keys still empty or X:\path\to placeholders (bench.ps1 refuses to start)
}
