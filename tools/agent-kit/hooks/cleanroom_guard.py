# cleanroom-guard: PreToolUse hook on Read, Grep, Glob, Bash, PowerShell, WebFetch and the browsers' navigate tools.
#
# A worktree whose root holds a `.cleanroom` file is a clean room. Each line is `<kind> <value>` (# starts a comment):
#   never   <path>  never opened: in this worktree, in any other checkout or copy, in git history
#   rewrite <path>  being rewritten here: this worktree's copy (the new code) may be read; every other copy, and every
#                   git command that could print or restore its old lines (show, diff, log -p, blame, checkout...), is refused
#   ref     <ref>   a commit, branch or tag whose content is refused (any command that names it)
# Paths are relative to the worktree root (`never` also takes absolute ones), with / or \, * and ** wildcards, any case.
#
# A session is in the clean room when its cwd or a target path is inside such a worktree, and from then on for the rest
# of the session (remembered per session_id in %TEMP%\darner-cleanroom), as long as the .cleanroom file exists.
# Refusals exit 2 with the reason on stderr. No .cleanroom: exit 0 at once. A .cleanroom that can't be parsed refuses.
# Input that isn't JSON: exit 0 (no call to judge). A bug in the guard refuses only where a clean room is in play.
# A command holding the word cleanroom-canary is always refused in a room: a session runs it once to see the guard is on.
#
# The regexes are written as in JavaScript and compiled by js_re(), so `\s`, `$` and `.` match exactly as they did in
# the guard's first version (Node); test_cleanroom_guard.py holds its checks. Python 3.8 or newer, stdlib only.
#
# shortcut: Bash/PowerShell matching is heuristic (tokens and regexes, no shell parser). It refuses broadly and can
# still miss a command built to hide a path (a variable holding the whole path, eval, a script file, a copy made
# elsewhere first); the brief's clean-room rules still apply.
import json
import os
import re
import sys

NAME = 'a-z0-9_.-'   # characters of a path segment; anything else is a boundary
WS_CLASS = r'\t\n\x0b\x0c\r \xa0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff'   # JavaScript's \s
WS_CHARS = '\t\n\x0b\x0c\r \xa0\u1680' + ''.join(chr(c) for c in range(0x2000, 0x200b)) + '\u2028\u2029\u202f\u205f\u3000\ufeff'


def js_re(src, flags=''):
    """A JavaScript regex source (no u/y/m flags) as a Python pattern that matches the same strings."""
    out, i, in_class = [], 0, False
    while i < len(src):
        ch = src[i]
        if ch == '\\':
            nxt = src[i + 1]
            if nxt == 's':
                out.append(WS_CLASS if in_class else '[' + WS_CLASS + ']')
            elif nxt == 'S':
                if in_class:
                    raise ValueError('\\S inside a class')
                out.append('[^' + WS_CLASS + ']')
            else:
                out.append(ch + nxt)
            i += 2
            continue
        if in_class:
            if ch == ']':
                in_class = False
            elif ch in '[&|~':   # literal in a JavaScript class; Python would warn of a nested set or a set operation
                ch = '\\' + ch
        elif ch == '[':
            in_class = True
            if src[i + 1:i + 2] == '^':
                out.append('[^')
                i += 2
                continue
        elif ch == '$':
            ch = r'\Z'
        elif ch == '.' and 's' not in flags:
            ch = '[^\n\r\u2028\u2029]'
        out.append(ch)
        i += 1
    return re.compile(''.join(out), re.ASCII | (re.I if 'i' in flags else 0) | (re.S if 's' in flags else 0))


def truthy(v):
    return not (v is None or v is False or v == '' or (isinstance(v, (int, float)) and not isinstance(v, bool) and (v == 0 or v != v)))


def jsstr(v):   # String(v) as JavaScript writes it
    if isinstance(v, str):
        return v
    if v is None:
        return 'null'
    if isinstance(v, bool):
        return 'true' if v else 'false'
    if isinstance(v, float) and v.is_integer() and abs(v) < 1e21:
        return str(int(v))
    if isinstance(v, list):
        return ','.join('' if x is None else jsstr(x) for x in v)
    if isinstance(v, dict):
        return '[object Object]'
    return str(v)


def trim(s):   # String.prototype.trim: a TypeError on anything that isn't a string, as there
    if not isinstance(s, str):
        raise TypeError('trim of a non-string')
    return s.strip(WS_CHARS)


def js_len(s):   # a string's length in UTF-16 code units, as JavaScript counts it
    return len(s) + sum(1 for ch in s if ord(ch) > 0xFFFF)


def get(o, k):
    return o.get(k) if isinstance(o, dict) else None


