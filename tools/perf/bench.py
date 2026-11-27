#!/usr/bin/env python3
"""Tessera's performance ledger: launch, load, idle and size metrics, median of N runs.

    python3 -I tools/perf/bench.py --binary <tessera> [--runs 10] [--scenario empty source large]
                                   [--idle 5] [--json out.json]

Each scenario gets its own throwaway TESSERA_DATA_DIR, seeded by one untimed launch; the timed
launches reuse it (a warm start). Run on a quiet machine: no build or test may run alongside.
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
METRICS = [
    "window_ms", "idle_ms", "cpu_to_idle_ms", "idle_cpu_ms_per_s", "idle_wakeups_per_s",
    "footprint_mb", "peak_footprint_mb", "disk_read_mb", "disk_written_kb", "inet_sockets",
]

C_LINES = [
    "static int parse_entry(const char *line, struct entry *out, size_t len) {",
    "    if (line == NULL || out == NULL) return -1; // guard against null input",
    "    for (size_t i = 0; i < len; ++i) { out->sum += (unsigned char)line[i] * 31u; }",
    '    snprintf(out->name, sizeof out->name, "entry-%zu", len); /* name it */',
    "    return out->sum > 0x7fffffff ? 1 : 0;",
    "}",
    "",
]


def fixture(folder: Path, name: str, size: int) -> Path:
    path = folder / name
    if not path.exists() or path.stat().st_size < size:
        block = ("\n".join(C_LINES) + "\n").encode()
        with path.open("wb") as f:
            written = 0
            while written < size:
                f.write(block)
                written += len(block)
    return path


def compile_probe(cache: Path) -> Path:
    exe = cache / "probe"
    src = HERE / "probe.swift"
    if not exe.exists() or exe.stat().st_mtime < src.stat().st_mtime:
        subprocess.run(["swiftc", "-O", "-o", str(exe), str(src)], check=True)
    return exe


def run_once(probe: Path, binary: str, data: Path, idle: float, files: list[str]) -> dict:
    out = subprocess.run([str(probe), binary, str(data), str(idle), *files],
                         capture_output=True, text=True, timeout=300)
    result = json.loads(out.stdout.strip().splitlines()[-1])
    if "error" in result:
        raise RuntimeError(result["error"])
    return result


def summarize(runs: list[dict]) -> dict:
    return {m: {"median": round(statistics.median(r[m] for r in runs), 2),
                "min": round(min(r[m] for r in runs), 2),
                "max": round(max(r[m] for r in runs), 2)} for m in METRICS}


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--binary", required=True)
    p.add_argument("--runs", type=int, default=10)
    p.add_argument("--idle", type=float, default=5.0)
    p.add_argument("--scenario", nargs="+", default=["empty", "source", "large", "log"])
    p.add_argument("--runs-large", type=int, help="runs for the 50 MB scenarios (default --runs)")
    p.add_argument("--json")
    a = p.parse_args()

    cache = Path(os.environ.get("TESSERA_PERF_CACHE", Path(tempfile.gettempdir()) / "tessera-perf"))
    cache.mkdir(parents=True, exist_ok=True)
    probe = compile_probe(cache)
    files = {
        "empty": [],
        "source": [str(fixture(cache, "source.c", 256 * 1024))],
        "large": [str(fixture(cache, "large.c", 50 * 1024 * 1024))],
        "log": [str(fixture(cache, "large.log", 50 * 1024 * 1024))],
    }
    binary = os.path.abspath(a.binary)
    report = {"binary": binary, "binary_mb": round(os.path.getsize(binary) / 1_048_576, 2),
              "runs": a.runs, "scenarios": {}}
    for scenario in a.scenario:
        with tempfile.TemporaryDirectory(prefix=f"tessera-perf-{scenario}-") as data:
            run_once(probe, binary, Path(data), 1.0, files[scenario])  # seeds the data folder
            runs = []
            n = a.runs_large if a.runs_large and scenario in ("large", "log") else a.runs
            for i in range(n):
                runs.append(run_once(probe, binary, Path(data), a.idle, files[scenario]))
                print(f"{scenario} {i + 1}/{n} window {runs[-1]['window_ms']:.0f} ms "
                      f"idle {runs[-1]['idle_ms']:.0f} ms", file=sys.stderr)
            report["scenarios"][scenario] = summarize(runs)
    if a.json:
        Path(a.json).write_text(json.dumps(report, indent=2) + "\n")
    print(f"binary {report['binary_mb']} MB, {a.runs} runs, median [min-max]")
    for scenario, metrics in report["scenarios"].items():
        for m, v in metrics.items():
            print(f"{scenario:7} {m:20} {v['median']:>10} [{v['min']}-{v['max']}]")
    return 0


if __name__ == "__main__":
    sys.exit(main())
