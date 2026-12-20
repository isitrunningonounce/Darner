<#
.SYNOPSIS
  Says how fresh the Darner graphify graph is, and whether to suggest an update to the user. Read-only, a few seconds.

.DESCRIPTION
  Finds the newest graphify-out\graph.json among the checkout's worktrees, reads its built_at_commit (the end of the
  file) and graphify_version (the start), and compares the commit with upstream/main as it is locally (fetch first).
  Suggests an update when the graph is older than -MaxDays, more than -MaxCommits behind, more than -MaxRsFiles Rust
  files changed since, or any of -Files changed since. It never builds or updates anything: the user decides.
  An update needs graphify 0.9.126 or newer (0.9.123 stalled on this repo). -Repo defaults to the checkout this
  kit is in.

.EXAMPLE
  & graph-check.ps1
  & graph-check.ps1 -Files crates/darner-gpu/src/list/thin.rs
  & graph-check.ps1 -SelfTest
#>
param(
    [string]$Repo = (Join-Path $PSScriptRoot '..\..\..'),
    [string[]]$Files = @(),
    [int]$MaxDays = 7,
    [int]$MaxCommits = 100,
    [int]$MaxRsFiles = 50,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$Inv = [Globalization.CultureInfo]::InvariantCulture
$MinGood = [version]'0.9.126'

function Read-FileEnds([string]$path, [int]$count) {
    $fs = [IO.File]::OpenRead($path)
    try {
        $n = [Math]::Min($count, [int]$fs.Length)
        $headBytes = New-Object byte[] $n
        [void]$fs.Read($headBytes, 0, $n)
        $fs.Seek(-$n, [IO.SeekOrigin]::End) | Out-Null
        $tailBytes = New-Object byte[] $n
        [void]$fs.Read($tailBytes, 0, $n)
        @{ Head = [Text.Encoding]::UTF8.GetString($headBytes); Tail = [Text.Encoding]::UTF8.GetString($tailBytes) }
    } finally { $fs.Dispose() }
}

function Get-GraphStamp([string]$graphJson) {
    $ends = Read-FileEnds $graphJson 4096
    $commit = $null; $ver = $null
    if ($ends.Tail -match '"built_at_commit"\s*:\s*"([0-9a-f]{7,40})"') { $commit = $Matches[1] }
    if ($ends.Head -match '"graphify_version"\s*:\s*"([0-9.]+)"') { $ver = $Matches[1] }
    @{ Commit = $commit; Version = $ver }
}

function Get-GraphVerdict([double]$ageDays, [int]$behind, [int]$rsChanged, [string[]]$rowChanged,
                          [int]$maxDays, [int]$maxBehind, [int]$maxRs) {
    $why = @()
    if ($ageDays -gt $maxDays) { $why += [string]::Format($Inv, 'older than {0} days ({1:0.0})', $maxDays, $ageDays) }
    if ($behind -gt $maxBehind) { $why += "more than $maxBehind commits behind ($behind)" }
    if ($rsChanged -gt $maxRs) { $why += "more than $maxRs Rust files changed ($rsChanged)" }
    if ($rowChanged.Count -gt 0) { $why += 'the row''s files changed since: ' + ($rowChanged -join ', ') }
    $why
}

function Get-InstalledGraphify {
    $tools = Join-Path $env:APPDATA 'uv\tools\graphifyy\Lib\site-packages'
    if (-not (Test-Path $tools)) { return $null }
    $info = Get-ChildItem $tools -Directory -Filter 'graphifyy-*.dist-info' | Select-Object -First 1
    if ($info -and $info.Name -match '^graphifyy-([0-9.]+)\.dist-info$') { return $Matches[1] }
    $null
}

if ($SelfTest) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('graph-check-' + [Guid]::NewGuid().ToString('N') + '.json')
    try {
        $pad = 'x' * 10000
        [IO.File]::WriteAllText($tmp, '{"graph":{"graphify_version":"0.9.126"},"nodes":["' + $pad + '"],"built_at_commit":"33ff92cc441cd04c5657cda07d37f7d503b35647"}')
        $st = Get-GraphStamp $tmp
        if ($st.Commit -cne '33ff92cc441cd04c5657cda07d37f7d503b35647') { throw "commit: $($st.Commit)" }
        if ($st.Version -cne '0.9.126') { throw "version: $($st.Version)" }
        if (@(Get-GraphVerdict 1.2 35 9 @() 7 100 50).Count -ne 0) { throw 'a fresh graph got reasons' }
        $r = @(Get-GraphVerdict 8 35 9 @() 7 100 50)
        if ($r.Count -ne 1 -or $r[0] -notmatch '^older than 7 days \(8\.0\)$') { throw "age: $r" }
        if (@(Get-GraphVerdict 1 101 51 @('a.rs') 7 100 50).Count -ne 3) { throw 'three reasons expected' }
        if (-not ([version]'0.9.123' -lt $MinGood)) { throw 'version compare' }
        'self-test passed'
    } finally { Remove-Item -Force $tmp -ErrorAction SilentlyContinue }
    return
}

