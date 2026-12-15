#!/usr/bin/env python3
"""Typing and scrolling lag, from the in-app probe of a `perf-probe` build. Builds nothing.

    python3 -I tools/perf/lag.py --binary [NAME=]<perf tessera> [--binary NAME=<perf tessera> …]
                                 [--env NAME=K=V …] [--runs 5]
                                 [--scenario source-type large-type log-type large-scroll]
                                 [--json out.json]

Each round launches every binary once per scenario, in an order that rotates by round. Each launch
gets a fresh copy of that binary's seeded TESSERA_DATA_DIR, a TESSERA_PERF_SCRIPT and a
TESSERA_PERF_OUT; the probe replays the script once the document is shown and the highlighter is
idle, writes its JSON and exits. A launch still running 180 s after it started is killed by PID.
`--env A=TESSERA_PERF_INJECT_US=3000` sets a variable for binary A only. The summary has
bench.py's shape: per binary, the median, min and max of every number, and each later binary
against the first. Run on a quiet machine.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bench import cache_dir, comparisons, fixture, parse_binaries, print_report, rotated, summarize  # noqa: E402

TIMEOUT_S = 180
# A plain C statement: no bracket or quote to auto-close, no `(` to open a call tip, and a new line
# so the enter key, which GPUI's input-latency histogram counts, is in every step.
TYPED = "int k = 0;\n"
TYPE_STEPS = [{"type": "text", "text": TYPED, "count": 200}]
SCENARIOS = {
    "source-type": ("source.c", 256 * 1024, [{"goto": "middle"}, *TYPE_STEPS]),
    "large-type": ("large.c", 50 * 1024 * 1024, [{"goto": "middle"}, *TYPE_STEPS]),
    # Typed where a log grows, at its end.
    "log-type": ("large.log", 50 * 1024 * 1024, [{"goto": "end"}, *TYPE_STEPS]),
    "large-scroll": ("large.c", 50 * 1024 * 1024, [
        {"scroll": "lines", "delta": 1, "count": 300},
        {"scroll": "pages", "delta": 1, "count": 50},
    ]),
}


def parse_env(values: list[str], names: list[str]) -> dict[str, dict[str, str]]:
    env = {n: {} for n in names}
    for value in values:
        name, _, assignment = value.partition("=")
        key, sep, val = assignment.partition("=")
        if name not in env or not sep or not key:
            raise SystemExit(f"--env {value!r}: want NAME=K=V with NAME one of {', '.join(names)}")
        env[name][key] = val
    return env


def launch(binary: str, data: Path, script: list[dict], file: str, extra: dict[str, str], scratch: Path) -> dict:
    script_path, out_path = scratch / "script.json", scratch / "out.json"
    script_path.write_text(json.dumps({"steps": script}))
    out_path.unlink(missing_ok=True)
    env = {**os.environ, **extra, "TESSERA_DATA_DIR": str(data),
           "TESSERA_PERF_SCRIPT": str(script_path), "TESSERA_PERF_OUT": str(out_path)}
    proc = subprocess.Popen([binary, file], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        code = proc.wait(timeout=TIMEOUT_S)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
        raise RuntimeError(f"pid {proc.pid} still running after {TIMEOUT_S} s; killed")
    if not out_path.exists():
        raise RuntimeError(f"pid {proc.pid} exited {code} without writing {out_path}")
    result = json.loads(out_path.read_text())
    if "error" in result or code != 0:
        raise RuntimeError(f"pid {proc.pid} exited {code}: {result.get('error')}")
    return result


def validate(script: list[dict], result: dict) -> int:
    """Count real work. A missed input or a completely undrawn step is not a fast sample."""
    steps = result["steps"]
    if len(steps) != len(script):
        raise RuntimeError(f"probe returned {len(steps)} of {len(script)} steps")
    events = 0
    for i, (request, step) in enumerate(zip(script, steps)):
        kind = f"scroll-{request['scroll']}" if "scroll" in request else request.get("type", "goto")
        count = request.get("count", 0)
        if step["kind"] != kind or step.get("count", 0) != count:
            raise RuntimeError(f"expected {kind} step with {count} events at index {i}")
        if count and step["no_frame_count"] >= count:
            raise RuntimeError(f"no frames drawn during {kind}")
        # The fixed typing scripts start with a goto. Auto-indent can add bytes.
        if kind == "text" and step["buffer_len"] < steps[i - 1]["buffer_len"] + count:
            raise RuntimeError("typed fewer bytes than requested")
        events += count
    return events


def flatten(result: dict) -> dict:
    """Every number in the probe's report, keyed `<step>.<metric>[.<stat>]`; steps without events
    (goto, wait) are left out."""
    flat = {"ready_ms": result["ready_ms"], "window_active": int(result["window_active"])}
    for step in result["steps"]:
        if "count" not in step:
            continue
        for metric, value in step.items():
            if isinstance(value, dict):
                for stat, v in value.items():
                    if isinstance(v, (int, float)) and not isinstance(v, bool):
                        flat[f"{step['kind']}.{metric}.{stat}"] = v
            elif isinstance(value, (int, float)) and not isinstance(value, bool):
                flat[f"{step['kind']}.{metric}"] = value
    return flat


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--binary", action="append", required=True, help="[NAME=]PATH of a perf-probe build")
    p.add_argument("--env", action="append", default=[], help="NAME=K=V: set K=V for binary NAME")
    p.add_argument("--runs", type=int, default=5, help="rounds")
    p.add_argument("--scenario", nargs="+", choices=list(SCENARIOS), default=list(SCENARIOS))
    p.add_argument("--json")
    a = p.parse_args()
    if a.runs < 1:
        p.error("--runs must be positive")

    cache = cache_dir()
    binaries = parse_binaries(a.binary)
    names = list(binaries)
    env = parse_env(a.env, names)
    files = {s: str(fixture(cache, name, size)) for s, (name, size, _) in SCENARIOS.items() if s in a.scenario}
    seed_file = str(fixture(cache, "seed.c", 4096))
    report = {"runs": a.runs, "typed": TYPED, "events": 0, "errors": 0,
              "binaries": {n: {"path": b, "env": env[n]} for n, b in binaries.items()},
              "scripts": {s: SCENARIOS[s][2] for s in a.scenario},
              "raw": {s: {n: [] for n in names} for s in a.scenario}}
    with tempfile.TemporaryDirectory(prefix="tessera-lag-") as root:
        root = Path(root)
        seeds = {}
        for n in names:
            seeds[n] = root / f"seed-{n}"
            seeds[n].mkdir()
            scratch = root / f"scratch-seed-{n}"
            scratch.mkdir()
            launch(binaries[n], seeds[n], [], seed_file, env[n], scratch)  # first launch, untimed
        for r in range(a.runs):
            for s in a.scenario:
                for n in rotated(names, r):
                    data, scratch = root / f"data-{s}-{n}-{r}", root / f"scratch-{s}-{n}-{r}"
                    shutil.copytree(seeds[n], data, symlinks=True)
                    scratch.mkdir()
                    result = launch(binaries[n], data, SCENARIOS[s][2], files[s], env[n], scratch)
                    report["events"] += validate(SCENARIOS[s][2], result)
                    report["raw"][s][n].append(result)
                    flat = flatten(result)
                    first = next((k for k in flat if k.endswith(".dispatch_us.p50")), None)
                    shown = f"{first} {flat[first]:.0f} µs" if first else ""
                    print(f"{s} round {r + 1}/{a.runs} {n} ready {flat['ready_ms']:.0f} ms {shown}", file=sys.stderr)
                    shutil.rmtree(data)
    report["scenarios"] = {s: {n: summarize([flatten(x) for x in report["raw"][s][n]]) for n in names}
                           for s in a.scenario}
    report["comparisons"] = comparisons(report["scenarios"])
    if a.json:
        Path(a.json).write_text(json.dumps(report, indent=2) + "\n")
    print(f"{a.runs} rounds, {report['events']} events, 0 errors, median [min-max]")
    print_report(report["scenarios"], report["comparisons"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
