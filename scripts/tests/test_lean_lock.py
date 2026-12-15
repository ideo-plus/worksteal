"""Tests for the machine-wide Lean extraction lock (Issue #107).

They run the real lean_lock.py and extract.sh against a temporary lock file. extract.sh is
pointed at a missing Aeneas install (AENEAS_DIR), so after it passes the lock it fails fast
without running Charon or Aeneas.
"""

from __future__ import annotations

import fcntl
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.dont_write_bytecode = True

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "verification" / "lean-aeneas" / "scripts"
LEAN_LOCK = SCRIPTS / "lean_lock.py"
EXTRACT = SCRIPTS / "extract.sh"
VERIFY = SCRIPTS / "verify.sh"


class LeanLockTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.lock = self.tmp / "lean.lock"
        self.release = self.tmp / "release"
        self.started = self.tmp / "started"
        self.env = {
            k: v
            for k, v in os.environ.items()
            if k not in ("GITHUB_ACTIONS", "WORKSTEAL_LEAN_LOCK_HELD")
        }
        self.env["WORKSTEAL_LEAN_LOCK_FILE"] = str(self.lock)
        self.env["AENEAS_DIR"] = str(self.tmp / "no-aeneas")
        (self.tmp / "no-aeneas").mkdir()
        self.holder: subprocess.Popen[bytes] | None = None

    def tearDown(self) -> None:
        if self.holder is not None and self.holder.poll() is None:
            self.release.touch()
            self.holder.wait(timeout=10)
        self._tmp.cleanup()

    def hold_lock(self) -> None:
        """Start a process that holds the lock until the release file appears."""
        waiter = (
            "import pathlib, time, sys\n"
            f"pathlib.Path({str(self.started)!r}).touch()\n"
            f"while not pathlib.Path({str(self.release)!r}).exists(): time.sleep(0.05)\n"
        )
        self.holder = subprocess.Popen(
            [
                sys.executable,
                "-I",
                str(LEAN_LOCK),
                str(self.lock),
                sys.executable,
                "-c",
                waiter,
            ]
        )
        deadline = time.monotonic() + 10
        while not self.started.exists():
            self.assertLess(time.monotonic(), deadline, "the lock holder did not start")
            time.sleep(0.05)

    def start(
        self, argv: list[str], env: dict[str, str] | None = None
    ) -> subprocess.Popen[str]:
        return subprocess.Popen(
            argv,
            env=env or self.env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

    def assert_still_waiting(self, proc: subprocess.Popen[str]) -> None:
        time.sleep(1.0)
        self.assertIsNone(proc.poll(), "the second run did not wait for the lock")

    def test_second_run_waits_for_the_first_and_keeps_its_exit_status(self) -> None:
        self.hold_lock()
        second = self.start(
            [
                sys.executable,
                "-I",
                str(LEAN_LOCK),
                str(self.lock),
                sys.executable,
                "-c",
                "raise SystemExit(7)",
            ]
        )
        self.assert_still_waiting(second)
        self.release.touch()
        _, err = second.communicate(timeout=10)
        self.assertEqual(second.returncode, 7)
        self.assertIn("waiting for it to finish", err)

    def wait_for_file(self, path: Path) -> str:
        deadline = time.monotonic() + 10
        while not path.exists() or not path.read_text().strip():
            self.assertLess(time.monotonic(), deadline, f"{path} was not written")
            time.sleep(0.05)
        return path.read_text().strip()

    def assert_gone(self, pid: int) -> None:
        deadline = time.monotonic() + 5
        while True:
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                return
            self.assertLess(
                time.monotonic(), deadline, f"process {pid} outlived the lock"
            )
            time.sleep(0.05)

    def assert_lock_free(self) -> None:
        fd = os.open(self.lock, os.O_RDWR)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        finally:
            os.close(fd)

    def test_sigterm_reaches_the_commands_children_before_the_lock_is_released(
        self,
    ) -> None:
        pid_file = self.tmp / "grandchild.pid"
        script = f"sleep 60 & echo $! > {pid_file}; wait"
        run = self.start(
            [sys.executable, "-I", str(LEAN_LOCK), str(self.lock), "bash", "-c", script]
        )
        grandchild = int(self.wait_for_file(pid_file))
        run.send_signal(signal.SIGTERM)
        run.communicate(timeout=20)
        self.assertEqual(run.returncode, 128 + signal.SIGTERM)
        self.assert_gone(grandchild)
        self.assert_lock_free()

    def test_leftovers_of_a_finished_command_end_before_the_lock_is_released(
        self,
    ) -> None:
        pid_file = self.tmp / "leftover.pid"
        script = f"sleep 60 & echo $! > {pid_file}"
        run = self.start(
            [sys.executable, "-I", str(LEAN_LOCK), str(self.lock), "bash", "-c", script]
        )
        run.communicate(timeout=20)
        self.assertEqual(run.returncode, 0)
        self.assert_gone(int(self.wait_for_file(pid_file)))
        self.assert_lock_free()

    def test_command_starts_with_the_passed_on_signals_unblocked(self) -> None:
        probe = (
            "import signal, sys\n"
            "blocked = signal.pthread_sigmask(signal.SIG_BLOCK, [])\n"
            "passed = {signal.SIGINT, signal.SIGTERM, signal.SIGHUP}\n"
            "sys.exit(3 if passed & blocked else 0)\n"
        )
        run = subprocess.run(
            [sys.executable, "-I", str(LEAN_LOCK), str(self.lock), sys.executable]
            + ["-c", probe],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(run.returncode, 0, run.stderr)

    def test_extract_waits_for_the_lock_before_doing_anything(self) -> None:
        self.hold_lock()
        extract = self.start(["bash", str(EXTRACT), "--check"])
        self.assert_still_waiting(extract)
        self.release.touch()
        _, err = extract.communicate(timeout=30)
        self.assertNotEqual(extract.returncode, 0)
        self.assertIn("waiting for it to finish", err)
        self.assertIn("AENEAS_DIR=", err)

    def test_extract_waits_on_the_lock_shared_across_repositories_by_default(
        self,
    ) -> None:
        self.lock = self.tmp / "home" / ".cache" / "lean" / "lean.lock"
        self.lock.parent.mkdir(parents=True)
        self.hold_lock()
        env = dict(self.env, HOME=str(self.tmp / "home"))
        del env["WORKSTEAL_LEAN_LOCK_FILE"]
        extract = self.start(["bash", str(EXTRACT), "--check"], env)
        self.assert_still_waiting(extract)
        self.release.touch()
        _, err = extract.communicate(timeout=30)
        self.assertIn(f"{self.lock}; waiting for it to finish", err)

    def test_extract_under_the_lock_does_not_wait_for_itself(self) -> None:
        self.hold_lock()
        env = dict(self.env, WORKSTEAL_LEAN_LOCK_HELD=str(self.lock))
        extract = self.start(["bash", str(EXTRACT), "--check"], env)
        _, err = extract.communicate(timeout=30)
        self.assertNotEqual(extract.returncode, 0)
        self.assertNotIn("waiting for it to finish", err)
        self.assertIn("AENEAS_DIR=", err)

    def test_extract_on_github_actions_takes_no_lock(self) -> None:
        self.hold_lock()
        env = dict(self.env, GITHUB_ACTIONS="true")
        extract = self.start(["bash", str(EXTRACT), "--check"], env)
        _, err = extract.communicate(timeout=30)
        self.assertNotEqual(extract.returncode, 0)
        self.assertNotIn("waiting for it to finish", err)
        self.assertIn("AENEAS_DIR=", err)

    def test_verify_refuses_to_run_outside_ci(self) -> None:
        verify = subprocess.run(
            ["bash", str(VERIFY)],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(verify.returncode, 2)
        self.assertIn("runs only in CI", verify.stderr)


if __name__ == "__main__":
    unittest.main()
