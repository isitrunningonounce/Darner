# Self-check for cleanroom_guard.py: builds a scratch tree in %TEMP%, feeds sample hook JSON on stdin, checks exit codes.
# Run: python -I test_cleanroom_guard.py   (writes only under %TEMP%\darner-cleanroom-test-*, removed afterwards)
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HOOK = [sys.executable, '-I', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'cleanroom_guard.py')]


def put(t, rel, text='x\n'):
    p = os.path.join(t, *rel.split('/'))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, 'w', encoding='utf-8', newline='') as f:
        f.write(text)
    return p


def build(t):
    """The scratch tree: a main checkout with old copies, a clean-room worktree, a run folder, a plain and a bad checkout."""
    main_dir = os.path.join(t, 'Darner')
    room = os.path.join(main_dir, '.claude', 'worktrees', 'room')
    os.makedirs(os.path.join(main_dir, '.git'))
    put(t, 'Darner/crates/darner-loader/src/console_insn.rs', 'old\n')
    put(t, 'Darner/crates/darner-loader/src/console_insn_decode.rs', 'old\n')
    put(t, 'Darner/reference/larp/crates/x.rs')
    put(t, 'Darner/crates/darner-gpu/a.rs')
    put(t, 'Darner/.claude/worktrees/room/.git', 'gitdir: elsewhere\n')
    put(t, 'Darner/.claude/worktrees/room/.cleanroom', '\r\n'.join([
        '# a licence-rewrite clean room',
        'never reference/larp/',
        'rewrite crates/darner-loader/src/console_insn*.rs',
        'ref 698ab79e',
    ]))
    put(t, 'Darner/.claude/worktrees/room/crates/darner-loader/src/console_insn.rs', 'new\n')
    put(t, 'Darner/.claude/worktrees/room/reference/larp/crates/x.rs')
    put(t, 'Darner/.claude/worktrees/room/crates/darner-gpu/a.rs')
    put(t, 'runs/src-main/crates/darner-loader/src/console_insn.rs', 'old\n')
    put(t, 'plain/.git/HEAD')
    put(t, 'plain/x.txt')
    put(t, 'bad/.git/HEAD')
    put(t, 'bad/.cleanroom', 'forbid everything\n')
    put(t, 'bad/y.txt')
    put(t, 'Darner/crates/darner-loader/src/other.rs', 'old\n')
    put(t, 'Darner/README.md')
    put(t, 'Darner/.claude/worktrees/room/NOTES.md')
    put(t, 'sp ace/room/.git', 'gitdir: elsewhere\n')
    put(t, 'sp ace/room/.cleanroom', 'rewrite crates/x.rs\n')
    put(t, 'sp ace/room/a.txt')
    # For the $env: cases; the hook inherits this process's environment.
    os.environ['DARNER_CRT_OUTSIDE'] = os.path.join(t, 'plain')
    os.environ['DARNER_CRT_MAIN'] = main_dir
    os.environ.pop('DARNER_CRT_NOT_SET', None)
    return {'T': t, 'MAIN': main_dir, 'ROOM': room, 'SRC': os.path.join(main_dir, 'crates', 'darner-loader', 'src'),
            'SPACED': os.path.join(t, 'sp ace', 'room')}


def bash_path(p):
    return re.sub(r'^([A-Za-z]):', lambda m: '/' + m.group(1).lower(), p.replace('\\', '/'))


def call(hook, tool, tool_input, cwd, session):
    payload = json.dumps({'session_id': session, 'cwd': cwd, 'tool_name': tool, 'tool_input': tool_input, 'hook_event_name': 'PreToolUse'})
    r = subprocess.run(hook, input=payload.encode('utf-8'), capture_output=True)
    return r.returncode, r.stderr.decode('utf-8', 'replace').strip()


