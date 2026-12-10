# comment-body.ps1: builds the final text of a results comment (an S1 test report, a report on #693) from the
# session's draft. It puts the user's picture line in place of the one [PLACEHOLDER: ...], turns CRLF into LF (the
# forge's textarea does the same, and the byte-exact check would fail), adds the Claude Code line at the end if it
# isn't there, writes UTF-8 without BOM, and prints the size and SHA-256 to compare with the posted copy. ASCII only.
#
#   .\comment-body.ps1 -Draft <notes>\comment-614.md -Picture 'I compared ...: they look the same.' -Out <notes>\comment-614-final.md
#   .\comment-body.ps1 -SelfTest
[CmdletBinding()]
param(
    [string]$Draft,
    [string]$Picture,
    [string]$Out,
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$utf8 = New-Object System.Text.UTF8Encoding($false)
$claude = [string][char]0xD83E + [char]0xDD16 + ' Generated with [Claude Code](https://claude.com/claude-code)'

function Get-CommentBody([string]$text, [string]$line) {
    $body = $text -replace "`r`n", "`n"
    $holes = [regex]::Matches($body, '\[PLACEHOLDER:[^\]]*\]')
    if ($line) {
        if ($holes.Count -ne 1) { throw "expected exactly one [PLACEHOLDER: ...], found $($holes.Count)" }
        $body = $body.Replace($holes[0].Value, $line)
    } elseif ($holes.Count) {
        throw "the draft still has $($holes.Count) [PLACEHOLDER: ...]; pass -Picture"
    }
    $body = $body.TrimEnd()
    # Either attribution line counts (check_draft.py accepts both); the usual one is added only when the last line is neither.
    $lastLine = ($body -split "`n")[-1]
    if (-not ($lastLine.Contains('Generated with [Claude Code]') -or $lastLine.Contains('Written with AI assistance (Claude Code)'))) { $body += "`n`n" + $claude }
    return $body + "`n"
}

if ($SelfTest) {
    $fails = 0
    $check = { param($name, $ok) if ($ok) { "ok   $name" } else { "FAIL $name"; $script:fails++ } }
    $b = Get-CommentBody "A`r`n**The picture.** [PLACEHOLDER: the user's line]`r`n" 'They look the same.'
    & $check 'placeholder replaced' ($b.Contains('**The picture.** They look the same.') -and -not $b.Contains('PLACEHOLDER'))
    & $check 'CRLF turned into LF' (-not $b.Contains("`r"))
    & $check 'Claude line added once at the end' ($b.EndsWith($claude + "`n") -and ([regex]::Matches($b, [regex]::Escape($claude)).Count -eq 1))
    $again = Get-CommentBody $b ''
    & $check 'running it again changes nothing' ($again -ceq $b)
    $other = Get-CommentBody "A`n`nWritten with AI assistance (Claude Code).`n" ''
    & $check 'the other attribution line is left as the only one' ($other -ceq "A`n`nWritten with AI assistance (Claude Code).`n")
    $threw = $false; try { $null = Get-CommentBody 'x [PLACEHOLDER: a]' '' } catch { $threw = $true }
    & $check 'refuses a placeholder left without -Picture' $threw
    $threw = $false; try { $null = Get-CommentBody 'x [PLACEHOLDER: a] [PLACEHOLDER: b]' 'y' } catch { $threw = $true }
    & $check 'refuses two placeholders' $threw
    if ($fails) { "$fails failed"; exit 1 } else { 'all passed'; exit 0 }
}

if (-not $Draft -or -not $Out) { throw 'pass -Draft and -Out (or -SelfTest)' }
$body = Get-CommentBody ([IO.File]::ReadAllText($Draft, $utf8)) $Picture
[IO.File]::WriteAllText($Out, $body, $utf8)
$hash = (Get-FileHash -LiteralPath $Out -Algorithm SHA256).Hash
Write-Output ('{0}: {1} bytes, SHA-256 {2}' -f $Out, $utf8.GetByteCount($body), $hash)
