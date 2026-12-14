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
            {"kind": "goto", "buffer_len": 10, "wall_ms": 20.0, "gpui_draw_us": {"p50": 1.0, "count": 1}},
            {"kind": "text", "count": 200, "wall_ms": 3000.0, "instructions_m": 400.0,
             "instructions_m_per_event": 2.0, "cpu_ms": None, "buffer_len": 210, "no_frame_count": 0,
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

    def test_summaries_keep_precision_and_require_explicit_metrics(self):
        runs = [{"a": 0.001, "b": 5}, {"a": 0.002, "b": 1}, {"a": 0.0015}]
        self.assertEqual(bench.summarize(runs), {"a": {"median": 0.0015, "min": 0.001, "max": 0.002}})
        with self.assertRaises(RuntimeError):
            bench.summarize(runs[:2], ["b", "c"])

    def test_failed_probe_never_produces_a_measurement(self):
        for output in ("", "not JSON", '{"window_ms": 1}'):
            failed = bench.subprocess.CompletedProcess([], 1, stdout=output)
            with self.subTest(output=output), mock.patch.object(bench.subprocess, "run", return_value=failed):
                with self.assertRaises(RuntimeError):
                    bench.run_once(Path("probe"), "app", Path("."), 1.0, [])

    def test_a_median_clears_before_display_rounding(self):
        base = bench.summarize([{"m": 0.001}, {"m": 0.002}])
        other = bench.summarize([{"m": 0.004}, {"m": 0.004}])
        self.assertEqual(bench.compare(base, other), {"m": {"delta_pct": 166.7, "clears": True}})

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

    def test_incomplete_or_inert_probes_cannot_report_a_speedup(self):
        script = lag.SCENARIOS["source-type"][2]
        self.assertEqual(lag.validate(script, lag_result(1)), 200)
        for change in ({"buffer_len": 10}, {"count": 199}, {"kind": "scroll-lines"},
                       {"no_frame_count": 200}):
            result = lag_result(1)
            result["steps"][1].update(change)
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                lag.validate(script, result)
        result = lag_result(1)
        result["steps"].pop()
        with self.assertRaises(RuntimeError):
            lag.validate(script, result)

    def test_scroll_probes_measure_both_scroll_units(self):
        steps = [{"kind": "scroll-lines", "count": 300, "no_frame_count": 1},
                 {"kind": "scroll-pages", "count": 50, "no_frame_count": 0}]
        self.assertEqual(lag.validate(lag.SCENARIOS["large-scroll"][2], {"steps": steps}), 350)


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

    def test_invalid_samples_fail_before_building_a_probe(self):
        for option, value in (("--runs", "0"), ("--runs-large", "-1"), ("--idle", "nan"),
                              ("--idle", "0"), ("--scenario", "typo")):
            with self.subTest(option=option, value=value), mock.patch.object(bench, "compile_probe") as compile_probe, \
                    mock.patch.object(bench, "fixture"), mock.patch.object(bench, "run_once", return_value=probe_result()):
                with self.assertRaises(SystemExit):
                    self.run_main(bench, ["--binary", str(self.binary), option, value])
                compile_probe.assert_not_called()

    def test_bench_rounds_rotate_and_each_binary_keeps_its_folder(self):
        calls = []

        def run_once(probe, binary, data, idle, files):
            calls.append((binary, data.name, idle))
            return probe_result(instructions_to_idle_m=2.0 if "B" in data.name else 1.0)

        report = Path(self.cache.name) / "report.json"
        with mock.patch.object(bench, "compile_probe", return_value=Path("probe")), \
                mock.patch.object(bench, "fixture", return_value=Path("f")) as fixture, \
                mock.patch.object(bench, "run_once", side_effect=run_once):
            out = self.run_main(bench, ["--binary", f"A={self.binary}", "--binary", f"B={self.binary}",
                                        "--runs", "3", "--scenario", "empty", "--json", str(report)])
        fixture.assert_not_called()
        self.assertEqual([(d, i) for _, d, i in calls], [
            ("empty-A", 1.0), ("empty-B", 1.0),  # seeds
            ("empty-A", 5.0), ("empty-B", 5.0), ("empty-B", 5.0), ("empty-A", 5.0),
            ("empty-A", 5.0), ("empty-B", 5.0)])
        self.assertIn("idle_interrupt_wakeups_per_s", out)
        self.assertIn("idle_package_wakeups_per_s", out)
        self.assertIn("idle_wakeups_per_s", out)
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
