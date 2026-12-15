"""Run a command while holding the machine-wide Lean lock (Issue #107).

Usage: python3 -I lean_lock.py <lock file> <command> [args...]

The lock is an exclusive flock(2) on <lock file>. When another process holds it, this prints one
line to stderr and waits until it is released, so at most one Lean extraction runs on the machine
at a time. The kernel releases the lock when the holder exits, however it exits. The command runs
as a child that does not inherit the locked descriptor, so a process it leaves behind does not keep
the lock. Ctrl-C reaches the child through the terminal; SIGTERM and SIGHUP are passed on. The exit
status is the command's (128 + N when it is killed by signal N).
"""

from __future__ import annotations

import fcntl
import os
import signal
import subprocess
import sys


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        print("usage: lean_lock.py <lock file> <command> [args...]", file=sys.stderr)
        return 2
    path, command = argv[1], argv[2:]
    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print(
            f"lean_lock: another Lean run holds {path}; waiting for it to finish",
            file=sys.stderr,
            flush=True,
        )
        fcntl.flock(fd, fcntl.LOCK_EX)
    child = subprocess.Popen(command)
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    for passed in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(passed, lambda number, _frame: child.send_signal(number))
    code = child.wait()
    return code if code >= 0 else 128 - code


if __name__ == "__main__":
    sys.exit(main(sys.argv))