def tmpdir():   # Node's os.tmpdir()
    if os.name == 'nt':
        p = os.environ.get('TEMP') or os.environ.get('TMP') or ((os.environ.get('SystemRoot') or os.environ.get('windir') or '') + '\\temp')
        return p[:-1] if len(p) > 1 and p.endswith('\\') and not p.endswith(':\\') else p
    p = os.environ.get('TMPDIR') or os.environ.get('TMP') or os.environ.get('TEMP') or '/tmp'
    return p[:-1] if len(p) > 1 and p.endswith('/') else p


STICKY = os.path.join(tmpdir(), 'darner-cleanroom')
ESC = js_re(r'[.*+?^${}()|[\]\\]')


def esc(s):
    return ESC.sub(lambda m: '\\' + m.group(0), s)


def glob_re(g):
    return ''.join('.*' if t == '**' else '[^/]*' if t == '*' else esc(t) for t in re.split(r'(\*\*|\*)', g))


def under(p, d):
    return p == d or p.startswith(d if d.endswith('/') else d + '/')


def last_index_of(s, ch, frm):   # String.prototype.lastIndexOf for one character
    pos = min(max(frm, 0), len(s))
    return s.rfind(ch, 0, pos + 1)


def search_at(rx, s):
    m = rx.search(s)
    return m.start() if m else -1


QUOTES = js_re(r'''^["']+|["']+$''')
GITBASH = js_re(r'^\/([a-z])(\/|$)')
SLASHES = js_re(r'\/{2,}')


def norm_path(p):
    s = QUOTES.sub('', trim(jsstr(p))).replace('\\', '/').lower()
    s = SLASHES.sub('/', GITBASH.sub(lambda m: m.group(1) + ':/', s, count=1))   # Git Bash /c/x -> c:/x
    return re.sub(r'/+\Z', '', s) if js_len(s) > 3 else s


def resolve(base, p):   # Node's path.resolve(base, p)
    r = os.path.join(base, p)
    if not os.path.isabs(r):
        r = os.path.join(os.getcwd(), r)
    return os.path.normpath(r)


def abs_path(p, base):
    return norm_path(resolve(norm_path(base), norm_path(p) or '.'))


def exists(p):
    try:
        return os.path.exists(p)
    except (OSError, ValueError):
        return False


def is_dir(p):
    try:
        return os.path.isdir(p)
    except (OSError, ValueError):
        return False


def git_top(p):   # the nearest folder at or above p that has .git (a folder or a worktree's file)
    d, i = p, 0
    while d and i < 64:
        if exists(os.path.join(d, '.git')):
            return norm_path(d)
        up = os.path.dirname(d)
        if up == d:
            return None
        d = up
        i += 1
    return None


class Entry:
    def __init__(self, kind, value, root):
        p = re.sub(r'\A\./', '', norm_path(value))
        self.is_abs = bool(re.match(r'[a-z]:/', p))
        if not self.is_abs:
            p = re.sub(r'\A/+', '', p)
        if not p or p == '.':
            raise ValueError('empty path in "%s %s"' % (kind, value))
        if self.is_abs and kind == 'rewrite':
            raise ValueError('"rewrite" takes a path inside the worktree: %s' % value)
        segs = p.split('/')
        k = next((i for i, s in enumerate(segs) if '*' in s), -1)
        self.kind, self.p = kind, p
        self.stat = '/'.join(segs if k < 0 else segs[:k])
        self.home = self.stat if self.is_abs else ('%s/%s' % (root, self.stat) if self.stat else root)   # this worktree's copy (or the folder holding it)
        self.re = js_re('(^|[^%s])%s(?=$|[^%s])' % (NAME, glob_re(p), NAME))


LINE = js_re(r'^(never|rewrite|ref)\s+(\S.*)$', 'i')
COMMENT = js_re(r'#.*')


def load(root):
    entries, refs = [], []
    with open(os.path.join(root, '.cleanroom'), 'rb') as f:
        text = f.read().decode('utf-8', 'replace')
    for i, raw in enumerate(re.split(r'\r?\n', re.sub(r'\A\ufeff', '', text))):
        line = trim(COMMENT.sub('', raw, count=1))
        if not line:
            continue
        m = LINE.search(line)
        if not m:
            raise ValueError('line %d is not "never|rewrite|ref <value>": %s' % (i + 1, trim(raw)))
        if m.group(1).lower() == 'ref':
            refs.append(trim(m.group(2)).lower())
        else:
            entries.append(Entry(m.group(1).lower(), trim(m.group(2)), root))
    return {'root': root, 'entries': entries, 'refs': refs}


