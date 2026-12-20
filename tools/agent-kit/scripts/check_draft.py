# check-draft: run on every comment or PR body draft before it is posted, and again after posting.
#   python -I check_draft.py <file>                        checks a draft
#   python -I check_draft.py <file> <PR number>            also a line diff against that PR's live body (before an edit)
#   python -I check_draft.py <file> --live pr:<n>          read-back: is the PR's live body this file? exit 0 identical, 1 not
#   python -I check_draft.py <file> --live comment:<id>    the same for a comment
#   python -I check_draft.py <body> --pr [--title <pr-title.txt>] [--labels]
#                                                          also a PR body's structure and its title's tags (--labels asks the forge)
#   python -I check_draft.py <file> --brief                a filled subsession brief: leftover {{...}} only
#   python -I check_draft.py --self-test
# Problems (exit 1): Windows line endings, a BOM, mojibake (UTF-8 read as Windows-1252 or ISO-8859-1), a leftover
# placeholder ([PLACEHOLDER:...], GATES_RESULT, {{...}}, <word ...>, an HTML comment), personal data (a C:\Users\<name>
# path, the Windows user or PC name, an e-mail address), no Claude Code line. Prints the SHA-256 to check the posted copy.
# A command comment (claim C12, unclaim C12, queue, testing, flagged ...) is posted as it is and gets no checks.
# Reads the forge API only (GET, no token). Python 3.8 or newer, stdlib only.
import hashlib
import json
import os
import re
import sys
import urllib.request

API = 'https://git.gtahub.st/api/v1/repos/TrustNo1/Darner'
AGENT = 'darner-agent-kit'   # the forge answers Python's default User-Agent with 403

# Windows-1252's 0x80-0x9F as characters; ISO-8859-1 leaves them as C1 controls.
HI = '\u20AC\u0081\u201A\u0192\u201E\u2026\u2020\u2021\u02C6\u2030\u0160\u2039\u0152\u008D\u017D\u008F\u0090\u2018\u2019\u201C\u201D\u2022\u2013\u2014\u02DC\u2122\u0161\u203A\u0153\u009D\u017E\u0178'
TAIL = re.compile('[\u00C2-\u00F4][\u00A0-\u00BF' + re.sub('[\u0080-\u009F]', '', HI) + ']{1,3}')


def byte_of(ch):
    i = HI.find(ch)
    return 0x80 + i if i >= 0 else ord(ch)


def mojibake(t):
    """A C1 control or U+FFFD, or a run that is one UTF-8 character when its characters are taken as bytes."""
    c1 = re.search('[\u0080-\u009F\uFFFD]', t)
    if c1:
        return c1
    for m in TAIL.finditer(t):
        raw = bytes(byte_of(ch) for ch in m.group(0))
        for n in range(2, len(raw) + 1):
            try:
                if len(raw[:n].decode('utf-8')) == 1:
                    return m
            except UnicodeDecodeError:
                pass   # not UTF-8
    return None


COMMAND = re.compile(r'(claim( [A-Z]+\d+[a-z]?)?|unclaim( [A-Z]+\d+[a-z]?)?|queue|testing|flagged( [A-Z]+\d+[a-z]?)?: .+)\Z')
HTML = re.compile(r'/?(details|summary|br|sub|sup|kbd|b|i|em|strong|code|pre|a|img|p|div|span|table|thead|tbody|tr|td|th|ul|ol|li|hr|h[1-6]|blockquote|del|ins|s|u)(\s[^<>]*)?/?\Z', re.I)


def line_of(t, i):
    return t.count('\n', 0, i) + 1


def word(s):
    return re.compile('(^|[^A-Za-z0-9])' + re.escape(s) + '($|[^A-Za-z0-9])', re.I)


