"""Tests for bench.py and lag.py with every launch stubbed: they start no app and build nothing.
Run: python3 -I tools/perf/perf_test.py"""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402
import lag  # noqa: E402


def probe_result(**metrics):
    return {m: metrics.get(m, 1.0) for m in bench.METRICS}


def lag_result(dispatch_p50):
    return {
        "ready_ms": 900.0,
        "window_active": True,
        "steps": [
            {"kind": "goto", "wall_ms": 20.0, "gpui_draw_us": {"p50": 1.0, "count": 1}},
            {"kind": "text", "count": 200, "wall_ms": 3000.0, "instructions_m": 400.0,
             "instructions_m_per_event": 2.0, "cpu_ms": None, "buffer_len": 10,
             "dispatch_us": {"p50": dispatch_p50, "p95": 2 * dispatch_p50, "p99": 3.0, "max": 4.0},
             "gpui_input_latency_us": {"p50": 7.0, "count": 18, "error": "unused"}},
        ],
    }


class Helpers(unittest.TestCase):
    def test_binaries_take_names_or_letters(self):
        self.assertEqual(bench.parse_binaries(["/x/t"]), {"A": "/x/t"})
        self.assertEqual(bench.parse_binaries(["base=/x/t", "/y/u=v"]), {"base": "/x/t", "B": "/y/u=v"})
        with self.assertRaises(SystemExit):
            bench.parse_binaries(["A=/x/t", "A=/y/u"])

    def test_the_order_rotates_by_round(self):
        names = ["A", "B", "C"]
        self.assertEqual([bench.rotated(names, r) for r in range(4)],
                         [names, ["B", "C", "A"], ["C", "A", "B"], names])

    def test_summaries_keep_only_keys_every_run_has(self):
        runs = [{"a": 1.004, "b": 5}, {"a": 3.0, "b": 1}, {"a": 2.0}]
        self.assertEqual(bench.summarize(runs), {"a": {"median": 2.0, "min": 1.0, "max": 3.0}})
        self.assertEqual(bench.summarize(runs[:2], ["b", "c"]), {"b": {"median": 3.0, "min": 1, "max": 5}})

    def test_a_median_clears_only_outside_the_base_range(self):
        base = {"m": {"median": 10.0, "min": 8.0, "max": 12.0}, "z": {"median": 0, "min": 0, "max": 0}}
        other = {"m": {"median": 12.0, "min": 11.0, "max": 13.0}, "z": {"median": 1, "min": 1, "max": 1}}
        self.assertEqual(bench.compare(base, other),
                         {"m": {"delta_pct": 20.0, "clears": False}, "z": {"delta_pct": None, "clears": True}})
        other["m"]["median"] = 12.5
        self.assertTrue(bench.compare(base, other)["m"]["clears"])

    def test_every_later_binary_is_compared_with_the_first(self):
        s = {"m": {"median": 1.0, "min": 1.0, "max": 1.0}}
        t = {"m": {"median": 2.0, "min": 2.0, "max": 2.0}}
        self.assertEqual(bench.comparisons({"x": {"A": s}}), {"x": {}})
        self.assertEqual(set(bench.comparisons({"x": {"A": s, "B": t, "C": s}})["x"]), {"B", "C"})

    def test_the_report_shows_deltas_for_later_binaries_only(self):
        s = {"m": {"median": 1.0, "min": 1.0, "max": 1.0}}
        t = {"m": {"median": 1.5, "min": 1.5, "max": 1.5}}
        summaries = {"x": {"A": s, "B": t}}
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            bench.print_report(summaries, bench.comparisons(summaries))
        self.assertIn("A 1.0 [1.0-1.0]   B 1.5 [1.5-1.5] +50.0% clears", out.getvalue())

    def test_lag_numbers_flatten_by_step_and_skip_steps_without_events(self):
        flat = lag.flatten(lag_result(100.0))
        self.assertEqual(flat["window_active"], 1)
        self.assertEqual(flat["text.dispatch_us.p95"], 200.0)
        self.assertEqual(flat["text.gpui_input_latency_us.count"], 18)
        self.assertNotIn("text.gpui_input_latency_us.error", flat)
        self.assertNotIn("text.cpu_ms", flat)
        self.assertFalse(any(k.startswith("goto.") for k in flat))

    def test_env_goes_to_one_named_binary(self):
        self.assertEqual(lag.parse_env(["B=K=a=b"], ["A", "B"]), {"A": {}, "B": {"K": "a=b"}})
        for bad in ["C=K=V", "B=K", "B==V"]:
            with self.assertRaises(SystemExit):
                lag.parse_env([bad], ["A", "B"])