# --- which clean rooms apply to this call -----------------------------------------------------------------------
def sticky_file(sid):
    return os.path.join(STICKY, re.sub(r'[^a-zA-Z0-9-]', lambda m: '_' * js_len(m.group(0)), jsstr(sid))) if truthy(sid) else None


def find_rooms(candidates, sid):
    roots = {}
    for c in candidates:
        top = git_top(c)
        if top and exists(os.path.join(top, '.cleanroom')):
            roots[top] = True
    f = sticky_file(sid)
    known = []
    try:
        with open(f, 'rb') as fh:
            known = [x for x in fh.read().decode('utf-8', 'replace').split('\n') if x]
    except Exception:
        pass   # none yet
    fresh = [r for r in roots if r not in known]
    if f and fresh:
        try:
            os.makedirs(STICKY, exist_ok=True)
            with open(f, 'ab') as fh:
                fh.write(('\n'.join(fresh) + '\n').encode('utf-8'))
        except Exception:
            pass   # best effort
    for r in known:
        if exists(os.path.join(r, '.cleanroom')):
            roots[r] = True
    return list(roots)


# --- what a path or a search root may open -------------------------------------------------------------------------
def path_reason(a, e, r):   # a: an absolute path the call opens
    if not e.re.search(a):
        return None
    if e.kind == 'never':
        return '%s is under "never %s"' % (a, e.p)
    if not under(a, r):
        return '%s is another copy of "rewrite %s"; only %s\'s copy may be read' % (a, e.p, r)
    return None


SKIP_DIRS = js_re(r'^(\.git|target|node_modules)$', 'i')


def real_dir(x):   # a folder as Node's readdir withFileTypes sees it: a junction or a link is not one
    try:
        return x.is_dir(follow_symlinks=False) and not getattr(x.stat(follow_symlinks=False), 'st_file_attributes', 0) & 0x400
    except OSError:
        return False


def subdirs(d):
    try:
        with os.scandir(d) as it:
            return [os.path.join(d, x.name) for x in it if real_dir(x) and not SKIP_DIRS.search(x.name)]
    except Exception:
        return []


def holds_copy(s, e):   # s is outside the room: does a search from s reach a copy of e?
    segs = e.stat.split('/')
    for k in range(len(segs), 0, -1):   # s inside a checkout: <checkout>/crates, or the file's own folder (k = all)
        if s.endswith('/' + '/'.join(segs[:k])) and exists(os.path.join(s, *segs[k:])):
            return True
    level = [s]   # s holding checkouts up to two folders down, e.g. a run folder with src-main
    depth = 0
    while depth < 3 and level:
        if any(exists(os.path.join(d, e.stat)) for d in level):
            return True
        level = [x for d in level for x in subdirs(d)][:5000]
        depth += 1
    return False


def search_reason(s, e, r):   # s: the root of a recursive search
    if e.re.search(s):
        return path_reason(s, e, r)
    if e.is_abs:
        hit = under(e.stat, s)
    elif under(s, r):
        hit = e.kind == 'never' and under(e.home, s)
    else:
        hit = under(r, s) or holds_copy(s, e)   # an ancestor of the room also holds the checkout around it
    if not hit:
        return None
    return 'a search from %s reaches %s"%s %s"' % (s, '' if e.kind == 'never' else 'another copy of ', e.kind, e.p)


def excluded(e, excl, git_excl, cwd):
    for v in excl:
        g = glob_re(js_re(r'(\/\*\*|\/\*|\/)+$').sub('', js_re(r'^(\.\/|\*\*\/|\/)+').sub('', v, count=1), count=1))
        if g and js_re('(^|/)%s(/|$)' % g).search(e.p):
            return True
    for v in git_excl:
        if under(e.home, abs_path(js_re(r'(\/\*\*|\/\*|\/)+$').sub('', v, count=1), cwd)):
            return True
    return False


def expand_glob(pattern, limit=2000):
    """A wildcard path as the files it matches now. None: it has ** or matches too many, so the caller treats its
    folder as a search root."""
    segs = pattern.split('/')
    level = [segs[0]]
    try:
        for seg in segs[1:]:
            if not seg:
                continue
            if '**' in seg:
                return None
            if not re.search(r'[*?]', seg):
                level = ['%s/%s' % (d, seg) for d in level]
                continue
            rx = js_re('^' + ''.join('.*' if t == '*' else '.' if t == '?' else esc(t) for t in re.split(r'(\*|\?)', seg)) + '$')
            nxt = []
            for d in level:
                try:
                    names = os.listdir(d + '/')
                except Exception:
                    continue
                nxt += ['%s/%s' % (d, n.lower()) for n in names if rx.search(n.lower())]
                if len(nxt) > limit:
                    return None
            level = nxt
    except Exception:
        return None
    return level