def problems(t, brief=False, user=None, pc=None):
    p = ['placeholder %s at line %d' % (m.group(0), line_of(t, m.start())) for m in re.finditer(r'\{\{[A-Za-z_]+\}\}', t)]
    if brief:
        return p
    if t.startswith('\ufeff'):
        p.append('starts with a BOM')
    if '\r' in t:
        p.append('has CR (Windows line endings); the forge stores LF')
    moji = mojibake(t)
    if moji:
        p.append('mojibake "%s" at line %d (UTF-8 read as Windows-1252 or ISO-8859-1? re-read the source as bytes)' % (moji.group(0), line_of(t, moji.start())))
    for m in re.finditer(r'\[PLACEHOLDER:[^\]]*\]|GATES_RESULT', t):
        p.append('placeholder %s at line %d' % (m.group(0), line_of(t, m.start())))
    # Markdown hides <word> as an HTML tag, so a leftover <commit> or <head sha> vanishes from the page. Code is left out.
    prose = re.sub(r'```.*?```|`[^`\n]*`', lambda m: re.sub(r'[^\n]', ' ', m.group(0)), t, flags=re.S)
    for m in re.finditer(r'<!--|<([A-Za-z][^<>\n]*)>', prose):
        if m.group(0) == '<!--':
            p.append('an HTML comment at line %d (template text, or a leftover <!-- DETAILS --> line)' % line_of(t, m.start()))
        elif not HTML.match(m.group(1)) and not re.search(r'://|@', m.group(1)):
            p.append('placeholder %s at line %d (markdown hides it; fill it in, or put it in backticks)' % (m.group(0), line_of(t, m.start())))
    home = re.search(r'''[A-Za-z]:[\\/]Users[\\/](?!Public[\\/]|[<%${])[^\\/\s"'<>|*?]+''', t, re.I)
    if home:
        p.append('a Windows user folder path "%s" at line %d (redact it)' % (home.group(0), line_of(t, home.start())))
    for what, value in (('the Windows user name', user), ("this PC's name", pc)):
        m = value and len(value) >= 3 and word(value).search(t)
        if m:
            p.append('%s at line %d (redact it)' % (what, line_of(t, m.start())))
    for m in re.finditer(r'[\w.+-]+@[\w-]+(\.[\w-]+)+', t, re.A):
        if not re.search(r'@(anthropic\.com|noreply\.git\.gtahub\.st)\Z', m.group(0), re.I):
            p.append('an e-mail address at line %d (redact it)' % line_of(t, m.start()))
    if not re.search(r'Written with AI assistance \(Claude Code\)|Generated with \[Claude Code\]', t):
        p.append("no Claude Code line (the kit's default, not an AGENTS.md rule; your user's own rules win)")
    return p


TYPES = ['pr-fix', 'pr-feature', 'pr-performance', 'pr-diagnostics', 'pr-docs', 'pr-refactor', 'pr-tests']


def pr_problems(body, title=None, labels=None):
    """A PR body's structure (the repo template's headings) and, with a title, its tags."""
    p, first = [], body.split('\n')[0]
    task = bool(re.match(r'Task: [A-Z]+\d+[a-z]?\Z', first))
    # AGENTS.md: "Task: <id>" or "Fixes #N" as line 1, or no such line when there is no issue. One that is malformed or
    # further down is a mistake.
    if not task and not re.match(r'(Fixes|Refs) #\d+\Z', first) and (
            re.match(r'(Task\s*:|(Fixes|Refs)\W*#?\d)', first, re.I) or re.search(r'^(Task:|Fixes #)', body, re.M | re.I)):
        p.append('a "Task:", "Fixes" or "Refs" line is malformed or not line 1 (AGENTS.md: "Task: <ID>" or "Fixes #N" first, or none)')
    if task and not re.search(r'^## Research$', body, re.M):
        p.append('a ROADMAP task needs a "## Research" section right under the Task line')
    for h in ('What it changes', 'How it was tested', 'Checklist', 'Checked for overlap'):
        if not re.search('^## %s$' % h, body, re.M):
            p.append('no "## %s" heading' % h)
    if not re.search(r'^- Gates run on that revision', body, re.M):
        p.append('no "Gates run on that revision" line')
    if re.search(r'^- \[ \] I searched the open pull requests', body, re.M):
        p.append('the overlap box is not ticked (do the searches, then tick it)')
    if title is not None:
        lead = (re.match(r'(\[[^\]]+\])+', title) or [''])[0]
        tags = re.findall(r'\[([^\]]+)\]', lead)
        types = [x for x in tags if re.match('pr-', x, re.I)]
        if len(types) != 1 or types[0] not in TYPES:
            p.append('the title needs exactly one type tag out of %s (found: %s)' % (', '.join(TYPES), ', '.join(types) or 'none'))
        if 'MULDER' not in tags:
            p.append('the title has no [MULDER] tag')
        if not title[len(lead):].strip():
            p.append('the title has no text after its tags')
        if re.search(r'[\r\n]', title.strip()):
            p.append('the title is more than one line')
        if labels is not None:
            p += ['title tag [%s] is not a label on the forge (names are case-sensitive)' % x for x in tags if x not in labels]
    return p


