#!/usr/bin/env python3
"""Quint 0.35.0 の ITF トレースから MBT コーパスを決定的に生成・検査する。

生成物（すべて `verification/quint/traces/` 配下）:

- `main/<test>.itf.json`：`quint test` の 47 本（`worksteal_tests.qnt` の 46 本＋取り込みの `initInvTest`）。
- `main/<test>.steps.json`：`.then(...)` 列を字句のまま抜き出した静的ステップ表。
  ITF の状態数が `len(steps) + 1` であること、`.fail()` の位置と ITF の空状態（`#meta` だけ）の位置が
  一致することを検査する。引数の意味は Rust 側（`tests/mbt/step_args.rs`）が解釈する。
- `random/seed-2a/r_<seq>.itf.json`：`quint run --mbt` の固定シード副コーパス（20 本×25 歩）。
- `MANIFEST.json`：Quint の版・seed・本数・歩数と、全生成ファイルの sha256 とステップ数。

ITF は `#meta.timestamp`・`#meta.description` を除き、キーを整列した LF 改行の JSON で書き直す。
同じ版の Quint なら何度実行してもバイト単位で同じ出力になる。

`--check` を付けると一時ディレクトリへ生成し、既存の `verification/quint/traces/` と比べて差分があれば
非 0 で終わる（既存のコーパスは書き換えない）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

QUINT_VERSION = "0.35.0"
SEED = "0x2a"
RANDOM_TRACES = 20
RANDOM_MAX_STEPS = 25
MAIN_COUNT = 47
TRACES_REL = Path("verification/quint/traces")
SPEC_REL = Path("verification/quint/worksteal.qnt")
TESTS_REL = Path("verification/quint/worksteal_tests.qnt")
RANDOM_DIR = Path("random") / "seed-2a"
VOLATILE_META = ("timestamp", "description")
IMPORTED_INIT_TESTS = {"initInvTest": []}

RUN_HEADER = re.compile(r"^\s*run\s+(\w+)\s*=\s*$")
STEP_CALL = re.compile(r"^(\w+)(?:\((.*)\))?$", re.DOTALL)


class CorpusError(Exception):
    """生成または検査の失敗。"""


def fail(message: str) -> None:
    raise CorpusError(message)


def resolve_quint(explicit: str | None, root: Path) -> str:
    """Quint の実行ファイルを決め、版が 0.35.0 であることを確かめる。

    `--quint` で明示したパスが存在しなければ、ほかの候補へ進まずに失敗する。
    """
    if explicit is not None and not Path(explicit).is_file():
        fail(f"--quint に指定した {explicit} がありません")
    candidates = [
        explicit,
        os.environ.get("QUINT_BIN"),
        str(root / "node_modules" / ".bin" / "quint"),
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            # Quint は cwd をリポジトリ根にして呼ぶので、相対パスは呼び出し元の cwd で絶対パスにしておく。
            # シンボリックリンク（node_modules/.bin/quint）は解決しない。
            candidate = os.path.abspath(candidate)
            version = subprocess.run(
                [candidate, "--version"], check=True, capture_output=True, text=True
            ).stdout.strip()
            if version != QUINT_VERSION:
                fail(
                    f"Quint {QUINT_VERSION} が必要ですが {candidate} は {version} です"
                )
            return candidate
    fail(
        "Quint が見つかりません（--quint、QUINT_BIN、または npm ci で node_modules/.bin/quint を用意）"
    )
    return ""


def run_quint(quint: str, args: list[str], root: Path) -> None:
    completed = subprocess.run([quint, *args], cwd=root, capture_output=True, text=True)
    if completed.returncode != 0:
        sys.stderr.write(completed.stdout)
        sys.stderr.write(completed.stderr)
        fail(
            f"quint {' '.join(args[:2])} が終了コード {completed.returncode} で失敗しました"
        )


def split_top_level(text: str) -> list[str]:
    """括弧の外にあるカンマで区切る（`Set(1, 2)` などの中は区切らない）。"""
    parts: list[str] = []
    depth = 0
    current: list[str] = []
    for char in text:
        if char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
        if char == "," and depth == 0:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(char)
    tail = "".join(current).strip()
    if tail:
        parts.append(tail)
    return parts


def balanced_call(text: str, start: int) -> tuple[str, int]:
    """`start` の `(` に対応する `)` までの中身と、閉じ括弧の次の位置を返す。"""
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "(":
            depth += 1
        elif text[index] == ")":
            depth -= 1
            if depth == 0:
                return text[start + 1 : index], index + 1
    fail("括弧が閉じていません")
    return "", 0


def strip_comments(source: str) -> str:
    return "\n".join(line.split("//", 1)[0] for line in source.splitlines())


def parse_step(body: str) -> dict:
    expect_fail = body.endswith(".fail()")
    if expect_fail:
        body = body[: -len(".fail()")].strip()
    match = STEP_CALL.match(body)
    if not match:
        fail(f"解釈できない .then の引数: {body}")
    name, raw_args = match.group(1), match.group(2)
    args = split_top_level(raw_args) if raw_args else []
    return {"action": name, "args": args, "expect_fail": expect_fail}


def extract_steps(tests_source: str) -> dict[str, list[dict]]:
    """`run <name> = init .then(...)...` の各テストから `.then` の列を抜き出す。"""
    text = strip_comments(tests_source)
    lines = text.splitlines()
    tests: dict[str, list[dict]] = {}
    headers = [(i, RUN_HEADER.match(line)) for i, line in enumerate(lines)]
    starts = [(i, m.group(1)) for i, m in headers if m]
    for position, (line_index, name) in enumerate(starts):
        end = starts[position + 1][0] if position + 1 < len(starts) else len(lines)
        body = "\n".join(lines[line_index + 1 : end])
        tests[name] = parse_then_chain(name, body)
    return tests


def parse_then_chain(name: str, body: str) -> list[dict]:
    if not body.strip().startswith("init"):
        fail(f"{name}: init から始まらないテストは扱えません")
    steps: list[dict] = []
    cursor = 0
    while True:
        found = body.find(".then(", cursor)
        if found < 0:
            return steps
        inner, cursor = balanced_call(body, found + len(".then"))
        steps.append(parse_step(" ".join(inner.split())))


def is_disabled_state(state: dict) -> bool:
    return set(state.keys()) == {"#meta"}


def canonical(value: object) -> object:
    """`#set` と `#map` の要素を正準順に並べる（Quint の内部順は意味を持たない）。"""
    if isinstance(value, list):
        return [canonical(item) for item in value]
    if not isinstance(value, dict):
        return value
    out = {key: canonical(item) for key, item in value.items()}
    if set(out) in ({"#set"}, {"#map"}):
        key = next(iter(out))
        out[key] = sorted(out[key], key=lambda item: json.dumps(item, sort_keys=True))
    return out


def normalize_trace(path: Path) -> dict:
    trace = json.loads(path.read_text(encoding="utf-8"))
    meta = trace.get("#meta", {})
    for key in VOLATILE_META:
        meta.pop(key, None)
    return canonical(trace)


def write_json(path: Path, value: object) -> None:
    text = (
        json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        + "\n"
    )
    path.write_bytes(text.encode("utf-8"))


def check_main_trace(name: str, steps: list[dict], trace: dict) -> None:
    states = trace["states"]
    if len(states) != len(steps) + 1:
        fail(
            f"{name}: ITF の状態数 {len(states)} がステップ数 {len(steps)} + 1 と一致しません"
        )
    for index, step in enumerate(steps):
        disabled = is_disabled_state(states[index + 1])
        if disabled != step["expect_fail"]:
            fail(f"{name}: ステップ {index} の .fail() と ITF の空状態が一致しません")
    if is_disabled_state(states[0]):
        fail(f"{name}: 初期状態が空です")


def generate_main(quint: str, root: Path, out: Path) -> dict[str, int]:
    main_dir = out / "main"
    run_quint(
        quint,
        ["test", f"--out-itf={main_dir / '{test}.itf.json'}", str(TESTS_REL)],
        root,
    )
    tests = extract_steps((root / TESTS_REL).read_text(encoding="utf-8"))
    tests.update(IMPORTED_INIT_TESTS)
    traces = sorted(main_dir.glob("*.itf.json"))
    if len(traces) != MAIN_COUNT:
        fail(f"主コーパスが {len(traces)} 本です（期待 {MAIN_COUNT} 本）")
    step_counts: dict[str, int] = {}
    for trace_path in traces:
        name = trace_path.name.removesuffix(".itf.json")
        if name not in tests:
            fail(f"{name}: ステップ表がありません")
        trace = normalize_trace(trace_path)
        check_main_trace(name, tests[name], trace)
        write_json(trace_path, trace)
        write_json(
            main_dir / f"{name}.steps.json", {"test": name, "steps": tests[name]}
        )
        step_counts[name] = len(tests[name])
    missing = sorted(set(tests) - set(step_counts))
    if missing:
        fail(f"ITF のないテストがあります: {missing}")
    return step_counts


def generate_random(quint: str, root: Path, out: Path) -> None:
    random_dir = out / RANDOM_DIR
    pattern = random_dir / "r_{seq}.itf.json"
    run_quint(
        quint,
        [
            "run",
            "--mbt",
            f"--seed={SEED}",
            f"--n-traces={RANDOM_TRACES}",
            f"--max-samples={RANDOM_TRACES}",
            f"--max-steps={RANDOM_MAX_STEPS}",
            "--n-threads=1",
            f"--out-itf={pattern}",
            str(SPEC_REL),
        ],
        root,
    )
    traces = sorted(random_dir.glob("r_*.itf.json"))
    if len(traces) != RANDOM_TRACES:
        fail(f"副コーパスが {len(traces)} 本です（期待 {RANDOM_TRACES} 本）")
    for trace_path in traces:
        trace = normalize_trace(trace_path)
        if any(is_disabled_state(state) for state in trace["states"]):
            fail(f"{trace_path.name}: 副コーパスに空状態があります")
        write_json(trace_path, trace)


def write_manifest(out: Path) -> None:
    files = []
    for path in sorted(p for p in out.rglob("*.json") if p.name != "MANIFEST.json"):
        relative = path.relative_to(out).as_posix()
        data = path.read_bytes()
        entry: dict = {"path": relative, "sha256": hashlib.sha256(data).hexdigest()}
        if relative.endswith(".itf.json"):
            entry["steps"] = len(json.loads(data)["states"]) - 1
        files.append(entry)
    files.sort(key=lambda entry: entry["path"])
    manifest = {
        "quint_version": QUINT_VERSION,
        "seed": SEED,
        "main_count": MAIN_COUNT,
        "random_count": RANDOM_TRACES,
        "max_steps": RANDOM_MAX_STEPS,
        "files": files,
    }
    write_json(out / "MANIFEST.json", manifest)


def prepare_out(out: Path) -> None:
    """出力先を空にする。生成物でないファイルが紛れていても消すので、追跡済みなら CI の差分検査で現れる。"""
    if out.exists():
        shutil.rmtree(out)
    for sub in ("main", RANDOM_DIR.as_posix()):
        (out / sub).mkdir(parents=True, exist_ok=True)


def generate(quint: str, root: Path, out: Path) -> None:
    prepare_out(out)
    generate_main(quint, root, out)
    generate_random(quint, root, out)
    write_manifest(out)


def tree_bytes(base: Path) -> dict[str, bytes]:
    return {
        p.relative_to(base).as_posix(): p.read_bytes()
        for p in sorted(base.rglob("*"))
        if p.is_file()
    }


def check(quint: str, root: Path) -> int:
    committed = root / TRACES_REL
    with tempfile.TemporaryDirectory(prefix="mbt-corpus-") as tmp:
        out = Path(tmp) / "traces"
        generate(quint, root, out)
        fresh, existing = tree_bytes(out), tree_bytes(committed)
    differing = sorted(
        p for p in set(fresh) | set(existing) if fresh.get(p) != existing.get(p)
    )
    for path in differing:
        print(f"差分: {TRACES_REL.as_posix()}/{path}", file=sys.stderr)
    return 1 if differing else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Quint ITF の MBT コーパスを生成・検査する。"
    )
    parser.add_argument(
        "--quint",
        help="Quint 0.35.0 の実行ファイル（既定：QUINT_BIN、node_modules/.bin/quint）",
    )
    parser.add_argument(
        "--root", type=Path, default=Path(__file__).resolve().parent.parent
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="再生成して既存のコーパスとの差分を検査する",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()
    try:
        quint = resolve_quint(args.quint, root)
        if args.check:
            return check(quint, root)
        generate(quint, root, root / TRACES_REL)
    except (
        CorpusError,
        subprocess.CalledProcessError,
        OSError,
        KeyError,
        ValueError,
    ) as error:
        print(f"gen_mbt_corpus: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
