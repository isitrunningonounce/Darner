# The forge: reading, posting, opening a PR, reading back

Reference for the roadmap skill's steps 2, 10, 11 and 12 and for S1. What you may post or push without asking your
user, and what needs them first, is in AGENTS.md "Working unattended"; ask your user at the start whether they want to
approve more than that (for example every post or push), and follow their answer. `$KIT` is the kit's folder
(`tools\agent-kit` in your checkout); `<login>` is your user's forge login (`config.json` in the data folder).

## Reading the API

Read the API from PowerShell or Python, never `gh` (AGENTS.md "Issues and pull requests"). Python's default User-Agent
gets HTTP 403 from the forge: send one of your own, as `check_draft.py` does (`User-Agent: darner-agent-kit`).

```powershell
$API = 'https://git.gtahub.st/api/v1/repos/TrustNo1/Darner'
(Invoke-RestMethod "$API/pulls?state=open&poster=<login>&limit=50") | ForEach-Object { "#$($_.number) mergeable=$($_.mergeable) $($_.title)" }
```

The searches, the open-PR file overlap and the label list are in AGENTS.md "Before writing code" and "Labels".

- `issues/<n>/comments` ignores `limit` and `page` and returns every comment each time, so a paging loop never ends.
  Make one request, with `since=<ISO UTC>` to keep it small.
- A review's inline comments are at `pulls/<n>/reviews/<id>/comments`; `roadmap.ps1 -Feedback` prints how many there are.
- Text you save, compare or post: read it with `check_draft.py --live`, not through a shell pipe (`pitfalls.md`,
  "Reading UTF-8 text in 5.1").
- In a clean-room session, never open a PR's Files tab, a `.diff` or `.patch` URL, or a compare or commit page: they
  show old lines. The guard refuses them; the PR's text through the API is fine.

## Before any post or body edit

Run `python -I "$KIT\scripts\check_draft.py" <draft>` (with the PR number for a body edit: it adds a line diff against
the live body) and fix every problem it prints: CR, BOM, mojibake, leftover placeholders (`{{...}}`, `<commit>`, an HTML
comment, `GATES_RESULT`), a user-folder path, the PC's or the Windows user's name, an e-mail address, a missing Claude
Code line. Mojibake is easy to miss by eye.

The command comments (`claim <ID>`, `unclaim <ID>`, `queue`, `claim`, `testing`, `flagged <ID>: <reason>`) are posted
exactly as they are, with nothing added (AGENTS.md "The roadmap"), and need no check.

## Posting a comment

