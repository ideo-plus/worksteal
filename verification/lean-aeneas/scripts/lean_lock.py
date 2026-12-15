"""Run a command while holding the machine-wide Lean lock (Issue #107).

Usage: python3 -I lean_lock.py <lock file> <command> [args...]

The lock is an exclusive flock(2) on <lock file>. When another process holds it, this prints one
line to stderr and waits until it is released, so at most one Lean extraction runs on the machine
at a time. The kernel releases the lock when the holder exits, however it exits.

The command runs in its own process group, and the lock descriptor is not passed to it. SIGINT,
SIGTERM and SIGHUP are passed on to the whole group, so Charon, cargo and Aeneas under the
command's shell receive them too. When the command ends, whatever is left of its group is
terminated before the lock is released, so no part of one extraction outlives its lock. The exit
status is the command's (128 + N when it is killed by signal N).
"""

from __future__ import annotations

import contextlib
import fcntl
import os
import signal
import subprocess
import sys
import time

# Seconds the leftovers of a finished command get between SIGTERM and SIGKILL.
LEFTOVER_GRACE_SECONDS = 10.0

# Signals passed on to the command's whole process group.
PASSED_SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


def open_lock(path: str) -> int:
    """Open the lock file on a descriptor above stdio.

    Python already opens it non-inheritable (PEP 446), so the command never receives it. Keeping it
    out of the 0-2 slots also keeps it from standing in for a stdio stream closed by the caller.
    """
    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    high = fcntl.fcntl(fd, fcntl.F_DUPFD_CLOEXEC, 3)
    os.close(fd)
    return high


def group_alive(pgid: int) -> bool:
    try:
        os.killpg(pgid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def end_group(pgid: int) -> None:
    """Terminate every process left in the command's group and wait until the group is empty."""
    # The last member may exit between a check and a kill; an empty group means the cleanup is done.
    if not group_alive(pgid):
        return
    with contextlib.suppress(ProcessLookupError):
        os.killpg(pgid, signal.SIGTERM)
    deadline = time.monotonic() + LEFTOVER_GRACE_SECONDS
    while group_alive(pgid) and time.monotonic() < deadline:
        time.sleep(0.05)
    if group_alive(pgid):
        with contextlib.suppress(ProcessLookupError):
            os.killpg(pgid, signal.SIGKILL)
        while group_alive(pgid):
            time.sleep(0.05)


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        print("usage: lean_lock.py <lock file> <command> [args...]", file=sys.stderr)
        return 2
    path, command = argv[1], argv[2:]
    fd = open_lock(path)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print(
            f"lean_lock: another Lean run holds {path}; waiting for it to finish",
            file=sys.stderr,
            flush=True,
        )
        fcntl.flock(fd, fcntl.LOCK_EX)
    # Block the passed-on signals from before the child starts until the handlers are in place, so
    # one that arrives in between is passed on instead of ending this process and releasing the
    # lock while the child runs on. The child gets the original mask back before it executes.
    original_mask = signal.pthread_sigmask(signal.SIG_BLOCK, PASSED_SIGNALS)
    child = subprocess.Popen(
        command,
        process_group=0,
        preexec_fn=lambda: signal.pthread_sigmask(signal.SIG_SETMASK, original_mask),
    )

    def pass_on(number: int, _frame: object) -> None:
        # The group may have ended between the signal and this call; then there is no one to tell.
        with contextlib.suppress(ProcessLookupError):
            os.killpg(child.pid, number)

    for passed in PASSED_SIGNALS:
        signal.signal(passed, pass_on)
    signal.pthread_sigmask(signal.SIG_SETMASK, original_mask)
    code = child.wait()
    end_group(child.pid)
    return code if code >= 0 else 128 - code


if __name__ == "__main__":
    sys.exit(main(sys.argv))
