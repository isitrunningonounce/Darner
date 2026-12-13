"""Package the offline Store launchers without changing ownership or save paths."""
from pathlib import Path
import re


def configure_launcher(original):
    """Add/normalize the Store switch after the launcher's DARNER_* cleanup.

    Operate on bytes so a runtime's BOM, line endings and other settings survive.
    Refuse ambiguous launchers rather than silently dropping activation.
    """
    params = list(re.finditer(rb'(?mi)^param\(([^\r\n]*)\)', original))
    if len(params) != 1:
        raise ValueError('Expected one single-line launcher parameter list')
    match = params[0]
    arguments, count = re.subn(rb'(?i)\[switch\]\$OfflineStore\b',
                               b'[switch]$OfflineStore', match[1])
    if count > 1:
        raise ValueError('Duplicate offline Store launcher switches')
    if count == 0:
        arguments += (b', ' if arguments.strip() else b'') + b'[switch]$OfflineStore'
    result = original[:match.start(1)] + arguments + original[match.end(1):]
    cleanup = rb'(?mi)^[ \t]*Get-ChildItem env:DARNER_\*[^\r\n]*\bRemove-Item\b[^\r\n]*\r?\n'
    if len(list(re.finditer(cleanup, result))) != 1:
        raise ValueError('Expected exactly one DARNER_* environment cleanup')
    activation = rb"(?mi)^if\s*\(\$OfflineStore\b\)\s*\{\s*\$env:DARNER_OFFLINE_STORE\b\s*=\s*'1'\s*\}[^\r\n]*\r?\n"
    result, count = re.subn(activation, b'', result)
    if count > 1:
        raise ValueError('Duplicate offline Store activation blocks')
    # Unexpected existing assignments need review instead of a second assignment.
    if re.search(rb'(?i)\$env:DARNER_OFFLINE_STORE\b\s*=', result):
        raise ValueError('Unrecognized offline Store activation block')
    match = re.search(cleanup, result)
    newline = b'\r\n' if match[0].endswith(b'\r\n') else b'\n'
    enable = b"if ($OfflineStore) { $env:DARNER_OFFLINE_STORE = '1' }" + newline
    return result[:match.end()] + enable + result[match.end():]


def write_launchers(destination):
    destination = Path(destination)
    for console in ('s', 'x'):
        series = ' -Console series-s' if console == 's' else ' -Console series-x'
        command = ('@echo off\r\n'
                   'powershell -NoProfile -ExecutionPolicy Bypass -File '
                   f'"%~dp0bin\\launch.ps1"{series} -OfflineStore %*\r\n'
                   'pause\r\n')
        (destination / f'store-series-{console}.cmd').write_bytes(command.encode('ascii'))


def main():
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('runtime', type=Path, help='Unpacked Windows runtime folder containing bin/launch.ps1')
    runtime = parser.parse_args().runtime
    launcher = runtime / 'bin' / 'launch.ps1'
    configured = configure_launcher(launcher.read_bytes())
    launcher.write_bytes(configured)
    write_launchers(runtime)


if __name__ == '__main__':
    main()