class Interleaving(unittest.TestCase):
    def setUp(self):
        self.cache = tempfile.TemporaryDirectory(prefix="tessera-perf-test-")
        self.addCleanup(self.cache.cleanup)
        patcher = mock.patch.dict(os.environ, {"TESSERA_PERF_CACHE": self.cache.name})
        patcher.start()
        self.addCleanup(patcher.stop)
        self.binary = Path(self.cache.name) / "tessera"
        self.binary.write_bytes(b"\0" * 1024)

    def run_main(self, module, argv):
        out = io.StringIO()
        with mock.patch.object(sys, "argv", [module.__name__, *argv]), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(module.main(), 0)
        return out.getvalue()

    def test_bench_rounds_rotate_and_each_binary_keeps_its_folder(self):
        calls = []

        def run_once(probe, binary, data, idle, files):
            calls.append((binary, data.name, idle))
            return probe_result(instructions_to_idle_m=2.0 if "B" in data.name else 1.0)

        report = Path(self.cache.name) / "report.json"
        with mock.patch.object(bench, "compile_probe", return_value=Path("probe")), \
                mock.patch.object(bench, "fixture", return_value=Path("f")), \
                mock.patch.object(bench, "run_once", side_effect=run_once):
            out = self.run_main(bench, ["--binary", f"A={self.binary}", "--binary", f"B={self.binary}",
                                        "--runs", "3", "--scenario", "empty", "--json", str(report)])
        self.assertEqual([(d, i) for _, d, i in calls], [
            ("empty-A", 1.0), ("empty-B", 1.0),  # seeds
            ("empty-A", 5.0), ("empty-B", 5.0), ("empty-B", 5.0), ("empty-A", 5.0),
            ("empty-A", 5.0), ("empty-B", 5.0)])
        self.assertIn("instructions_to_idle_m", out)
        self.assertIn("+100.0% clears", out)
        saved = json.loads(report.read_text())
        self.assertEqual(len(saved["raw"]["empty"]["B"]), 3)
        self.assertTrue(saved["comparisons"]["empty"]["B"]["instructions_to_idle_m"]["clears"])

    def test_a_single_bare_binary_still_runs(self):
        with mock.patch.object(bench, "compile_probe", return_value=Path("probe")), \
                mock.patch.object(bench, "fixture", return_value=Path("f")), \
                mock.patch.object(bench, "run_once", return_value=probe_result()):
            out = self.run_main(bench, ["--binary", str(self.binary), "--runs", "1", "--scenario", "empty"])
        self.assertIn("A 1.0 [1.0-1.0]", out)
        self.assertNotIn("clears", out)

    def test_lag_launches_get_fresh_seeded_folders_and_their_own_env(self):
        calls = []

        def launch(binary, data, script, file, extra, scratch):
            seeded = (data / "marker").exists()
            if data.name.startswith("seed-"):
                (data / "marker").write_text("seeded")
            calls.append((data.name, seeded, len(script), dict(extra)))
            return lag_result(3100.0 if extra else 100.0)

        with mock.patch.object(lag, "fixture", return_value=Path("f")), \
                mock.patch.object(lag, "launch", side_effect=launch):
            out = self.run_main(lag, ["--binary", f"A={self.binary}", "--binary", f"B={self.binary}",
                                      "--env", "B=TESSERA_PERF_INJECT_US=3000",
                                      "--runs", "2", "--scenario", "source-type"])
        inject = {"TESSERA_PERF_INJECT_US": "3000"}
        self.assertEqual(calls, [
            ("seed-A", False, 0, {}), ("seed-B", False, 0, inject),
            ("data-source-type-A-0", True, 2, {}), ("data-source-type-B-0", True, 2, inject),
            ("data-source-type-B-1", True, 2, inject), ("data-source-type-A-1", True, 2, {})])
        self.assertIn("text.dispatch_us.p50", out)
        self.assertIn("B 3100.0 [3100.0-3100.0] +3000.0% clears", out)


if __name__ == "__main__":
    unittest.main()