# Web views that print a change as a diff: a clean room's old lines can be in them. The API's JSON for a PR is fine.
DIFF_EXT = js_re(r'\.(diff|patch)(?=$|[?#])')


def url_reason(u):
    diff_view = DIFF_EXT.search(u) or '/compare/' in u or (
        '/api/v1/' not in u and (js_re(r'\/pulls\/\d+\/files').search(u) or js_re(r'\/commit\/[0-9a-f]{7,}').search(u)))
    if not diff_view:
        return None
    return '%s is a diff view and can show a clean room\'s old lines; read the PR\'s text through the API (pulls/<n>, issues/<n>/comments) instead' % u


# --- commands ------------------------------------------------------------------------------------------------------
MOVES = js_re(r'''(^|[\s;&|("'])(cd|pushd|popd|set-location|push-location|sl)(\s|$)|\s(-c|--git-dir|--work-tree)[\s=]''')
JOINS = js_re(r'join-path|::combine|path\.join|resolve-path')
READS = js_re(r'(^|[\s;&|(])(select-string|sls|findstr|e?grep|rg|get-content|gc|cat|type|head|tail|sed|awk|more|less|xargs|foreach-object|foreach)(\.exe)?(\s|$)|%\s*\{')
LISTING_PIPED = js_re(r'(^|[\s;&|(])(get-childitem|gci|ls|dir)(\s[^|]*)?\|')
RECURSIVE = [js_re(x) for x in [
    r'(^|[\s;&|(/])rg(\.exe)?\s',
    r'(^|[\s;&|(/])e?grep(\.exe)?\s([^|;&]*\s)?(-[a-z]*r[a-z]*(\s|$)|--recursive|--directories=recurse|-d\s*recurse)',
    r'(^|[\s;&|(/])git(\.exe)?\s[^|;&]*\bgrep(\s|$)',
    r'(^|[\s;&|(/])findstr(\.exe)?\s([^|;&]*\s)?\/s(\s|$)',
    r'(get-childitem|gci|(^|[\s;&|(])(dir|ls))\s([^|]*\s)?-r(ecurse)?(\s|$)[^|]*\|',   # a recursive listing piped on
    r'(^|[\s;&|(])xargs\s|\s-exec(dir)?\s',
]]
CONTENT = js_re(r'^(diff|show|log|whatchanged|format-patch|difftool|range-diff|archive|cat-file|blame|annotate)$')
WRITES = js_re(r'^(checkout|switch|restore|merge|rebase|cherry-pick|revert|am|apply|pull)$')
NAMES_ONLY = js_re(r'\s(--stat\S*|--shortstat|--numstat|--dirstat\S*|--name-only|--name-status|-s|--no-patch|--quiet|--raw|--summary|--compact-summary)(?=\s|$)')
PATCH = js_re(r'\s(-p|-u|--patch\S*|-l\S*|--cc|-c|-m|--full-diff|--word-diff\S*|--color-words\S*)(?=\s|$)')
GIT_CALL = js_re(r'''(?:^|[\s&(/])git(?:\.exe)?((?:\s+(?:-c\s+(?:"[^"]*"|'[^']*'|\S+)|--[a-z-]+(?:=\S+)?|-[a-z]))*)\s+([a-z][a-z-]*)(.*)$''', 's')
GIT_DIR = js_re(r'''-c\s+("[^"=]*"|'[^'=]*'|[^\s=]+)(?=\s|$)''')
CD_ARG = js_re(r'''(?:^|[\s;&|("'])(?:cd|pushd|set-location|push-location|sl)\s+(\S+)''')
CD_RAW = js_re(r'(?:^|[\s;&|(])(?:cd|pushd|set-location|push-location|sl)\s+(\S+)')
CD_OR_C = js_re(r'(?:^|[\s;&|(])(?:cd|pushd|set-location|push-location|sl)\s+(\S+)|\s-c\s+(\S+)')
WS = js_re(r'\s+')


