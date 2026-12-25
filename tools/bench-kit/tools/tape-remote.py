"""tape-remote.py - plays the kit's pad tape (start-game-car.ps1 writes it) through the remote block's scripted pads.

  - a line is `ms slot -` (no pad) or `ms slot buttons lt rt lx ly rx ry`, all hex, floats as bits;
  - the times count from the game's first pad poll (the block's poll counter leaving 0);
  - a line `wait` holds the readings until `<file>.go` exists; the times after it count from then.
At the end (or when the game is gone) every slot it touched goes back to the real pads.

    python tape-remote.py <tape file> <remote name>
"""
import os
import struct
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vremote  # noqa: E402


def f32(bits_hex):
    return struct.unpack("<f", struct.pack("<I", int(bits_hex, 16)))[0]


def parse(path):
    steps = []
    for raw in open(path, encoding="ascii", errors="replace"):
        words = raw.split()
        if not words:
            continue
        if words[0] == "wait":
            steps.append(None)
            continue
        try:
            ms, slot = int(words[0], 16), int(words[1], 16)
        except (ValueError, IndexError):
            continue
        if slot >= 4:
            continue
        if len(words) >= 3 and words[2] == "-":
            steps.append((ms, slot, None))
        elif len(words) >= 9:
            buttons = int(words[2], 16)
            lt, rt, lx, ly, rx, ry = (f32(w) for w in words[3:9])
            steps.append((ms, slot, (buttons, lt, rt, lx, ly, rx, ry)))
    return steps


def game_alive(remote, pid):
    if pid:
        try:
            import ctypes
            h = ctypes.windll.kernel32.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
            if not h:
                return False
            code = ctypes.c_ulong()
            ctypes.windll.kernel32.GetExitCodeProcess(h, ctypes.byref(code))
            ctypes.windll.kernel32.CloseHandle(h)
            return code.value == 259  # STILL_ACTIVE
        except Exception:
            return True
    return True


def main():
    tape, name = sys.argv[1], sys.argv[2]
    steps = parse(tape)
    print(f"tape: {len(steps)} steps from {tape}; remote block {name}", flush=True)
    remote = vremote.Remote(name)
    # Wait for the game to open the block and poll the pads for the first time.
    t0 = time.monotonic()
    while not (remote.ready() and remote.polls() > 0):
        if time.monotonic() - t0 > 600:
            print("tape: the game never polled the pads through the block in 10 minutes; giving up", flush=True)
            return 1
        time.sleep(0.01)
    pid = remote.pid()
    start = time.monotonic()
    print(f"tape: first poll seen after {start - t0:.1f} s (pid {pid}); playing", flush=True)
    touched = set()
    go = tape + ".go"
    for step in steps:
        if step is None:
            print("tape: wait for " + go, flush=True)
            while not os.path.exists(go):
                if not game_alive(remote, pid):
                    break
                time.sleep(0.05)
            start = time.monotonic()
            continue
        ms, slot, pad = step
        while (time.monotonic() - start) * 1000.0 < ms:
            time.sleep(0.002)
        if not game_alive(remote, pid):
            print("tape: the game is gone; stopping", flush=True)
            break
        if pad is None:
            remote.no_pad(slot)
        else:
            remote.pad(slot, *pad)
        touched.add(slot)
    for slot in touched:
        remote.real(slot)
    print(f"tape: done after {time.monotonic() - start:.1f} s; slots {sorted(touched)} back to the real pads", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
