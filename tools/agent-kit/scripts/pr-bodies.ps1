<#
.SYNOPSIS
  Builds a Darner PR's title, push body and full body from the draft, and prints their SHA-256.

.DESCRIPTION
  The draft (the subsession's <row>-pr-body.md): line 1 "Title: <title>", a line "---", then the body.
  With -Details, the body holds one line "<!-- DETAILS -->": the full body gets the details file there,
  the push body gets a one-line note instead (an AGit description must fit Windows' command line).
  Writes pr-title.txt, pr-body-push.md and pr-body-final.md (UTF-8, no BOM, LF) into -Out.

.EXAMPLE
  & pr-bodies.ps1 -Draft <notes>\d3-pr-body.md -Details <notes>\ab-details.md -Out <notes>
  & pr-bodies.ps1 -SelfTest
#>
param(
    [string]$Draft,
    [string]$Details,
    [string]$Out,
    [string]$PushNote = 'The full outputs are added below right after this PR opens (too long for the push).',
    [int]$MaxPushBytes = 22000,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$Marker = '<!-- DETAILS -->'
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Read-TextLf([string]$path) {
    ([IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)) -replace "`r`n", "`n"
}

function Get-TextHash([string]$path) {
    (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
}

function Split-Draft([string]$text) {
    $lines = $text -split "`n"
    if ($lines[0] -notmatch '^Title: (.+)$') { throw "line 1 of the draft must be 'Title: <title>'" }
    $title = $Matches[1].Trim()
    $sep = -1
    for ($i = 1; $i -lt $lines.Count; $i++) { if ($lines[$i] -ceq '---') { $sep = $i; break } }
    if ($sep -lt 0) { throw "the draft has no '---' line after the title" }
    if ($sep -ge $lines.Count - 1) { throw "the draft has no body after its '---' line" }
    $body = ($lines[($sep + 1)..($lines.Count - 1)] -join "`n").Trim("`n")
    if (-not $body.Trim()) { throw "the draft has no body after its '---' line" }
    @{ Title = $title; Body = $body }
}

function Build-Bodies([string]$body, $detailsText, [string]$note) {
    # $detailsText stays untyped: a [string] parameter turns $null into '' and hides "no details file".
    $count = ([regex]::Matches($body, '(?m)^' + [regex]::Escape($Marker) + '$')).Count
    if ($null -eq $detailsText) {
        if ($count -ne 0) { throw "the draft has '$Marker' but no -Details file was given" }
        return @{ Push = $body; Final = $body }
    }
    if ($count -ne 1) { throw "the draft must hold exactly one '$Marker' line when -Details is given (found $count)" }
    $rx = '(?m)^' + [regex]::Escape($Marker) + '$'
    $push = [regex]::Replace($body, $rx, { param($m) $note })
    $final = [regex]::Replace($body, $rx, { param($m) $detailsText.Trim("`n") })
    @{ Push = $push; Final = $final }
}

function Write-TextLf([string]$path, [string]$text) {
    [IO.File]::WriteAllText($path, $text, $Utf8NoBom)
}

function Invoke-PrBodies([string]$draftPath, [string]$detailsPath, [string]$outDir, [string]$note, [int]$maxPush) {
    $parts = Split-Draft (Read-TextLf $draftPath)
    $detailsText = $null
    if ($detailsPath) { $detailsText = Read-TextLf $detailsPath }
    $bodies = Build-Bodies $parts.Body $detailsText $note
    $pushBytes = $Utf8NoBom.GetByteCount($bodies.Push)
    if ($pushBytes -gt $maxPush) {
        throw "the push body is $pushBytes bytes, over ${maxPush}: move more into the details file"
    }
    $files = [ordered]@{
        'pr-title.txt'     = $parts.Title
        'pr-body-push.md'  = $bodies.Push + "`n"
        'pr-body-final.md' = $bodies.Final + "`n"
    }
    foreach ($name in $files.Keys) {
        $p = Join-Path $outDir $name
        Write-TextLf $p $files[$name]
        '{0,-18} {1,8} bytes  SHA-256 {2}' -f $name, (Get-Item $p).Length, (Get-TextHash $p)
    }
}

if ($SelfTest) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('pr-bodies-test-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-TextLf "$tmp\draft.md" "Title: [pr-fix][MULDER] x`r`n`r`n---`r`n`r`nTask: X1`r`n`r`nA`r`n$Marker`r`nB`r`n"
        Write-TextLf "$tmp\details.md" "<details>D</details>`r`n"
        Invoke-PrBodies "$tmp\draft.md" "$tmp\details.md" $tmp 'NOTE' 22000 | Out-Null
        $title = [IO.File]::ReadAllText("$tmp\pr-title.txt")
        $push = [IO.File]::ReadAllText("$tmp\pr-body-push.md")
        $final = [IO.File]::ReadAllText("$tmp\pr-body-final.md")
        if ($title -cne '[pr-fix][MULDER] x') { throw "title: '$title'" }
        if ($push -cne "Task: X1`n`nA`nNOTE`nB`n") { throw "push body: '$push'" }
        if ($final -cne "Task: X1`n`nA`n<details>D</details>`nB`n") { throw "final body: '$final'" }
        $failed = $false
        try { Invoke-PrBodies "$tmp\draft.md" $null $tmp 'NOTE' 22000 | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw 'a marker without -Details must fail' }
        $failed = $false
        try { Invoke-PrBodies "$tmp\draft.md" "$tmp\details.md" $tmp 'NOTE' 5 | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw 'a push body over the limit must fail' }
        Write-TextLf "$tmp\empty.md" "Title: x`n---`n"
        $failed = $false
        try { Invoke-PrBodies "$tmp\empty.md" $null $tmp 'NOTE' 22000 | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw 'a draft with no body must fail' }
        'self-test passed'
    } finally {
        Remove-Item -Recurse -Force $tmp
    }
    return
}

if (-not $Draft -or -not $Out) { throw 'give -Draft and -Out (and -Details for bulky blocks), or -SelfTest' }
Invoke-PrBodies $Draft $Details $Out $PushNote $MaxPushBytes
# The draft checks on what will be posted: encoding, placeholders, personal data, the body's structure, the title's tags.
$checker = Join-Path $PSScriptRoot 'check_draft.py'
$bad = 0
foreach ($name in 'pr-body-push.md', 'pr-body-final.md') {
    & python -I $checker (Join-Path $Out $name) --pr --title (Join-Path $Out 'pr-title.txt') --labels
    if ($LASTEXITCODE -ne 0) { $bad++ }
}
if ($bad) { "check_draft.py found problems in $bad of the 2 bodies (or could not reach the forge): fix the draft and run this again"; exit 1 }
