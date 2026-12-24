#!/usr/bin/env python3
"""Enforce per-crate line-coverage gates from an lcov.info report.

Usage: python scripts/check_coverage.py [path/to/lcov.info]
"""

from __future__ import annotations

import sys
from pathlib import Path

# Group name -> minimum line coverage (%).
GATES: dict[str, float] = {
    "workspace": 65.0,
    "abdm-core": 80.0,
    "abdm-bridge": 80.0,
    "abdm-engine": 82.0,
    "abdm-win": 65.0,
    "abdm-app": 50.0,
    "abdm-app (non-GUI)": 80.0,
}

CRATES = ("abdm-core", "abdm-bridge", "abdm-engine", "abdm-win", "abdm-app")


def normalize(path: str) -> str:
    return path.replace("\\", "/")


def classify(path: str) -> str | None:
    for crate in CRATES:
        if f"crates/{crate}/" in path:
            return crate
    return None


def is_app_gui(path: str) -> bool:
    return "crates/abdm-app/src/gui/" in path or path.endswith(
        "crates/abdm-app/src/main.rs"
    )


def parse_lcov(lcov_path: Path) -> list[tuple[str, int, int]]:
    """Return (normalized source path, covered lines, instrumented lines) per file."""
    files: list[tuple[str, int, int]] = []
    current_path: str | None = None
    line_hits: dict[int, int] = {}
    for raw in lcov_path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("SF:"):
            current_path = normalize(line[3:])
            line_hits = {}
        elif line.startswith("DA:") and current_path is not None:
            parts = line[3:].split(",")
            if len(parts) < 2:
                continue
            try:
                lineno = int(parts[0])
                hits = int(parts[1])
            except ValueError:
                continue
            line_hits[lineno] = max(line_hits.get(lineno, 0), hits)
        elif line == "end_of_record" and current_path is not None:
            covered = sum(1 for hits in line_hits.values() if hits > 0)
            files.append((current_path, covered, len(line_hits)))
            current_path = None
    return files


def main() -> int:
    lcov_path = Path(sys.argv[1] if len(sys.argv) > 1 else "lcov.info")
    if not lcov_path.is_file():
        print(f"error: coverage report not found: {lcov_path}", file=sys.stderr)
        return 1

    totals: dict[str, list[int]] = {name: [0, 0] for name in GATES}

    for path, covered, total in parse_lcov(lcov_path):
        totals["workspace"][0] += covered
        totals["workspace"][1] += total
        crate = classify(path)
        if crate is None:
            continue
        totals[crate][0] += covered
        totals[crate][1] += total
        if crate == "abdm-app" and not is_app_gui(path):
            totals["abdm-app (non-GUI)"][0] += covered
            totals["abdm-app (non-GUI)"][1] += total

    failed = False
    print(f"{'scope':<20} {'lines':>14} {'coverage':>9} {'gate':>7}  result")
    print("-" * 64)
    for name, threshold in GATES.items():
        covered, total = totals[name]
        pct = (100.0 * covered / total) if total else 0.0
        ok = total > 0 and pct >= threshold
        if not ok:
            failed = True
        print(
            f"{name:<20} {covered:>6}/{total:<7} {pct:>8.2f}% "
            f"{threshold:>6.1f}%  {'ok' if ok else 'FAIL'}"
        )

    if failed:
        print("\nCoverage gate failed.", file=sys.stderr)
        return 1
    print("\nAll coverage gates passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())