def lf(s):
    return s.replace('\r\n', '\n').strip()


def diff_lines(live, mine):
    """The lines that differ between the live text and the file, and where they first part."""
    a, b, out = lf(live).split('\n'), lf(mine).split('\n'), []
    sa, sb = set(a), set(b)
    i = 0
    while i < len(a) and i < len(b) and a[i] == b[i]:
        i += 1
    if i < len(a) or i < len(b):
        out.append('first difference at line %d' % (i + 1))
    out += ['- ' + x[:240] for x in a if x not in sb]
    out += ['+ ' + x[:240] for x in b if x not in sa]
    return out


def get_json(path):
    req = urllib.request.Request('%s/%s' % (API, path), headers={'User-Agent': AGENT, 'Accept': 'application/json'})
    with urllib.request.urlopen(req, timeout=40) as r:   # an HTTP error raises with its status
        return json.loads(r.read().decode('utf-8'))


def self_test():
    dash, robot = '\u2014', '\U0001F916'
    ok = 'Fine text, 10 \u00B5s, %s and \u201Cquotes\u201D %s caf\u00E9\u201D.\n\nWritten with AI assistance (Claude Code).\n' % (robot, dash)

    def latin1(s):
        return s.encode('utf-8').decode('latin-1')

    def count(t, **o):
        return len(problems(t, **o))
    body = ('Task: C12\n\n## Research\n- x\n\n## What it changes\n- x\n\n## How it was tested\n- Gates run on that revision: all three\n\n'
            '## Checklist\n- [x] a\n\n## Checked for overlap\n- [x] I searched the open pull requests for the same issue and for the files this touches.\n')
    fix = body.replace('Task: C12\n\n## Research\n- x', 'Fixes #70')
    checks = [
        ('a clean draft with accents, a dash and an emoji', count(ok) == 0),
        ('CR', count(ok.replace('\n', '\r\n')) == 1),
        ('a BOM', count('\uFEFF' + ok) == 1),
        ('mojibake, Windows-1252 micro sign', count(ok.replace('\u00B5', '\u00C2\u00B5')) == 1),
        ('mojibake, Windows-1252 quote', count(ok.replace('\u201C', '\u00E2\u20AC\u0153')) == 1),
        ('mojibake, ISO-8859-1 dash', count(ok.replace(dash, latin1(dash))) == 1),
        ('mojibake, ISO-8859-1 emoji', count(ok.replace(robot, latin1(robot))) == 1),
        ('mojibake, >= sign in either reading', count(ok.replace('Fine', latin1('\u2265'))) == 1 and count(ok.replace('Fine', '\u00E2\u2030\u00A5')) == 1),
        ('no false alarm on plain accents', count(ok.replace('Fine', '\u00C5ngstr\u00F6m S\u00E3o na\u00EFve\u2014so 50\u00A0\u00B0C')) == 0),
        ('GATES_RESULT', count(ok.replace('Fine', 'Gates: GATES_RESULT')) == 1),
        ('[PLACEHOLDER: ...]', count(ok.replace('Fine', '[PLACEHOLDER: pictures]')) == 1),
        ('{{ROW}}', count(ok.replace('Fine', '{{ROW}}')) == 1),
        ('<head sha> and <commit> in prose', count(ok.replace('Fine', 'Tested revision: <head sha> (on main <commit>)')) == 2),
        ('<details>, <br> and a link are not placeholders', count(ok.replace('Fine', '<details><summary>run 1</summary>x<br></details> <https://example.org>')) == 0),
        ('code is left out: `<commit>` and a fenced block', count(ok.replace('Fine', 'use `<commit>`\n```\nVec<u8> <x>\n```\n')) == 0),
        ('"p95 < 20 ms and > 5" is not a placeholder', count(ok.replace('Fine', 'p95 < 20 ms and > 5')) == 0),
        ('an HTML comment', count(ok.replace('Fine', '<!-- DETAILS -->')) == 1),
        ("no Claude Code line (the kit's default)", count(ok.replace('Written with AI assistance (Claude Code).', '')) == 1),
        ('a user folder path', count(ok.replace('Fine', 'C:\\Users\\someone\\AppData\\Local\\darner\\logs')) == 1),
        ('C:\\Users\\<name> and %USERPROFILE% are fine', count(ok.replace('Fine', 'C:\\Users\\<name>\\x and %USERPROFILE%\\x and C:\\Users\\Public\\x')) == 1),   # the <name> placeholder only
        ('the user and PC names', count(ok.replace('Fine', 'built by Someone on BOX-01'), user='someone', pc='box-01') == 2),
        ('a name inside another word is not flagged', count(ok.replace('Fine', 'someoneelse'), user='someone') == 0),
        ('an e-mail address', count(ok.replace('Fine', 'mail a.b@example.org')) == 1),
        ('the noreply addresses are fine', count(ok.replace('Fine', 'Co-Authored-By: Claude <noreply@anthropic.com>, someone@noreply.git.gtahub.st')) == 0),
        ('brief mode: only {{...}}', count('{{ROW}} and <commit>\r\n', brief=True) == 1 and count('filled\r\n', brief=True) == 0),
        ('command comments', all(COMMAND.match(x) for x in ['claim C12', 'unclaim F4c', 'queue', 'testing', 'claim', 'flagged A5: needs a file off the row'])
         and not COMMAND.match('claim C12 please') and not COMMAND.match('testing on a 3080')),
        ('a complete PR body and title', len(pr_problems(body, '[pr-fix][MULDER][memory] Short text', ['pr-fix', 'MULDER', 'memory'])) == 0),
        ('PR body: no Research under a Task line', len(pr_problems(body.replace('## Research\n', ''))) == 1),
        ('PR body: missing heading and gates line', len(pr_problems(body.replace('## Checklist\n', '').replace('- Gates run', '- Gates'))) == 2),
        ('PR body: an unticked overlap box', len(pr_problems(body.replace('- [x] I searched', '- [ ] I searched'))) == 1),
        ('PR body of a fix: Fixes #N, a Refs line, or no issue line', len(pr_problems(fix)) == 0
         and len(pr_problems(body.replace('Task: C12\n\n## Research\n- x', 'The kit wrote a comma.\n\nRefs #805'))) == 0
         and len(pr_problems(body.replace('Task: C12\n\n## Research\n- x', 'This adds a tool staff asked for.'))) == 0
         and len(pr_problems(body.replace('Task: C12', 'Task: c12'))) == 1 and len(pr_problems(body.replace('Task: C12', 'Fixes 70'))) == 1
         and len(pr_problems(body.replace('Task: C12', '\nTask: C12'))) == 1
         and len(pr_problems(body.replace('Task: C12\n\n## Research\n- x', 'Fixes the null page that 5.1 gets.'))) == 0
         and len(pr_problems(body.replace('Task: C12\n\n## Research\n- x', '## Research\n- x\n\nTask: C12'))) == 1),
        ('title: two type tags, no MULDER, an unknown tag', len(pr_problems(body, '[pr-fix][pr-tests][memory] x')) == 2
         and len(pr_problems(body, '[pr-fix][MULDER][licence] x', ['pr-fix', 'MULDER'])) == 1
         and len(pr_problems(body, '[pr-license][MULDER] x')) == 1),
        ('read-back: identical but for CRLF and the last newline', len(diff_lines('a\r\nb\r\n', 'a\nb')) == 0),
        ('read-back: a changed line', '|'.join(diff_lines('a\nb\nc', 'a\nB\nc')) == 'first difference at line 2|- b|+ B'),
        ('read-back: a moved line still counts', diff_lines('a\nb', 'b\na')[0] == 'first difference at line 1'),
    ]
    bad = [name for name, passed in checks if not passed]
    for name in bad:
        print('FAIL ' + name)
    print('%d of %d self-test cases FAILED' % (len(bad), len(checks)) if bad else 'self-test: all %d passed' % len(checks))
    sys.exit(1 if bad else 0)