$graphs = @()
$paths = (git -C $Repo worktree list --porcelain) | Where-Object { $_ -like 'worktree *' } | ForEach-Object { $_.Substring(9) }
foreach ($wt in $paths) {
    $gj = Join-Path $wt 'graphify-out\graph.json'
    if (Test-Path $gj) { $graphs += Get-Item $gj }
}
if ($graphs.Count -eq 0) { 'No graphify graph in any worktree of ' + $Repo + '. Build one only when the user asks.'; return }
$graph = $graphs | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
$stamp = Get-GraphStamp $graph.FullName
if (-not $stamp.Commit) { throw "no built_at_commit at the end of $($graph.FullName)" }

$main = (git -C $Repo rev-parse --short upstream/main).Trim()
$ageDays = ([DateTime]::UtcNow - $graph.LastWriteTimeUtc).TotalDays
git -C $Repo cat-file -e "$($stamp.Commit)^{commit}"
if ($LASTEXITCODE -ne 0) { throw "the graph's commit $($stamp.Commit) is not in $Repo (fetch upstream first, or the graph is from another clone), so its age can't be judged" }
$behind = [int](git -C $Repo rev-list --count "$($stamp.Commit)..upstream/main")
if ($LASTEXITCODE -ne 0) { throw "git rev-list failed for $($stamp.Commit)..upstream/main (is upstream fetched?)" }
$rsList = @(git -C $Repo diff --name-only $stamp.Commit upstream/main -- '*.rs')
$larpList = @($rsList | Where-Object { $_ -like 'reference/larp/*' })
$rowChanged = @()
foreach ($f in $Files) {
    $hit = @(git -C $Repo diff --name-only $stamp.Commit upstream/main -- $f)
    if ($hit.Count -gt 0) { $rowChanged += $f }
}
$installed = Get-InstalledGraphify

'Graph:     ' + $graph.FullName
[string]::Format($Inv, 'Built:     {0:yyyy-MM-dd HH:mm}Z at {1} (graphify {2}), {3:0.0} days ago', $graph.LastWriteTimeUtc, $stamp.Commit.Substring(0, 8), $stamp.Version, $ageDays)
"Behind:    $behind commits behind upstream/main $main; $($rsList.Count) Rust files changed ($($larpList.Count) in reference/larp)"
if ($Files.Count -gt 0) { 'Row files: ' + $(if ($rowChanged.Count) { 'changed since: ' + ($rowChanged -join ', ') } else { 'none changed since the build' }) }
$why = @(Get-GraphVerdict $ageDays $behind $rsList.Count $rowChanged $MaxDays $MaxCommits $MaxRsFiles)
if ($why.Count -eq 0) {
    "Verdict:   fresh enough (limits: $MaxDays days, $MaxCommits commits, $MaxRsFiles Rust files). Use it; grep callers anyway."
} else {
    'Verdict:   suggest an update to the user: ' + ($why -join '; ') + '.'
    if ($rowChanged.Count -gt 0 -and $why.Count -eq 1) {
        '           Only the row''s files are newer: reading them directly (and grepping callers) may be enough.'
    }
    '           Only with the user''s OK: a new worktree at upstream/main with this graphify-out copied in, then'
    '           /graphify --update in the background, with no cargo job or game run at the same time.'
    if ($installed -and ([version]$installed -lt $MinGood)) {
        "           The installed graphify is $installed; upgrade to $MinGood or newer first (0.9.123 stalled on this repo)."
    }
}