def git_calls(c):
    out = []
    for seg in js_re(r'&&|\|\||[;|\n]').split(c):
        m = GIT_CALL.search(seg)
        if not m:
            continue
        sub, rest = m.group(2), ' ' + m.group(3) + ' '
        if sub == 'stash':
            s2 = js_re(r'^\s*([a-z]+)').search(rest)
            sub = 'stash %s' % ((s2.group(1) if s2 else None) or 'push')
        dd = search_at(js_re(r'\s--(?=\s)'), rest)
        pathspecs = [] if dd < 0 else [x for x in WS.split(rest[dd + 3:]) if x]
        flags = rest if dd < 0 else rest[:dd + 1]
        # git show <rev>:<path> (every argument in that form): judge it by its paths. A drive letter (c:) is not a rev.
        args = [t for t in WS.split(flags) if t and not t.startswith('-')]
        if sub == 'show' and dd < 0 and args and all(js_re(r'^[^:]{2,}:').search(t) for t in args):
            pathspecs = [t[t.index(':') + 1:] for t in args]
        dm = GIT_DIR.search(m.group(1) or '')   # git -C <dir> (not -c key=value)
        content = writes = False
        if sub in ('log', 'whatchanged', 'stash show'):
            content = bool(PATCH.search(flags))
        elif CONTENT.search(sub):
            content = not (sub == 'cat-file' and js_re(r'\s-[tse](\s|$)').search(flags)) and not (
                js_re(r'^(diff|show|format-patch|range-diff)$').search(sub) and NAMES_ONLY.search(flags) and not PATCH.search(flags))
        if WRITES.search(sub) or sub in ('stash pop', 'stash apply'):
            writes = not (sub == 'restore' and js_re(r'\s--staged(\s|$)').search(flags) and not js_re(r'\s(--source\S*|-s|--worktree|-w)(\s|$)').search(flags))
        if sub == 'reset':
            writes = bool(js_re(r'\s--(hard|merge|keep)(\s|$)').search(flags))
        out.append({'sub': sub, 'content': content, 'writes': writes, 'pathspecs': pathspecs,
                    'dir': dm.group(1) if dm else None, 'always_content': sub == 'cat-file' and content})
    return out


# $env:NAME, ${env:NAME} and %NAME% as the shell would expand them, so a search root like
# (Join-Path $env:LOCALAPPDATA 'darner\cache') is seen as that folder, not as the cwd. Unknown names stay as written.
def env_value(name):
    for k in os.environ:
        if k.lower() == name.lower():
            return os.environ[k]
    return None


ENV_PS = js_re(r'\$\{env:([a-z_][a-z0-9_]*)\}|\$env:([a-z_][a-z0-9_]*)', 'i')
ENV_CMD = js_re(r'%([a-z_][a-z0-9_]*)%', 'i')


def expand_env(s):
    def ps(m):
        v = env_value(m.group(1) or m.group(2))
        return m.group(0) if v is None else v

    def cmd(m):
        v = env_value(m.group(1))
        return m.group(0) if v is None else v
    return ENV_CMD.sub(cmd, ENV_PS.sub(ps, jsstr(s)))


DRIVE_SLASH = js_re(r'''(^|[\s"'=(])\/([a-z])\/''')
TOKENS = js_re(r'''[\s"'|;&<>(),`]+''')


def drive_paths(s):   # lower case, / for \, and Git Bash's /c/ as c:/
    return DRIVE_SLASH.sub(lambda m: m.group(1) + m.group(2) + ':/', s.replace('\\', '/').lower())


