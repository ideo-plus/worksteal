#!/usr/bin/env python3
"""Shell 境界 Quint モデル（verification/quint/shell_delivery_stop/）の実 ITF コーパスを決定的に生成・検査する。

生成物（すべて `verification/quint/shell_delivery_stop/traces/` 配下）:
- `scenarios/<test>.itf.json`: `quint test --out-itf` の実出力（正規化済み）。
- `scenarios/<test>.steps.json`: `shell_delivery_stop_tests.qnt` の `.then(...)` 列から抽出したステップ表。
- `mutants/<mutant>.itf.json`: 全 8 ミュータントの `quint run --mbt --seed=0x2a --invariant=targetInv` 実反例 ITF。
- `MANIFEST.json`: 全生成ファイルの SHA-256 とステップ数。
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

SEED = "0x2a"
MUTANT_MAX_STEPS = 15
SHELL_DIR_REL = Path("verification/quint/shell_delivery_stop")
TESTS_REL = SHELL_DIR_REL / "shell_delivery_stop_tests.qnt"
MUTANTS_REL = SHELL_DIR_REL / "mutants"
TRACES_REL = SHELL_DIR_REL / "traces"
VOLATILE_META = ("timestamp", "description")
IMPORTED_INIT_TESTS = {"initInvTest": []}

RUN_HEADER = re.compile(r"^\s*run\s+(\w+)\s*=\s*$")
STEP_CALL = re.compile(r"^(\w+)(?:\((.*)\))?$", re.DOTALL)


class ShellCorpusError(Exception):
    """生成または検査の失敗。"""


def fail(message: str) -> None:
    raise ShellCorpusError(message)


def resolve_quint(explicit: str | None, root: Path) -> str:
    if explicit is not None:
        if not Path(explicit).is_file():
            fail(f"--quint に指定した {explicit} がありません")
        return os.path.abspath(explicit)
    candidates = [
        os.environ.get("QUINT_BIN"),
        str(root / "node_modules" / ".bin" / "quint"),
        shutil.which("quint"),
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return os.path.abspath(candidate)
    fail("Quint 実行ファイルが見つかりません（--quint、QUINT_BIN、node_modules/.bin/quint、または PATH）")
    return ""


def strip_comments(source: str) -> str:
    return "\n".join(line.split("//", 1)[0] for line in source.splitlines())


def split_top_level(text: str) -> list[str]:
    parts: list[str] = []
    depth = 0
    current: list[str] = []
    for ch in text:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
    tail = "".join(current).strip()
    if tail:
        parts.append(tail)
    return parts


def balanced_call(text: str, start: int) -> tuple[str, int]:
    depth = 0
    for idx in range(start, len(text)):
        if text[idx] == "(":
            depth += 1
        elif text[idx] == ")":
            depth -= 1
            if depth == 0:
                return text[start + 1 : idx], idx + 1
    fail("括弧が閉じていません")
    return "", 0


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


def extract_steps(tests_source: str) -> dict[str, list[dict]]:
    lines = strip_comments(tests_source).splitlines()
    starts = [(i, m.group(1)) for i, line in enumerate(lines) if (m := RUN_HEADER.match(line))]
    tests: dict[str, list[dict]] = {}
    for pos, (line_idx, name) in enumerate(starts):
        end = starts[pos + 1][0] if pos + 1 < len(starts) else len(lines)
        tests[name] = parse_then_chain(name, "\n".join(lines[line_idx + 1 : end]))
    return tests


def canonical(value: object) -> object:
    if isinstance(value, list):
        return [canonical(item) for item in value]
    if not isinstance(value, dict):
        return value
    out = {k: canonical(v) for k, v in value.items()}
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
    text = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
    path.write_bytes(text.encode("utf-8"))


def generate_scenarios(quint: str, root: Path, out: Path) -> None:
    scen_dir = out / "scenarios"
    completed = subprocess.run(
        [quint, "test", f"--out-itf={scen_dir / '{test}.itf.json'}", str(TESTS_REL)],
        cwd=root,
        capture_output=True,
        text=True,
    )
    if completed.returncode != 0:
        sys.stderr.write(completed.stdout)
        sys.stderr.write(completed.stderr)
        fail(f"quint test が終了コード {completed.returncode} で失敗しました")
    tests = extract_steps((root / TESTS_REL).read_text(encoding="utf-8"))
    tests.update(IMPORTED_INIT_TESTS)
    traces = sorted(scen_dir.glob("*.itf.json"))
    if not traces:
        fail("scenarios ITF が 0 本です")
    for trace_path in traces:
        name = trace_path.name.removesuffix(".itf.json")
        if name not in tests:
            fail(f"{name}: ステップ表がありません")
        trace = normalize_trace(trace_path)
        write_json(trace_path, trace)
        write_json(scen_dir / f"{name}.steps.json", {"test": name, "steps": tests[name]})


def generate_mutants(quint: str, root: Path, out: Path) -> None:
    mut_out = out / "mutants"
    mutants = sorted((root / MUTANTS_REL).glob("*.qnt"))
    if not mutants:
        fail("ミュータント仕様が 0 本です")
    for mutant in mutants:
        stem = mutant.stem
        out_path = mut_out / f"{stem}.itf.json"
        completed = subprocess.run(
            [
                quint,
                "run",
                "--mbt",
                f"--seed={SEED}",
                "--max-samples=200",
                f"--max-steps={MUTANT_MAX_STEPS}",
                "--invariant=targetInv",
                "--n-threads=1",
                f"--out-itf={out_path}",
                str(mutant.relative_to(root)),
            ],
            cwd=root,
            capture_output=True,
            text=True,
        )
        combined = completed.stdout + completed.stderr
        if "[violation]" not in combined or not out_path.is_file():
            sys.stderr.write(combined)
            fail(f"{stem}: [violation] 反例 ITF を生成できませんでした (exit={completed.returncode})")
        trace = normalize_trace(out_path)
        write_json(out_path, trace)


def write_manifest(out: Path) -> None:
    files = []
    for path in sorted(p for p in out.rglob("*.json") if p.name != "MANIFEST.json"):
        rel = path.relative_to(out).as_posix()
        data = path.read_bytes()
        entry: dict = {"path": rel, "sha256": hashlib.sha256(data).hexdigest()}
        if rel.endswith(".itf.json"):
            entry["steps"] = len(json.loads(data)["states"]) - 1
        files.append(entry)
    manifest = {"seed": SEED, "mutant_max_steps": MUTANT_MAX_STEPS, "files": files}
    write_json(out / "MANIFEST.json", manifest)


def generate(quint: str, root: Path, out: Path) -> None:
    if out.exists():
        shutil.rmtree(out)
    for sub in ("scenarios", "mutants"):
        (out / sub).mkdir(parents=True, exist_ok=True)
    generate_scenarios(quint, root, out)
    generate_mutants(quint, root, out)
    write_manifest(out)


def tree_bytes(base: Path) -> dict[str, bytes]:
    return {p.relative_to(base).as_posix(): p.read_bytes() for p in sorted(base.rglob("*")) if p.is_file()}


def check(quint: str, root: Path) -> int:
    committed = root / TRACES_REL
    with tempfile.TemporaryDirectory(prefix="shell-itf-") as tmp:
        out = Path(tmp) / "traces"
        generate(quint, root, out)
        fresh, existing = tree_bytes(out), tree_bytes(committed)
    differing = sorted(p for p in set(fresh) | set(existing) if fresh.get(p) != existing.get(p))
    for path in differing:
        print(f"差分: {TRACES_REL.as_posix()}/{path}", file=sys.stderr)
    return 1 if differing else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Shell 境界 Quint ITF コーパスを生成・検査する。")
    parser.add_argument("--quint", help="Quint 実行ファイルパス")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument("--check", action="store_true", help="再生成して差分を検査する")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    try:
        quint = resolve_quint(args.quint, root)
        if args.check:
            return check(quint, root)
        generate(quint, root, root / TRACES_REL)
    except (ShellCorpusError, subprocess.CalledProcessError, OSError, KeyError, ValueError) as err:
        print(f"gen_shell_itf_corpus: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
