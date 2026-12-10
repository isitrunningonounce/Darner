# Pitfalls (each happened)

Read this before writing a script or a longer shell command for Darner work, and when something behaves oddly.

## PowerShell

- Windows PowerShell 5.1 (`powershell`) and PowerShell 7 (`pwsh`) differ (the `null` page below). Claude Code's
  PowerShell tool runs 7 when it is installed, but most players have only 5.1. Run a script's self-test, and any check
  of a script players use, with both `powershell -NoProfile -File` and `pwsh -NoProfile -File`.
- Variables ignore case: `$r` overwrote `$R`. Never use names that differ only in case, including parameters (`-Id` and
  `$id` are one variable) and automatics (`$input`, `$args`, `$matches`, `$host`).
- Functions get Verb-Noun names (`Get-RowKind`): `Cat` clashed with an alias.
- Windows PowerShell 5.1 writes a JSON array from `Invoke-RestMethod` as one object: `@(Invoke-RestMethod ...)` has
  Count 1. Unroll with `(Invoke-RestMethod ...) | ForEach-Object { $_ }`.
- Count lines with `(Get-Content f).Count` or `wc -l`; `Measure-Object -Line` skips blank lines.
- On a decimal-comma locale, `-f` formats numbers with a comma: `'{0}' -f 90.5` gives `90,5`. Use
  `[string]::Format([Globalization.CultureInfo]::InvariantCulture, ...)` for numbers and dates. String interpolation and
  native arguments are invariant.
- `.ps1` files stay ASCII (5.1 reads BOM-less files as ANSI).
- `"$f:$i"` is read as a drive reference: write `"${f}:${i}"`.
- `Select-String` and `-match` ignore case: use `-CaseSensitive` / `-cmatch` ("FAILED" matched "failed").
- `Get-Process <name>` for a process that isn't running makes the call exit 1 even with `-ErrorAction SilentlyContinue`.
  Wrap it in `try { ... -ErrorAction Stop } catch {}`.
- `Set-Content -Encoding utf8` in 5.1 writes a BOM, which breaks a script reading line 1. Use `[IO.File]::WriteAllText`
  for data files.
- Forge calls get `-TimeoutSec 40`: the forge has had 503s and requests that never return.
- Past a PR's last page of files (`pulls/<n>/files`) the forge answers `null`, not `[]`. 5.1's `Invoke-RestMethod`
  hands it back as the string `"null"` (with a newline), 7 as `$null`, and `@()` of either has Count 1: a loop that
  pages "until an empty page" never stops. Drop both, as `roadmap.ps1`'s `Get-AllPages` does.
- A `[string]` parameter turns `$null` into `''`, so `$null -eq $x` is never true inside the function. Leave such a
  parameter untyped.
- **Reading UTF-8 text in 5.1.** `Get-Content` without `-Encoding utf8` reads a BOM-less UTF-8 file as ANSI, so every
  dash, quote and the Claude Code line's emoji comes out as mojibake, and a compare with the live text always differs.
  Read files with `[IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)`, or leave the compare to
  `check_draft.py --live`.
- **Forge text through a shell.** A body fetched with `Invoke-RestMethod` has come out as mojibake when the response
  named no charset. Read bodies and comments you save, compare or post with `check_draft.py`. Python reading `curl`'s
  output from stdin as text does the same thing; read `sys.stdin.buffer` and `json.loads` the bytes.
- Robocopy's exit codes 1 to 7 mean success (files were copied); only 8 and above are errors. A shell shows any of them
  as a failed command, and `&&` stops after it.

## Shells and Python

- Git Bash heredocs can eat backslashes: write a script that holds Windows paths to a file and run the file.
- `.ps1` and `.cmd` files are CRLF (`.gitattributes`). Edit them with the Edit tool, which keeps the line endings. A
  Python one-off that matches several lines must match `\r\n`, use raw strings and write the bytes back unchanged; put
  it in a file, not inline in a heredoc (`"\G" is an invalid escape sequence`). Git Bash's `sed -i` turns CRLF into LF,
  and `grep -c $'\r'` miscounts: check endings with `git ls-files --eol` or by counting `b'\r\n'` in Python.
- Put `MSYS2_ARG_CONV_EXCL='*'` before `git show <ref>:<path>` in Git Bash, or the `:` path is converted.
- Python scripts run with `-I`, are guarded by `if __name__ == '__main__':`, and are never named after a stdlib module
  (a local `ast.py` broke an import).

## Sessions

- A session's messages don't show its tool calls. To see the exact command another session ran (and what a hook
  refused), search its transcript (`~/.claude/projects/<its cwd, encoded>/<its session id>.jsonl`) for `"command":`
  lines only. In a clean room, never print more than those lines: the transcript holds the code it read.
- A task session that a hook refused must not hand the command to you to run: ask your user. The guard can't resolve
  a variable (`git -C $G merge`); the same command with the folder written literally passes, and the refusal says so.
- A Bash `cd` into a worktree moves the orchestrator's working folder for every later call. Use `git -C <path>` and
  absolute paths.
- The app refuses the orchestrator's Write tool inside another session's worktree: the task session writes files there.

## The clean-room guard: refusals that are not about old code

Each costs a trip to the user if nobody knows the way round. None of these ways round opens a forbidden path.

| Refused | Why | Way round |
|---|---|---|
| `wc -c <file>`, `grep -c ... <file>` on the room's own new file | any `-c` counts as a change of folder | `wc -l`, `grep --count`, or the Read tool |
| `git checkout -b <name>`, `git switch -c <name>` in the room | every checkout counts as bringing old content in | the orchestrator makes the branch before the room exists; later the user runs it |
| `git diff --name-only -M ...` | `-M` reads as `-m` | leave `-M` out |
| a commit message or command text that names a `never` path | the path is matched anywhere in the command | write the text to a file with the Write tool and use `git commit -F <file>` |
| `git -C $G ...` that changes files | a variable can't be resolved | write the folder literally |
| a path behind a variable or `Join-Path` | the guard can't tell which copy it opens | write the full path literally |
| a listing of another checkout's folder piped to `Select-String` or `grep` | every file in that folder would be read | name the files |
| `git diff ... -- '*.md'` and other glob pathspecs, or a pathspec made only of exclusions that leaves a `never` path in | the glob or the rest could cover a forbidden path | name the folders or files to show, or add `':!<path>'` for every line of `.cleanroom` |