def command_reason(cmd, cwd, room):
    root, entries, refs = room['root'], room['entries'], room['refs']
    # -S and -G (pickaxe) print whole patches; lower-cased they would read as -s (no patch).
    picked = js_re(r'(\s)-[SG]').sub(lambda m: m.group(1) + '--pickaxe ', cmd) if js_re(r'(^|[\s;&|(/])git(\.exe)?\s', 'i').search(cmd) else cmd
    c = ' ' + drive_paths(expand_env(picked)) + ' '
    if 'cleanroom-canary' in c:
        return 'canary: the guard is on for this session (this refusal is the expected answer)'
    c = js_re(r'''(\s)(-g|--glob|--iglob|--exclude-dir|--exclude|-exclude)(?:\s+|=)["']?''').sub(lambda m: m.group(1) + m.group(2) + '=', c)
    toks = [t for t in TOKENS.split(c) if t]
    excl, git_excl = [], []
    for t in toks:
        m = js_re(r'^(?:--exclude-dir|--exclude|-exclude)=(.+)$').search(t)
        if m:
            excl.append(m.group(1))
            continue
        m = js_re(r'^(?:-g|--glob|--iglob)=!(.+)$').search(t)
        if m:
            excl.append(m.group(1))
            continue
        m = js_re(r'^:(?:!|\^|\([^)]*exclude[^)]*\))(.+)$').search(t)
        if m:
            git_excl.append(m.group(1))
    # the text without exclusions, for "does the command name a path"
    cx = js_re(r'''(\s)(?:(?:--exclude-dir|--exclude|-exclude)=\S+|(?:-g|--glob|--iglob)=!\S+|["']?:(?:!|\^|\([^)]*exclude[^)]*\))\S+)''').sub(lambda m: m.group(1), c)

    for r in refs:
        hexa = bool(js_re(r'^[0-9a-f]{4,40}$').search(r))
        if js_re('(^|[^a-z0-9_-])%s%s(?=$|[^a-z0-9_-])' % (esc(r), '[0-9a-f]*' if hexa else '')).search(c):
            return 'it names the forbidden ref "%s"' % r
        if hexa:
            for m in js_re(r'(?<![a-z0-9_-])[0-9a-f]{7,40}(?![a-z0-9_-])').finditer(c):
                if r.startswith(m.group(0)):
                    return 'it names the forbidden ref "%s" (as %s)' % (r, m.group(0))

    git = git_calls(c)
    moves = bool(MOVES.search(c))
    for e in entries:
        pos = 0
        while True:   # the JavaScript exec loop: from where the last match ended, one further after an empty one
            m = e.re.search(cx, pos)
            if not m:
                break
            if e.kind == 'never':
                return 'it names "never %s"' % e.p
            bad = next((x for x in git if (x['content'] and x['sub'] != 'grep') or x['writes']), None)
            if bad:
                return '"git %s" could print or restore old lines of "rewrite %s"; read this worktree\'s file instead' % (bad['sub'], e.p)
            if moves:
                return 'it names "rewrite %s" and changes folder, so the guard can\'t tell which copy it opens' % e.p
            start = m.start() + len(m.group(1))
            tok_start = 0
            for ch in ' \t\n"\'=(,;|&<>`':
                tok_start = max(tok_start, last_index_of(cx, ch, start - 1) + 1)
            prefix = cx[tok_start:start]
            if re.search(r'[$%`]', prefix) or (not re.match(r'[a-z]:/', prefix) and JOINS.search(cx)):
                return 'it names "rewrite %s" behind a variable or a joined path, so the guard can\'t tell which copy it opens; write the full path literally' % e.p
            if ':' in re.sub(r'\A[a-z]:/', '', prefix):
                return '"%s%s" reads a copy from git history' % (prefix, e.p)
            a = abs_path(prefix + m.group(0)[len(m.group(1)):], cwd)
            if not under(a, root):
                return '%s is another copy of "rewrite %s"; only %s\'s copy may be read' % (a, e.p, root)
            pos = m.end() + (1 if m.end() == m.start() else 0)

    for m in js_re(r'''https?:\/\/[^\s"'<>|;)]+''').finditer(c):
        why = url_reason(m.group(0))
        if why:
            return why

    # Paths the command names without the whole entry in them: relative to where it runs, or through a wildcard.
    bases = [norm_path(cwd)]
    for m in CD_ARG.finditer(c):
        bases.append(abs_path(m.group(1), bases[-1]))
    reads, recursive = bool(READS.search(c)), any(x.search(c) for x in RECURSIVE)
    glob_dirs = []

    def other_copy(a, how):
        for e in entries:
            why = path_reason(a, e, root)
            if why:
                return '%s (%s)' % (why, how)
        return None
    for t0 in toks[:80]:
        if js_re(r'^(--exclude-dir|--exclude|-exclude)=|^(-g|--glob|--iglob)=!').search(t0):
            continue
        t = (t0[t0.index('=') + 1:] if '=' in t0 else '') if t0.startswith('-') else t0
        if not t or not js_re(r'^[a-z0-9_.~:/*?+@-]+$').search(t) or js_re(r':\/\/|^:').search(t):
            continue   # not a plain path (a variable, a URL, pathspec magic)
        for base in dict.fromkeys(bases):
            a = abs_path(t, base)
            if not re.search(r'[*?]', a):
                why = other_copy(a, '"%s" from %s' % (t, base))
                if why:
                    return why
                continue
            found = expand_glob(a)
            if found is not None:
                for p in found:
                    why = other_copy(p, '"%s" from %s matches it' % (t, base))
                    if why:
                        return why
                    if is_dir(p):
                        glob_dirs.append(p)
            elif reads or recursive:
                d = js_re(r'\/$').sub('', js_re(r'[^/]*$').sub('', a[:search_at(re.compile(r'[*?]'), a)], count=1), count=1) or a[:3]
                for e in entries:
                    if excluded(e, excl, git_excl, cwd):
                        continue
                    why = search_reason(d, e, root)
                    if why:
                        return '%s (through "%s"); name the files or a narrower folder' % (why, t)
    if reads and LISTING_PIPED.search(c):   # a plain listing piped into a command that reads: every file right in those folders
        named = [p for t in toks if not t.startswith('-') and js_re(r'^[a-z0-9_.~:/-]+$').search(t) for p in (abs_path(t, b) for b in bases) if is_dir(p)]
        for d in list(dict.fromkeys([bases[-1]] + named))[:20]:
            try:
                names = os.listdir(d + '/')[:5000]
            except Exception:
                names = []   # unreadable
            for n in names:
                why = other_copy('%s/%s' % (d, n.lower()), 'a listing of %s is piped to a command that reads files' % d)
                if why:
                    return why

    if any(x.search(c) for x in RECURSIVE):
        cds = [m.group(1) or m.group(2) for m in CD_OR_C.finditer(c)]
        dirs = [p for p in (abs_path(t, cwd) for t in toks if not t.startswith('-') and '=' not in t and '*' not in t
                            and js_re(r'^[a-z0-9_.~:/-]+$').search(t)) if is_dir(p)]
        roots = list(dict.fromkeys(dirs + [abs_path(d, cwd) for d in cds] + glob_dirs))
        if not roots:
            roots.append(norm_path(cwd))
        git_grep = any(x['sub'] == 'grep' for x in git)
        for s in roots:
            for e in entries:
                if excluded(e, excl, git_excl, cwd):
                    continue
                why = search_reason(s, e, root)
                if why:
                    return '%s; exclude it (rg -g \'!%s/**\', grep --exclude-dir, git \':!%s\') or search a narrower folder' % (why, e.p, e.p)
                if git_grep and e.kind == 'rewrite' and (under(e.home, s) or e.re.search(s)):
                    return 'git grep from %s could read old versions of "rewrite %s"; use rg on this worktree\'s files' % (s, e.p)

    cd_raw = [m.group(1) for m in CD_RAW.finditer(c)]
    for x in git:
        # Writes matter only inside the room (history is shared, so the content rules below apply everywhere).
        tok = x['dir'] or (cd_raw[-1] if cd_raw else None)
        where = abs_path(tok, cwd) if tok else norm_path(cwd)
        if x['writes'] and under(where, root):
            # An unresolved $X or %X% reads as a folder under the cwd: still refused, but say how to get it right.
            if re.search(r'[$%]', tok or ''):
                return '"git %s" goes to %s, a variable the guard can\'t resolve, so it counts as the clean room; write the folder literally (outside the room, git may write)' % (x['sub'], tok)
            return '"git %s" can bring old content into the clean room; ask the user to run it' % x['sub']
        if not x['content'] or x['sub'] in ('blame', 'annotate', 'grep'):
            continue
        if x['always_content']:
            return '"git %s" can print any old blob; it is refused in the clean room' % x['sub']
        if not x['pathspecs']:
            return '"git %s" without a pathspec prints whole changes, deleted lines included; use --stat or --name-only, or add -- <paths> that leave out the clean room\'s paths' % x['sub']
        for e in entries:
            if excluded(e, excl, git_excl, cwd):
                continue
            # Exclusions were weighed above. ":/x" and ":(magic)x" are x from the top; no positive spec left means ".".
            pos_specs = [re.sub(r'\A:/', '', js_re(r'^:\([^)]*\)').sub('', s, count=1)) for s in (QUOTES.sub('', s) for s in x['pathspecs'])
                         if not js_re(r'^:(!|\^|\([^)]*exclude[^)]*\))').search(s)]
            for spec in pos_specs or ['.']:
                rel = re.sub(r'\A\./', '', norm_path(spec))
                wild = bool(re.search(r'[*?[]', rel))   # a glob pathspec is judged by its folder part
                dir_part = js_re(r'\/$').sub('', js_re(r'[^/]*$').sub('', rel[:search_at(re.compile(r'[*?[]'), rel)], count=1), count=1) if wild else rel
                rel_hit = not re.match(r'[a-z]:/', rel) and (dir_part in ('', '.') or under(e.stat, dir_part) or (wild and under(dir_part, e.stat)) or e.re.search(rel))
                p = abs_path(spec, cwd)
                if rel_hit or under(e.home, p) or e.re.search(p):
                    return '"git %s -- %s" covers "%s %s"' % (x['sub'], spec, e.kind, e.p)
    return None