def main():
    sys.stdout.reconfigure(encoding='utf-8')
    args = sys.argv[1:]
    if args[:1] == ['--self-test']:
        self_test()

    def flag(name):
        if name not in args:
            return False
        args.remove(name)
        return True

    def value(name):
        if name not in args:
            return None
        i = args.index(name)
        v = args[i + 1] if i + 1 < len(args) else None
        del args[i:i + 2]
        return v
    live, title_file = value('--live'), value('--title')
    pr, ask_labels, brief = flag('--pr'), flag('--labels'), flag('--brief')
    if not args:
        print('usage: python -I check_draft.py <file> [<PR number>] [--live pr:<n>|comment:<id>] [--pr [--title <file>] [--labels]] [--brief] | --self-test')
        sys.exit(2)
    path, pr_number = args[0], (args[1] if len(args) > 1 else None)
    with open(path, 'rb') as f:
        buf = f.read()
    text = buf.decode('utf-8', 'replace')
    print('%s: %d bytes, sha256 %s' % (path, len(buf), hashlib.sha256(buf).hexdigest()))

    if live:   # read-back after posting
        kind, _, num = live.partition(':')
        if kind not in ('pr', 'comment') or not re.fullmatch(r'\d+', num):
            print('--live takes pr:<n> or comment:<id>')
            sys.exit(2)
        body = get_json('pulls/%s' % num if kind == 'pr' else 'issues/comments/%s' % num).get('body') or ''
        d = diff_lines(body, text)
        if not d:
            print('identical: the live %s%s is this file (line endings and the final newline aside)' % ('body of #' if kind == 'pr' else 'comment ', num))
            sys.exit(0)
        print('DIFFERENT: live (-) against the file (+), %d against %d characters' % (len(lf(body)), len(lf(text))))
        for x in d:
            print(x)
        sys.exit(1)
    if COMMAND.match(text.strip()):
        print('a command comment: posted exactly as it is, no checks')
        sys.exit(0)

    p = problems(text, brief=brief, user=os.environ.get('USERNAME'), pc=os.environ.get('COMPUTERNAME'))
    if pr:
        title = None
        if title_file:
            with open(title_file, encoding='utf-8') as f:
                title = f.read()
        labels = None
        if ask_labels:
            labels = [x['name'] for page in (1, 2) for x in get_json('labels?limit=50&page=%d' % page)]
        p += pr_problems(text.replace('\r\n', '\n'), title, labels)
        if title_file and not ask_labels:
            print('note: the title tags were not checked against the forge (add --labels)')
    for x in p:
        print('PROBLEM: ' + x)
    if pr_number:
        live_body = get_json('pulls/%s' % pr_number).get('body') or ''
        print('live body of #%s: %d chars; draft %d chars. Lines only in the live body (-) and only in the draft (+):' % (pr_number, len(live_body), len(text)))
        for x in diff_lines(live_body, text):
            print(x)
    print('%d problem(s): fix before posting' % len(p) if p else 'no problems')
    sys.exit(1 if p else 0)


if __name__ == '__main__':
    try:
        main()
    except Exception as err:
        print('check-draft could not finish: %s' % err)
        sys.exit(2)