def cases(d):
    """[expect, name, tool, input, cwd or None (the room), session or None (a fresh one)]."""
    t, main_dir, room, src, spaced = d['T'], d['MAIN'], d['ROOM'], d['SRC'], d['SPACED']
    j = os.path.join
    m, plain = main_dir.replace('\\', '/'), j(t, 'plain')

    def b(c):
        return ['Bash', {'command': c}]

    def p(c):
        return ['PowerShell', {'command': c}]
    rows = [
        ['allow', 'no .cleanroom anywhere', ['Read', {'file_path': j(plain, 'x.txt')}], plain],
        ['allow', "Read this worktree's rewritten file", ['Read', {'file_path': j(room, 'crates', 'darner-loader', 'src', 'console_insn.rs')}]],
        ['allow', 'Read another file in the room', ['Read', {'file_path': j(room, 'crates', 'darner-gpu', 'a.rs')}]],
        ['allow', 'cat the rewritten file, relative', b('cat crates/darner-loader/src/console_insn.rs')],
        ['allow', 'PowerShell Get-Content with backslashes', p('Get-Content crates\\darner-loader\\src\\console_insn.rs')],
        ['allow', 'git diff --stat', b('git diff --stat upstream/main...HEAD')],
        ['allow', 'git add + commit the new file', b('git add crates/darner-loader/src/console_insn.rs && git commit -m "x"')],
        ['allow', 'git log --oneline', b('git log --oneline -5')],
        ['allow', 'git diff with a narrow pathspec', b('git diff upstream/main...HEAD -- crates/darner-gpu')],
        ['allow', 'git diff that excludes the room paths', b("git diff upstream/main...HEAD -- . ':!reference/larp' ':!crates/darner-loader/src'")],
        ['allow', 'Grep a narrow folder', ['Grep', {'pattern': 'x', 'path': j(room, 'crates', 'darner-gpu')}]],
        ['allow', "Grep the rewritten file's folder in the room", ['Grep', {'pattern': 'x', 'path': j(room, 'crates', 'darner-loader', 'src')}]],
        ['allow', 'Grep the room with larp excluded', ['Grep', {'pattern': 'x', 'path': room, 'glob': '!reference/larp/**'}]],
        ['allow', 'rg in a narrow folder', b('rg foo crates/darner-gpu')],
        ['allow', 'rg with larp excluded', b("rg foo -g '!reference/larp/**'")],
        ['allow', 'grep -rn with --exclude-dir', b('grep -rn foo --exclude-dir=larp .')],
        ['allow', 'Glob all .rs (names only)', ['Glob', {'pattern': '**/*.rs', 'path': room}]],
        ['allow', 'git restore --staged', b('git restore --staged crates/darner-gpu/a.rs')],
        ['allow', 'git show <rev>:<path> of an allowed file', b('git show upstream/main:AGENTS.md')],
        ['allow', 'git -C another checkout merge, from the room', b('git -C %s merge --ff-only upstream/main' % bash_path(m))],
        ['allow', 'git pull after cd to another checkout', b('cd %s && git pull --ff-only' % bash_path(m))],
        ['allow', 'PowerShell git -C quoted gate folder merge, from the room', p("git -C '%s' merge --no-edit abc123" % plain)],
        ['deny', 'git -C $G merge (a shell variable) counts as the room', b('G=%s; git -C $G merge --no-edit abc123' % bash_path(plain))],
        ['deny', 'PowerShell git -C $g checkout (a variable) counts as the room', p("$g = '%s'; git -C $g checkout --detach abc123" % plain)],

        ['deny', 'Read larp in the room', ['Read', {'file_path': j(room, 'reference', 'larp', 'crates', 'x.rs')}]],
        ['deny', "Read the main checkout's old copy", ['Read', {'file_path': j(src, 'console_insn.rs')}]],
        ['deny', 'Read the old copy, upper case and backslashes', ['Read', {'file_path': j(main_dir, 'CRATES', 'Darner-Loader', 'SRC', 'Console_Insn.RS')}]],
        ['deny', 'cat the old copy with a /c/ path', b('cat %s/crates/darner-loader/src/console_insn.rs' % bash_path(m))],
        ['deny', 'cat the old copy through ..', b('cat ../../../crates/darner-loader/src/console_insn.rs')],
        ['deny', 'cat the decode file (wildcard entry) elsewhere', b('type "%s\\crates\\darner-loader\\src\\console_insn_decode.rs"' % main_dir)],
        ['deny', 'git show ref:path', b('git show upstream/main:crates/darner-loader/src/console_insn.rs')],
        ['deny', 'git log -p on the path', b('git log -p -- crates/darner-loader/src/console_insn.rs')],
        ['deny', 'git blame on the path', b('git blame crates/darner-loader/src/console_insn.rs')],
        ['deny', 'git diff without a pathspec', b('git diff upstream/main...HEAD')],
        ['deny', 'git show of a commit', b('git show 1234abcd')],
        ['deny', 'git diff -- . (covers everything)', b('git diff upstream/main -- .')],
        ['deny', 'git show of the forbidden ref, even --stat', b('git show 698ab79e --stat')],
        ['deny', 'the forbidden ref as a longer hash', b('git log --oneline 698ab79e1f2e')],
        ['deny', 'git checkout of the old file', b('git checkout upstream/main -- crates/darner-loader/src/console_insn.rs')],
        ['deny', 'git merge', b('git merge upstream/main')],
        ['deny', 'git show <rev>:<never path>', b('git show upstream/main:reference/larp/crates/x.rs')],
        ['deny', 'git show of two revs, one without a path', b('git show upstream/main:AGENTS.md 1234abcd')],
        ['deny', 'pathless git diff in another checkout (history is shared)', b('git -C %s diff upstream/main' % bash_path(m))],
        ['deny', 'git -C elsewhere log -p', b('git -C ../../.. log -p')],
        ['deny', 'git cat-file -p', b('git cat-file -p abc123')],
        ['deny', 'Grep the whole room', ['Grep', {'pattern': 'x', 'path': room}]],
        ['deny', 'Grep with no path (cwd = room)', ['Grep', {'pattern': 'x'}]],
        ['deny', 'Grep the main checkout', ['Grep', {'pattern': 'x', 'path': j(main_dir, 'crates')}]],
        ['deny', 'Grep a run folder that holds a checkout', ['Grep', {'pattern': 'x', 'path': j(t, 'runs')}]],
        ['deny', 'Grep glob naming larp', ['Grep', {'pattern': 'x', 'path': room, 'glob': 'reference/larp/**'}]],
        ['deny', 'Glob inside larp', ['Glob', {'pattern': '*.rs', 'path': j(room, 'reference', 'larp')}]],
        ['deny', 'rg over the room', b('rg foo')],
        ['deny', 'grep -rn over the room', b('grep -rn foo .')],
        ['deny', 'git grep', b('git grep foo')],
        ['deny', 'rg over a run folder', b('rg foo %s' % bash_path(j(t, 'runs')))],
        ['deny', 'PowerShell recursive Select-String', p('Get-ChildItem -Recurse -Filter *.rs | Select-String foo')],
        ['allow', 'PowerShell recursive listing of an $env: folder outside the checkouts', p("$f = Get-ChildItem (Join-Path $env:DARNER_CRT_OUTSIDE 'x') -Recurse -File; ($f | Measure-Object Length -Sum).Sum")],
        ['allow', 'cmd-style %VAR% folder outside the checkouts', p('Get-ChildItem %DARNER_CRT_OUTSIDE% -Recurse | Measure-Object')],
        ['deny', 'PowerShell recursive listing of an $env: folder holding the old copy', p('Get-ChildItem ${env:DARNER_CRT_MAIN} -Recurse | Select-String foo')],
        ['deny', 'an unknown $env: name still counts as the cwd', p('Get-ChildItem $env:DARNER_CRT_NOT_SET -Recurse | Select-String foo')],
        ['deny', 'cd elsewhere then cat', b('cd ../../.. && cat crates/darner-loader/src/console_insn.rs')],
        ['deny', 'PowerShell reads larp', p('Get-Content reference\\larp\\crates\\x.rs')],
        ['deny', 'unparsable .cleanroom refuses', ['Read', {'file_path': j(t, 'bad', 'y.txt')}], j(t, 'bad')],

        # The folder that holds the old file, in another checkout.
        ['deny', "Grep the other checkout's folder that holds the old file", ['Grep', {'pattern': 'x', 'path': src}]],
        ['deny', 'rg on that folder', b('rg foo %s/crates/darner-loader/src' % bash_path(m))],
        # git forms that print whole patches.
        ['deny', "git diff -- '*.rs' (a glob pathspec)", b("git diff upstream/main...HEAD -- '*.rs'")],
        ['deny', 'git diff -- :/ (the top pathspec)', b('git diff upstream/main...HEAD -- :/')],
        ['deny', 'git diff with only an exclusion', b("git diff upstream/main...HEAD -- ':!Cargo.lock'")],
        ['deny', 'git log -p with only an exclusion', b("git log -p -- ':!docs'")],
        ['deny', 'git diff -S (pickaxe) is not -s', b('git diff -S foo upstream/main...HEAD')],
        ['deny', 'git diff -- crates/*/src/*.rs', b("git diff upstream/main...HEAD -- 'crates/*/src/*.rs'")],
        ['allow', 'git diff --stat with only an exclusion', b("git diff --stat upstream/main...HEAD -- ':!docs'")],
        ['allow', "git diff -- 'crates/darner-gpu/*.rs' (a glob in another folder)", b("git diff upstream/main...HEAD -- 'crates/darner-gpu/*.rs'")],
        ['allow', 'PowerShell Measure-Object -Sum is not a pickaxe', p('git diff --stat upstream/main...HEAD | Measure-Object -Sum')],
        # Paths that aren't written out in full.
        ['deny', 'grep (not -r) with a shell glob on the other checkout', b('grep -n foo %s/crates/darner-loader/src/*.rs' % bash_path(m))],
        ['deny', 'cat with a shell glob on the other checkout', b('cat %s/crates/darner-loader/src/console_*' % bash_path(m))],
        ['deny', 'PowerShell Select-String -Path with a wildcard', p('Select-String -Path %s\\*.rs -Pattern foo' % src)],
        ['deny', 'a variable in front: cat $M/crates/...', b('M=%s; cat $M/crates/darner-loader/src/console_insn.rs' % bash_path(m))],
        ['deny', 'PowerShell Join-Path $main and the relative path', p("Get-Content (Join-Path $main 'crates\\darner-loader\\src\\console_insn.rs')")],
        ['deny', "cd to the other checkout's crate, then a partial path", b('cd %s/crates/darner-loader && cat src/console_insn.rs' % bash_path(m))],
        ['deny', 'bash -c "cd elsewhere && cat"', b('bash -c "cd %s && cat crates/darner-loader/src/console_insn.rs"' % bash_path(m))],
        ['deny', 'a listing of the other folder piped to Select-String', p('Get-ChildItem %s | Select-String foo' % src)],
        ['deny', 'a session that was in the room, now in the other src folder: a bare file name', b('cat console_insn.rs'), src, 'primed'],
        ['deny', 'the same session: grep -n foo *.rs', b('grep -n foo *.rs'), src, 'primed'],
        ['deny', 'the same session: a bare listing piped to Select-String', p('Get-ChildItem | Select-String foo'), src, 'primed'],
        ['allow', 'the same session: ls *.md in the main checkout', b('ls *.md'), main_dir, 'primed'],
        ['allow', 'ls *.md in the room', b('ls *.md')],
        ['allow', "grep with a glob on the room's own folder", b('grep -n fn crates/darner-loader/src/*.rs')],
        ['allow', "git add with a glob on the room's own folder", b('git add crates/darner-loader/src/*.rs')],
        ['allow', "rg -g '*.rs' in a narrow folder", b("rg foo -g '*.rs' crates/darner-gpu")],
        ['allow', 'a listing of a narrow folder piped to Select-String', p('Get-ChildItem crates\\darner-gpu | Select-String foo')],
        ['allow', "wc -l on the room's own new file", b('wc -l crates/darner-loader/src/console_insn.rs')],
        # Quoted -C, shorter refs, the canary, diff views.
        ['deny', 'git -C "a folder with a space" merge, into that room', b('git -C "%s" merge --no-edit abc123' % bash_path(spaced)), plain, 'spaced'],
        ['deny', 'the forbidden ref, shorter', b('git log --oneline 698ab79')],
        ['deny', 'the canary', b('echo cleanroom-canary')],
        ['deny', 'the forge diff of a PR', b('curl -s https://git.gtahub.st/TrustNo1/Darner/pulls/801.diff')],
        ['deny', 'the forge patch of a PR, PowerShell', p('Invoke-RestMethod https://git.gtahub.st/TrustNo1/Darner/pulls/801.patch')],
        ['deny', "a PR's Files tab", b('curl -s https://git.gtahub.st/TrustNo1/Darner/pulls/801/files')],
        ['deny', 'WebFetch of a diff', ['WebFetch', {'url': 'https://git.gtahub.st/TrustNo1/Darner/pulls/801.diff', 'prompt': 'x'}]],
        ['deny', "the browser on a PR's Files tab", ['mcp__claude-in-chrome__navigate', {'url': 'https://git.gtahub.st/TrustNo1/Darner/pulls/801/files', 'tabId': 1}]],
        ['deny', 'WebFetch of the old file by URL', ['WebFetch', {'url': 'https://git.gtahub.st/TrustNo1/Darner/raw/branch/main/crates/darner-loader/src/console_insn.rs', 'prompt': 'x'}]],
        ['allow', "the API's JSON of a PR", b('curl -s https://git.gtahub.st/api/v1/repos/TrustNo1/Darner/pulls/801')],
        ['allow', "the API's file list of a PR (names, no patch)", b('curl -s https://git.gtahub.st/api/v1/repos/TrustNo1/Darner/pulls/801/files')],
        ['allow', "the browser on a PR's conversation", ['mcp__claude-in-chrome__navigate', {'url': 'https://git.gtahub.st/TrustNo1/Darner/pulls/801', 'tabId': 1}]],
    ]
    return [r + [None] * (5 - len(r)) for r in rows]