With your user's token, as AGENTS.md "Working unattended" shows (`Post-Darner 'issues/<n>/comments' @{ body = ... }`,
the body read from the checked file with `[IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)`). Then read it back
(the comment's id is in the answer and in its link, `#issuecomment-<id>`):

```powershell
python -I "$KIT\scripts\check_draft.py" <the posted file> --live comment:<id>     # must print "identical"
```

## Opening a PR

Build the files first, also for a short body: `pr-bodies.ps1 -Draft <notes>\<row>-pr-body.md -Out <notes>` writes
`pr-title.txt`, `pr-body-push.md` and `pr-body-final.md`, and runs `check_draft.py --pr --labels` on both bodies
(structure, title tags against the forge's labels). Without `-Details` the two bodies are the same.

`<sha>` is the head both reviews and the gates ran on. Before you push it:

```bash
git -C <worktree> rev-parse HEAD                                            # must print <sha>; if not, stop
git -C <worktree> status --porcelain --untracked-files=no                   # must print nothing: no change is left out of <sha>
git -C <worktree> log --format='%ae %ce' upstream/main..<sha> | sort -u     # only the address your user chose for commits
git -C <worktree> diff --stat upstream/main...<sha>                         # the real size (AGENTS.md "Making the change")
```

`<worktree>` is written literally (never a variable, never a `cd`).

**The AGENTS.md way (the default):** push `<sha>` to a branch of your user's fork, then open the PR with the token:
`Post-Darner 'pulls' @{ base = 'main'; head = '<login>:<branch>'; title = [IO.File]::ReadAllText('<notes>\pr-title.txt', [Text.Encoding]::UTF8).Trim(); body = [IO.File]::ReadAllText('<notes>\pr-body-final.md', [Text.Encoding]::UTF8) }`.
Without a token, give your user the compare link and the two files (AGENTS.md "Opening the pull request").

**Option: an AGit push** (no fork and no token; only if your user prefers it). From Git Bash:

```bash
git -C <worktree> push https://git.gtahub.st/TrustNo1/Darner.git <sha>:refs/for/main -o topic=<topic> \
  -o "title=$(cat <notes>/pr-title.txt)" -o "description={base64}$(base64 -w0 <notes>/pr-body-push.md)"
```

- The title comes from the file: typed into the command, backticks in it would run and `$` would expand.
- **Topic:** the task id in lower case for a row (`c12`); for a PR that isn't a row, a short name of its own. Check it
  isn't in use: no open PR of your user's has `head.label` `<login>/<topic>`. Pushing again with the same topic adds
  commits to that PR, but can't change its title or body (edit them on the PR's page).
- **A body over about 22 KB** doesn't fit: the push command must fit Windows' 32,767-character command line, and base64
  adds a third, so `pr-bodies.ps1` refuses a push body over 22,000 bytes. Put a line `<!-- DETAILS -->` in the draft where
  the bulky blocks go and pass them with `-Details`: `pr-body-push.md` gets a one-line note there, `pr-body-final.md` the
  blocks, and the PR's description is set to `pr-body-final.md` right after the push. The push body must stand alone:
  the summary table, the setup and the gates line stay in it.
- Write body files with LF only: the forge's text box turns CRLF into LF, and a read-back then differs.

**Read-back after opening** (find the PR by the pushed commit; a different commit, or none, is a stop):

```powershell
$pr = (Invoke-RestMethod "$API/pulls?state=open&poster=<login>&limit=50") | Where-Object { $_.head.sha -eq '<sha, all 40 characters>' }
$pr.number; $pr.title; ($pr.labels.name -join ', '); $pr.head.sha     # the title must be pr-title.txt's line, character for character
python -I "$KIT\scripts\check_draft.py" <notes>\pr-body-final.md --live pr:<n>     # must print "identical"
```

The bot turns title tags into labels a few minutes after opening (AGENTS.md "Labels"): look again after 5 minutes, and
fix a tag that got no label. After opening, run `roadmap.ps1 -Mine`: Mulder's "next task" note may have put your
user's name on a row, and its 24 h clock runs.

## Resuming an open PR

Fetch the PR's real head with `git fetch upstream refs/pull/<n>/head` and compare it with the local branch before any
work: the local branch may be behind. Check `state` and `merged` first: commits pushed after a merge are lost to the PR
(AGENTS.md "After it's open"). New commits go on top of that head: no rebase, so no force push. An AGit PR's topic is the
part after `<login>/` in the API's `head.label`.

## PR body

From `.github/pull_request_template.md` on `upstream/main`, keeping its headings (AGENTS.md "Opening the pull
request"); compare with the live file before use (`MSYS2_ARG_CONV_EXCL='*' git show
upstream/main:.github/pull_request_template.md`). Fill every `<...>`: markdown hides one that is left in, and
`check_draft.py` reports it. The shape the kit fills in:

```
Task: <ID>

## Research
- What larp does: ... (file:line)
- What Darner does today: ... (file:line at main <commit>)
- The difference and the plan: ...

## Contributor role (optional)
- Fluxer ID: <the user's Fluxer ID, or leave the value empty>

## What it changes
- The problem on main: ...
<the change; effect on players; defaults>

## How it was tested
- Tested revision: <head sha> (on `main` <commit>)
- Commands and results: <only commands that ran, with results>
- Changes a default: yes/no
- A/B result: <measured, or why not>
- Gates run on that revision: <see gates-baseline.md "How to report it">
- Gameplay, when relevant: <GPU, Series X or S profile, resolution, DLSS, frame generation, ray tracing; for a kit A/B, the settings of both sides>
- Shader wave sizes tested, when relevant: <32 and/or 64 lanes>
- Hardware dependence: ...
- Coverage gaps: <what wasn't tested>

## Checklist
<the template's boxes; tick only what is true>

## Checked for overlap
- [x] I searched the open pull requests for the same issue and for the files this touches.
- Related PRs: ...
- Replaces or overlaps: none found

🤖 Generated with [Claude Code](https://claude.com/claude-code)
```

- **First line:** AGENTS.md "Opening the pull request" (`Task: <ID>`, `Fixes #<n>`, or no line). A follow-up with no
  issue of its own: the problem and its cause first, then `Refs #<n>` to what invited it. Invited off the forge (in
  chat): no `Refs` line; say where in the text.
- **Title:** AGENTS.md "Labels" (exactly one `pr-` tag, `MULDER`, every area that applies). There is no licence label:
  licence rewrites use `pr-refactor`. `AMD`/`INTEL`/`NVIDIA` are GPU-maker areas, not CPU ones. `pr-bodies.ps1` checks
  every tag against the forge's labels.