def reason_for(tool, ti, cwd, room):
    root, entries = room['root'], room['entries']
    if tool == 'Read':
        a = abs_path(get(ti, 'file_path') if truthy(get(ti, 'file_path')) else '', cwd)
        for e in entries:
            why = path_reason(a, e, root)
            if why:
                return why
        return None
    if tool in ('Grep', 'Glob'):
        glob = get(ti, 'glob') if truthy(get(ti, 'glob')) else ''
        pattern = (get(ti, 'pattern') if truthy(get(ti, 'pattern')) else '') if tool == 'Glob' else ''
        s = abs_path(get(ti, 'path') if truthy(get(ti, 'path')) else '.', cwd)
        text = norm_path('%s %s' % (jsstr(glob), jsstr(pattern)))
        neg = [norm_path(trim(get(ti, 'glob'))[1:])] if trim(glob).startswith('!') else []
        for e in entries:
            if e.kind == 'never' and not neg and e.re.search(text):
                return 'its glob names "never %s"' % e.p
            if tool == 'Glob':   # names only
                if e.kind == 'never' and e.re.search(s):
                    return path_reason(s, e, root)
                continue
            if excluded(e, neg, [], cwd):
                continue
            why = path_reason(s, e, root) if exists(s) and os.path.isfile(s) else search_reason(s, e, root)
            if why:
                return '%s; pass a narrower path, or glob \'!%s/**\'' % (why, e.p)
        return None
    if tool in ('Bash', 'PowerShell'):
        return command_reason(jsstr(get(ti, 'command')) if truthy(get(ti, 'command')) else '', cwd, room)
    if tool == 'WebFetch' or js_re(r'navigate$|browser_batch$').search(jsstr(tool)):
        for m in js_re(r'''https?:\/\/[^\s"'<>\\]+''').finditer(json.dumps(ti, ensure_ascii=False, separators=(',', ':')).lower()):
            u = m.group(0)
            why = url_reason(u)
            if why:
                return why
            plain = u
            if not js_re(r'%(?![0-9a-f]{2})', 'i').search(u):   # decodeURIComponent throws on a stray %: keep it as written
                try:
                    plain = re.sub(r'(%[0-9a-fA-F]{2})+', lambda q: bytes.fromhex(q.group(0).replace('%', '')).decode('utf-8'), u)
                except UnicodeDecodeError:
                    plain = u
            for e in entries:
                if e.re.search(plain.replace('\\', '/')):
                    return 'its URL names "%s %s"' % (e.kind, e.p)
    return None


