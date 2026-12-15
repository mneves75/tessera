#!/usr/bin/env python3
"""Tessera's performance ledger: launch, load, idle and size metrics, median of N runs.

    python3 -I tools/perf/bench.py --binary [NAME=]<tessera> [--binary NAME=<tessera> …]
                                   [--runs 10] [--scenario empty source large] [--idle 5]
                                   [--json out.json]

Each binary gets its own throwaway TESSERA_DATA_DIR per scenario, seeded by one untimed launch;
the timed launches reuse it (a warm start). Each round launches every binary once per scenario, in
an order that rotates by round, so drift hits every binary alike. With more than one binary, each
later binary is compared with the first: the median delta, and whether its median clears the
first's range. Run on a quiet machine: no build or test may run alongside.
"""

import argparse
import hashlib
import json
import math
import os
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = {
    "source": ("source.c", 256 * 1024),
    "large": ("large.c", 50 * 1024 * 1024),
    "log": ("large.log", 50 * 1024 * 1024),
}
METRICS = [
    "window_ms", "idle_ms", "cpu_to_idle_ms", "instructions_to_idle_m", "cycles_to_idle_m",
    "idle_instructions_m_per_s", "idle_cpu_ms_per_s", "idle_wakeups_per_s",
    "idle_interrupt_wakeups_per_s", "idle_package_wakeups_per_s",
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


def cache_dir() -> Path:
    cache = Path(os.environ.get("TESSERA_PERF_CACHE", Path(tempfile.gettempdir()) / "tessera-perf"))
    cache.mkdir(parents=True, exist_ok=True)
    return cache


def parse_binaries(values: list[str]) -> dict[str, str]:
    """`NAME=PATH` or a bare `PATH` (named A, B, … by position), as absolute paths."""
    binaries = {}
    for i, value in enumerate(values):
        name, sep, path = value.partition("=")
        if not sep or "/" in name:
            name, path = chr(ord("A") + i), value
        if name in binaries:
            raise SystemExit(f"--binary {name} given twice")
        binaries[name] = os.path.abspath(path)
    return binaries


def rotated(names: list[str], round_index: int) -> list[str]:
    k = round_index % len(names)
    return names[k:] + names[:k]


def compile_probe(cache: Path) -> Path:
    src = HERE / "probe.swift"
    digest = hashlib.sha256(src.read_bytes()).hexdigest()[:12]
    exe = cache / f"probe-{digest}"
    if not exe.exists():
        tmp = cache / f".probe-{digest}.{os.getpid()}"
        subprocess.run(["swiftc", "-O", "-o", str(tmp), str(src)], check=True)
        os.replace(tmp, exe)
    return exe


def run_once(probe: Path, binary: str, data: Path, idle: float, files: list[str]) -> dict:
    out = subprocess.run([str(probe), binary, str(data), str(idle), *files],
                         capture_output=True, text=True, timeout=300)
    try:
        result = json.loads(out.stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError) as error:
        raise RuntimeError(f"probe exited {out.returncode} without a JSON report") from error
    if not isinstance(result, dict):
        raise RuntimeError("expected a probe report object")
    if "error" in result:
        raise RuntimeError(result["error"])
    if out.returncode:
        raise RuntimeError(f"probe exited {out.returncode}")
    return result


def summarize(runs: list[dict], metrics: list[str] | None = None) -> dict:
    """Median, min and max of each metric over the runs (every key of the first run by default).
    Keeps full precision so comparisons never lose small differences to rounding."""
    if metrics is not None:
        missing = [m for m in metrics if any(m not in r for r in runs)]
        if missing:
            raise RuntimeError(f"probe report missing required metrics: {', '.join(missing)}")
        keys = metrics
    else:
        keys = sorted(runs[0])
    return {m: {"median": statistics.median(r[m] for r in runs),
                "min": min(r[m] for r in runs),
                "max": max(r[m] for r in runs)} for m in keys if all(m in r for r in runs)}


def compare(base: dict, other: dict) -> dict:
    """Per metric: the other median's delta from the base median, in percent, and whether it falls
    outside the base's range."""
    out = {}
    for m, b in base.items():
        if m not in other:
            continue
        o = other[m]
        delta = None if b["median"] == 0 else round((o["median"] - b["median"]) / abs(b["median"]) * 100, 1)
        out[m] = {"delta_pct": delta, "clears": o["median"] < b["min"] or o["median"] > b["max"]}
    return out


def comparisons(summaries: dict[str, dict]) -> dict:
    """Each binary after the first against the first, per scenario."""
    out = {}
    for scenario, by_binary in summaries.items():
        names = list(by_binary)
        out[scenario] = {n: compare(by_binary[names[0]], by_binary[n]) for n in names[1:]}
    return out


def print_report(summaries: dict[str, dict], compared: dict) -> None:
    for scenario, by_binary in summaries.items():
        names = list(by_binary)
        metrics = list(by_binary[names[0]])
        width = max([len(m) for m in metrics] + [20])
        for m in metrics:
            cells = []
            for n in names:
                v = by_binary[n].get(m)
                if v is None:
                    continue
                cell = f"{n} {round(v['median'], 2)} [{round(v['min'], 2)}-{round(v['max'], 2)}]"
                c = compared.get(scenario, {}).get(n, {}).get(m)
                if c is not None:
                    delta = "n/a" if c["delta_pct"] is None else f"{c['delta_pct']:+}%"
                    cell += f" {delta} {'clears' if c['clears'] else 'within'}"
                cells.append(cell)
            print(f"{scenario:12} {m:{width}} " + "   ".join(cells))


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--binary", action="append", required=True, help="[NAME=]PATH, repeatable")
    p.add_argument("--runs", type=int, default=10, help="rounds")
    p.add_argument("--idle", type=float, default=5.0)
    scenarios = ["empty", *FIXTURES]
    p.add_argument("--scenario", nargs="+", choices=scenarios, default=scenarios)
    p.add_argument("--runs-large", type=int, help="rounds for the 50 MB scenarios (default --runs)")
    p.add_argument("--json")
    a = p.parse_args()
    if a.runs < 1 or (a.runs_large is not None and a.runs_large < 1):
        p.error("--runs and --runs-large must be positive")
    if not math.isfinite(a.idle) or a.idle <= 0:
        p.error("--idle must be finite and positive")
    if len(set(a.scenario)) != len(a.scenario):
        p.error("each scenario can be selected only once")

    binaries = parse_binaries(a.binary)
    cache = cache_dir()
    probe = compile_probe(cache)
    files = {"empty": []}
    for scenario, (name, size) in FIXTURES.items():
        if scenario in a.scenario:
            files[scenario] = [str(fixture(cache, name, size))]
    names = list(binaries)
    rounds = {s: a.runs_large if a.runs_large and s in ("large", "log") else a.runs for s in a.scenario}
    report = {"runs": a.runs, "rounds": rounds,
              "binaries": {n: {"path": b, "binary_mb": round(os.path.getsize(b) / 1_048_576, 2)}
                           for n, b in binaries.items()},
              "raw": {s: {n: [] for n in names} for s in a.scenario}}
    with tempfile.TemporaryDirectory(prefix="tessera-perf-") as root:
        data = {}
        for s in a.scenario:
            for n in names:
                data[s, n] = Path(root) / f"{s}-{n}"
                data[s, n].mkdir()
                run_once(probe, binaries[n], data[s, n], 1.0, files[s])  # seeds the data folder
        for r in range(max(rounds.values())):
            for s in a.scenario:
                if r >= rounds[s]:
                    continue
                for n in rotated(names, r):
                    run = run_once(probe, binaries[n], data[s, n], a.idle, files[s])
                    report["raw"][s][n].append(run)
                    print(f"{s} round {r + 1}/{rounds[s]} {n} window {run['window_ms']:.0f} ms "
                          f"idle {run['idle_ms']:.0f} ms", file=sys.stderr)
    report["scenarios"] = {s: {n: summarize(report["raw"][s][n], METRICS) for n in names}
                           for s in a.scenario}
    report["comparisons"] = comparisons(report["scenarios"])
    if a.json:
        Path(a.json).write_text(json.dumps(report, indent=2) + "\n")
    sizes = ", ".join(f"{n} {v['binary_mb']} MB" for n, v in report["binaries"].items())
    print(f"{sizes}; {a.runs} rounds, median [min-max]")
    print_report(report["scenarios"], report["comparisons"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