def priming(d):
    """Sessions that touched a room earlier and now work elsewhere: [tool, input, cwd, session]."""
    return [['Read', {'file_path': os.path.join(d['ROOM'], 'crates', 'darner-gpu', 'a.rs')}, d['ROOM'], 'primed'],
            ['Read', {'file_path': os.path.join(d['SPACED'], 'a.txt')}, d['SPACED'], 'spaced']]


def main():
    t = tempfile.mkdtemp(prefix='darner-cleanroom-test-')
    used = ['sticky-session', 'fresh-session', 'primed', 'spaced']
    all_cases, fails = [], 0
    try:
        d = build(t)
        n = [0]

        def run(tool, tool_input, cwd=None, session=None):
            if not session:
                n[0] += 1
                session = 't%d' % n[0]
                used.append(session)
            return call(HOOK, tool, tool_input, cwd or d['ROOM'], session)
        for tool, tool_input, cwd, session in priming(d):
            run(tool, tool_input, cwd, session)
        all_cases = cases(d)
        fails = 0
        for expect, name, (tool, tool_input), cwd, session in all_cases:
            code, err = run(tool, tool_input, cwd, session)
            got = 'deny' if code == 2 else 'allow' if code == 0 else 'exit %s' % code
            ok = got == expect
            fails += not ok
            detail = '\n       -> %s: %s' % (got, err) if not ok or os.environ.get('VERBOSE') else ''
            print('%s %s %s%s' % ('ok  ' if ok else 'FAIL', expect.ljust(5), name, detail))

        # Sticky: once a session touched the room, a later call from elsewhere is still checked.
        old = os.path.join(d['SRC'], 'console_insn.rs')
        a = run('Read', {'file_path': os.path.join(d['ROOM'], 'crates', 'darner-gpu', 'a.rs')}, d['ROOM'], 'sticky-session')[0]
        b = run('Read', {'file_path': old}, os.path.join(t, 'plain'), 'sticky-session')[0]
        c = run('Read', {'file_path': old}, os.path.join(t, 'plain'), 'fresh-session')[0]
        sticky_ok = a == 0 and b == 2 and c == 0
        fails += not sticky_ok
        print('%s sticky: room read %s, later old-copy read from elsewhere %s (want 2), other session %s (want 0)' % ('ok  ' if sticky_ok else 'FAIL', a, b, c))

        # A variable as the write target: the refusal says to write the folder literally, not to ask the user.
        code, err = run('Bash', {'command': 'G=%s; git -C $G merge --no-edit abc123' % bash_path(os.path.join(t, 'plain'))})
        var_ok = code == 2 and 'write the folder literally' in err
        fails += not var_ok
        print('%s variable target message: %s' % ('ok  ' if var_ok else 'FAIL', err[:140]))

        # Speed of the common case: no .cleanroom.
        t0 = time.time()
        for _ in range(10):
            run('Bash', {'command': 'git status'}, os.path.join(t, 'plain'))
        print('no-cleanroom call: %.0f ms each (python start included)' % ((time.time() - t0) * 100))
    finally:
        shutil.rmtree(t, ignore_errors=True)
        tmp = (os.environ.get('TEMP') or os.environ.get('TMP')) if os.name == 'nt' else None   # where the guard keeps it
        sticky = os.path.join(tmp or tempfile.gettempdir(), 'darner-cleanroom')
        for sid in used:
            try:
                os.remove(os.path.join(sticky, sid))
            except OSError:
                pass   # none
    total = len(all_cases) + 2
    print('%d FAILED of %d' % (fails, total) if fails else 'all %d passed' % total)
    sys.exit(1 if fails else 0)


if __name__ == '__main__':
    main()