CMD_PATH = js_re(r'''(?:^|[\s"'=(])([a-z]:\/[^\s"'|;&<>(),`]*)''')


def run(inp):
    if inp is None:
        raise TypeError('no input')
    tool = get(inp, 'tool_name')
    ti = get(inp, 'tool_input') if truthy(get(inp, 'tool_input')) else {}
    cwd = get(inp, 'cwd') if truthy(get(inp, 'cwd')) else os.getcwd()
    candidates = [abs_path(p, cwd) for p in (cwd, get(ti, 'file_path'), get(ti, 'path')) if truthy(p)]
    if truthy(get(ti, 'command')):
        c = drive_paths(jsstr(get(ti, 'command')))
        candidates += [norm_path(m.group(1)) for m in CMD_PATH.finditer(c)]
        candidates += [abs_path(m.group(1) or m.group(2), cwd) for m in CD_OR_C.finditer(c)]
    for root in find_rooms(candidates[:40], get(inp, 'session_id')):
        try:
            why = reason_for(tool, ti, cwd, load(root))
        except Exception as err:
            why = 'the guard failed on %s/.cleanroom, so it refuses: %s' % (root, err)
        if why:
            return 'cleanroom-guard refused this %s call: %s. (Clean room: %s/.cleanroom. If it must happen, the user does it.)' % (jsstr(tool), why, root)
    return None


def reject_constant(name):
    raise ValueError(name)   # JSON.parse has no NaN or Infinity


def main():
    raw = sys.stdin.buffer.read().decode('utf-8', 'replace')
    try:
        inp = json.loads(raw, parse_constant=reject_constant)
    except ValueError:
        sys.exit(0)
    try:
        why = run(inp)
    except Exception as err:   # a bug in the guard: refuse where a clean room is in play, let other sessions work
        in_room = False
        try:
            if inp is None:
                raise TypeError('no input')
            cwd = get(inp, 'cwd') if truthy(get(inp, 'cwd')) else os.getcwd()
            top, f = git_top(abs_path(cwd, os.getcwd())), sticky_file(get(inp, 'session_id'))
            in_room = bool(top and exists(os.path.join(top, '.cleanroom'))) or bool(f and exists(f))
        except Exception:
            pass   # unknown: not a room
        if not in_room:
            sys.exit(0)
        why = 'cleanroom-guard failed (%s), so it refuses this %s call; tell the orchestrator' % (err, jsstr(get(inp, 'tool_name')))
    if why:
        sys.stderr.buffer.write((why + '\n').encode('utf-8'))
        sys.stderr.flush()
        sys.exit(2)
    sys.exit(0)


if __name__ == '__main__':
    main()
