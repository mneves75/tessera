#!/usr/bin/env python3
"""Formal verifier for Tessera's Unsaved-Work Close / Quit / Snapshot / Rescue lifecycle.

Covers the exact async state machine across:
  - crates/tessera/src/lifecycle.rs:
      quit_then (L274-402), take_snapshot (L768-911),
      payloads_hold_every_text (L420-456), payloads_are_current (L406-416),
      remove_payloads (L720-756), write_session (L1912-1946)
  - crates/tessera/src/commands/close.rs:
      close_windows_with_rescues (L109-205), ask_each (L420-477),
      rescue_and_close (L510-545), remove (L562-568), ClosingOnQuit (L211-220)
  - crates/tessera/src/rescue.rs:
      Batch::{prepare, preserve, check_current, roll_back, committed} (L207-314)
  - crates/tessera/src/main.rs:
      close_window (L442-455), close_instance (L416-432), never_empty (L471-550)

Two complementary formal engines (zero third-party Python dependencies; runs under `python3 -I`):
  1. Z3 SMT-LIB2 unbounded inductive prover (/opt/homebrew/bin/z3, QF_AUFLIA):
     Uses sound Skolemization over arbitrary symbolic `num_docs >= 1`, arbitrary
     document indices `d_bad, d0`, arbitrary versions/formats/payload IDs to prove
     all 4 safety invariants inductively (Base + every atomic transition Step are UNSAT),
     and confirms every broken/baseline negative control is SAT with a concrete witness.
  2. Exhaustive explicit-state interleaving model checker (BFS):
     Explores every reachable interleaving across all async `.await` suspension points
     under adversarial T2 edits, mid-quit new windows, concurrent Quit / close_window,
     background SnapshotTimer ticks, format changes, Cancel, and I/O failures,
     returning guaranteed shortest counterexample traces in Tessera's exact terms.
"""

from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass
import json
import os
import shutil
import subprocess
import sys
import time
from typing import Any


# ---------------------------------------------------------------------------
# Configuration / Variants
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class ModelConfig:
    """Feature flags toggling baseline (HEAD 028475e9) vs fixed (Track 2) guards."""

    name: str
    description: str
    # Guard 1a (close.rs:524-533): atomically re-verify every approved tab's
    # has_unsaved_edits() / (version, format) right before remove().
    atomic_pre_remove_recheck: bool = True
    # Guard 1b (lifecycle.rs:397-399): atomically re-scan cx.windows() and dirty
    # buffers before calling then(cx) / cx.quit().
    rescan_windows_before_quit: bool = True
    # Guard 2a (lifecycle.rs:274-302): app-global Quitting single-flight guard
    # preventing concurrent quit_then tasks.
    single_flight_quit: bool = True
    # Guard 2b (main.rs:442-455): per-window closing set preventing overlapping
    # close_window tasks on the same window (and refusing close_window during quit).
    per_window_closing_guard: bool = True
    # Guard 2c (close.rs:179-187): ref-counted ClosingOnQuit so an earlier close's
    # cx.defer never clears ClosingOnQuit while another close's remove() is active.
    refcounted_closing_on_quit: bool = True
    # Guard 3 (lifecycle.rs:728-742): keep Retired::Clean while session.xml names it
    # and Retired::Replaced while session.xml OR session.xml.bak names it.
    safe_payload_retirement: bool = True
    # Guard 4 (close.rs:540-543, rescue.rs:284-295): roll back written rescue files
    # when Batch::check_current fails.
    rollback_rescue_on_error: bool = True
    # Audit 0.5.1 (lifecycle.rs take_snapshot, tab_closed): a payload whose document no tab
    # shows any more retires as Retired::Clean at the next snapshot moment.
    retire_closed_payloads: bool = True


VARIANTS: dict[str, ModelConfig] = {
    "fixed": ModelConfig(
        name="fixed",
        description="Track 2 fixed lifecycle (all guards enabled)",
    ),
    "baseline": ModelConfig(
        name="baseline",
        description="HEAD 028475e9 before Track 2 fixes (Findings #1 and #2)",
        atomic_pre_remove_recheck=False,
        rescan_windows_before_quit=False,
        single_flight_quit=False,
        per_window_closing_guard=False,
        refcounted_closing_on_quit=False,
        retire_closed_payloads=False,
    ),
    "baseline_post_prompt_edit": ModelConfig(
        name="baseline_post_prompt_edit",
        description="Finding #1a: remove() lacks atomic pre-remove dirty/version recheck",
        atomic_pre_remove_recheck=False,
    ),
    "baseline_new_window_mid_quit": ModelConfig(
        name="baseline_new_window_mid_quit",
        description="Finding #1b: quit_then snapshots cx.windows() once without pre-quit rescan",
        rescan_windows_before_quit=False,
    ),
    "baseline_reentrant_quit": ModelConfig(
        name="baseline_reentrant_quit",
        description="Finding #2a/b: quit_then lacks app-global Quitting single-flight guard",
        single_flight_quit=False,
    ),
    "baseline_closing_on_quit_race": ModelConfig(
        name="baseline_closing_on_quit_race",
        description="Finding #2c: ClosingOnQuit uses non-ref-counted global + cx.defer clear",
        refcounted_closing_on_quit=False,
    ),
    "broken_early_payload_unlink": ModelConfig(
        name="broken_early_payload_unlink",
        description="Negative control: remove_payloads unlinks Retired::Replaced without checking session.xml.bak",
        safe_payload_retirement=False,
    ),
    "broken_skip_rescue_rollback": ModelConfig(
        name="broken_skip_rescue_rollback",
        description="Negative control: rescue_and_close skips Batch::roll_back on check_current failure",
        rollback_rescue_on_error=False,
    ),
}

NEGATIVE_CONTROL_VARIANTS = [
    "baseline_post_prompt_edit",
    "baseline_new_window_mid_quit",
    "baseline_reentrant_quit",
    "baseline_closing_on_quit_race",
    "broken_early_payload_unlink",
    "broken_skip_rescue_rollback",
]


# ---------------------------------------------------------------------------
# Engine 1: Z3 5.4.1 SMT-LIB2 Unbounded Inductive Verifier (QF_AUFLIA)
# ---------------------------------------------------------------------------
#
# Soundness of Skolemized QF_AUFLIA inductive verification:
#   To prove `forall S, S': (G(S) /\ forall d < N: P(S, d) /\ T(S, S')) => (G(S') /\ forall d < N': P(S', d))`:
#   Its negation is equivalent to:
#     exists S, S', d_bad: G(S) /\ (forall d < N: P(S, d)) /\ T(S, S') /\ (not G(S') \/ (0 <= d_bad < N' /\ not P(S', d_bad))).
#   Instantiating `forall d < N: P(S, d)` at the finite relevant terms `{d_bad, d0}`
#   (and instantiating any universal transition guard at `d_bad`) is a strictly weaker
#   premise; hence UNSAT of the QF_AUFLIA query is a mathematically sound proof of
#   the full universally quantified inductive step for ALL unbounded `N >= 1`, all
#   versions, all formats, and all payload IDs!

def resolve_z3_binary(explicit: str | None = None) -> str:
    candidates = [explicit] if explicit else [shutil.which("z3"), "/opt/homebrew/bin/z3", "/usr/local/bin/z3"]
    for path in candidates:
        if path and os.path.isfile(path) and os.access(path, os.X_OK):
            return path
    raise RuntimeError("z3 binary not found; install z3 or pass --z3-bin PATH")


def get_z3_version(z3_bin: str) -> str:
    proc = subprocess.run([z3_bin, "--version"], capture_output=True, text=True, check=True)
    return proc.stdout.strip()


ALL_STATE_VARS = [
    "num_docs",
    "doc_open",
    "doc_untitled",
    "doc_ver",
    "doc_fmt",
    "doc_saved_ver",
    "doc_saved_fmt",
    "doc_disc",
    "doc_disc_ver",
    "doc_disc_fmt",
    "doc_resc",
    "doc_resc_ver",
    "doc_resc_fmt",
    "doc_appr",
    "doc_appr_disc",
    "doc_appr_ver",
    "doc_appr_fmt",
    "payload_exists",
    "payload_doc",
    "payload_ver",
    "payload_fmt",
    "sess_pri_pid",
    "sess_pri_fmt",
    "sess_bak_pid",
    "sess_bak_fmt",
    "retired_clean",
    "retired_replaced",
    "exited",
    "rescue_enabled",
    "quitting_active",
    "quitting_flag",
    "timer_running",
    "active_removals",
    "closing_on_quit_depth",
    "rescue_batch_inflight",
    "pending_rescue_orphans",
]


def _smt_state_decls(suffix: str) -> str:
    s = suffix
    return f"""
(declare-const num_docs{s} Int)
(declare-const doc_open{s} (Array Int Bool))
(declare-const doc_untitled{s} (Array Int Bool))
(declare-const doc_ver{s} (Array Int Int))
(declare-const doc_fmt{s} (Array Int Int))
(declare-const doc_saved_ver{s} (Array Int Int))
(declare-const doc_saved_fmt{s} (Array Int Int))
(declare-const doc_disc{s} (Array Int Bool))
(declare-const doc_disc_ver{s} (Array Int Int))
(declare-const doc_disc_fmt{s} (Array Int Int))
(declare-const doc_resc{s} (Array Int Bool))
(declare-const doc_resc_ver{s} (Array Int Int))
(declare-const doc_resc_fmt{s} (Array Int Int))
(declare-const doc_appr{s} (Array Int Bool))
(declare-const doc_appr_disc{s} (Array Int Bool))
(declare-const doc_appr_ver{s} (Array Int Int))
(declare-const doc_appr_fmt{s} (Array Int Int))
(declare-const payload_exists{s} (Array Int Bool))
(declare-const payload_doc{s} (Array Int Int))
(declare-const payload_ver{s} (Array Int Int))
(declare-const payload_fmt{s} (Array Int Int))
(declare-const sess_pri_pid{s} (Array Int Int))
(declare-const sess_pri_fmt{s} (Array Int Int))
(declare-const sess_bak_pid{s} (Array Int Int))
(declare-const sess_bak_fmt{s} (Array Int Int))
(declare-const retired_clean{s} (Array Int Bool))
(declare-const retired_replaced{s} (Array Int Bool))
(declare-const exited{s} Bool)
(declare-const rescue_enabled{s} Bool)
(declare-const quitting_active{s} Int)
(declare-const quitting_flag{s} Bool)
(declare-const timer_running{s} Bool)
(declare-const active_removals{s} Int)
(declare-const closing_on_quit_depth{s} Int)
(declare-const rescue_batch_inflight{s} Bool)
(declare-const pending_rescue_orphans{s} Int)
"""


def _smt_inv_doc(suffix: str, d: str) -> str:
    """Invariants 1 & 2 instantiated for arbitrary symbolic document `d`."""
    s = suffix
    return f"""
(=> (and (<= 0 {d}) (< {d} num_docs{s}))
  (and
    ; Invariant 1: No Silent Data Loss
    (let ((dirty (or (not (= (select doc_ver{s} {d}) (select doc_saved_ver{s} {d})))
                     (not (= (select doc_fmt{s} {d}) (select doc_saved_fmt{s} {d}))))))
      (=> (and (or (not (select doc_open{s} {d})) exited{s}) dirty)
        (or
          (and (select doc_disc{s} {d})
               (= (select doc_disc_ver{s} {d}) (select doc_ver{s} {d}))
               (= (select doc_disc_fmt{s} {d}) (select doc_fmt{s} {d}))
               (=> (and (select doc_untitled{s} {d}) rescue_enabled{s})
                   (and (select doc_resc{s} {d})
                        (= (select doc_resc_ver{s} {d}) (select doc_ver{s} {d}))
                        (= (select doc_resc_fmt{s} {d}) (select doc_fmt{s} {d})))))
          (and exited{s}
               (> (select sess_pri_pid{s} {d}) 0)
               (select payload_exists{s} (select sess_pri_pid{s} {d}))
               (= (select payload_doc{s} (select sess_pri_pid{s} {d})) {d})
               (= (select payload_ver{s} (select sess_pri_pid{s} {d})) (select doc_ver{s} {d}))
               (= (select payload_fmt{s} (select sess_pri_pid{s} {d})) (select doc_fmt{s} {d}))))))
    ; Invariant 2: Session-Payload Referential Integrity
    (=> (> (select sess_pri_pid{s} {d}) 0)
        (and (select payload_exists{s} (select sess_pri_pid{s} {d}))
             (= (select payload_fmt{s} (select sess_pri_pid{s} {d})) (select sess_pri_fmt{s} {d}))))
    (=> (and (> (select sess_bak_pid{s} {d}) 0)
             (select retired_replaced{s} (select sess_bak_pid{s} {d})))
        (and (select payload_exists{s} (select sess_bak_pid{s} {d}))
             (= (select payload_fmt{s} (select sess_bak_pid{s} {d})) (select sess_bak_fmt{s} {d}))))))
"""


def _smt_inv_globals(suffix: str) -> str:
    """Invariants 3 & 4 over app-level globals."""
    s = suffix
    return f"""
(and
  (>= num_docs{s} 1)
  ; Invariant 3: Cancel / Failure Atomicity
  (>= pending_rescue_orphans{s} 0)
  (=> (not rescue_batch_inflight{s}) (= pending_rescue_orphans{s} 0))
  (=> (and (not exited{s}) (= quitting_active{s} 0)) (not quitting_flag{s}))
  ; Invariant 4: Single-Flight Termination & Guard Integrity
  (<= 0 quitting_active{s})
  (<= quitting_active{s} 1)
  (=> quitting_flag{s} (and (= quitting_active{s} 1) (not timer_running{s})))
  (>= active_removals{s} 0)
  (>= closing_on_quit_depth{s} 0)
  (=> (> active_removals{s} 0) (>= closing_on_quit_depth{s} active_removals{s}))
)
"""


def _frame_except(*changed: str) -> str:
    changed_set = set(changed)
    return "\n".join(f"(assert (= {v}_n {v}))" for v in ALL_STATE_VARS if v not in changed_set)


def build_z3_obligations(cfg: ModelConfig) -> list[tuple[str, str, str, str]]:
    """Return list of (name, invariant_label, assertions, witness_expr) for batched QF_AUFLIA."""
    obligations: list[tuple[str, str, str, str]] = []

    def add(name: str, inv_label: str, body: str, witness: str = "") -> None:
        obligations.append((name, inv_label, body, witness))

    # 0. Base case: Init(S) => Inv(S) for arbitrary symbolic d_bad
    add(
        "base_init",
        "All 4 invariants at initial state (unbounded num_docs >= 1)",
        f"""
(assert (>= num_docs 1))
(assert (=> (and (<= 0 d_bad) (< d_bad num_docs))
  (and (select doc_open d_bad)
       (= (select sess_pri_pid d_bad) 0)
       (= (select sess_bak_pid d_bad) 0))))
(assert (not exited))
(assert (= quitting_active 0))
(assert (not quitting_flag))
(assert (= active_removals 0))
(assert (= closing_on_quit_depth 0))
(assert (not rescue_batch_inflight))
(assert (= pending_rescue_orphans 0))
(assert (not (and {_smt_inv_globals('')} {_smt_inv_doc('', 'd_bad')})))
""",
    )

    # 1. Step: T2 plugin/CLI edit on any open doc d0 while not exited
    add(
        "step_t2_edit",
        "Inv 1-4 preserved by T2 edit on open doc d0",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert {_smt_inv_doc('', 'd0')})
(assert (not exited))
(assert (<= 0 d0)) (assert (< d0 num_docs))
(assert (select doc_open d0))
(assert (= doc_ver_n (store doc_ver d0 (+ (select doc_ver d0) 1))))
{_frame_except('doc_ver')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
    )

    # 2. Step: New window opens with a new dirty doc d_new = num_docs while not exited
    add(
        "step_open_new_window_doc",
        "Inv 1-4 preserved when new window opens dirty doc mid-quit",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (not exited))
(assert (= num_docs_n (+ num_docs 1)))
(assert (= doc_open_n (store doc_open num_docs true)))
(assert (= doc_ver_n (store doc_ver num_docs 1)))
(assert (= doc_saved_ver_n (store doc_saved_ver num_docs 0)))
(assert (= doc_fmt_n (store doc_fmt num_docs 0)))
(assert (= doc_saved_fmt_n (store doc_saved_fmt num_docs 0)))
(assert (= sess_pri_pid_n (store sess_pri_pid num_docs 0)))
(assert (= sess_bak_pid_n (store sess_bak_pid num_docs 0)))
{_frame_except('num_docs', 'doc_open', 'doc_ver', 'doc_saved_ver', 'doc_fmt', 'doc_saved_fmt', 'sess_pri_pid', 'sess_bak_pid')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
    )

    # 3. Step: rescue_and_close -> remove(d0) (commands/close.rs:524-533, 562-568)
    if cfg.atomic_pre_remove_recheck:
        pre_remove_guard = """
(let ((dirty_now (or (not (= (select doc_ver d0) (select doc_saved_ver d0)))
                     (not (= (select doc_fmt d0) (select doc_saved_fmt d0))))))
  (or
    (not dirty_now)
    (and (select doc_disc d0)
         (= (select doc_disc_ver d0) (select doc_ver d0))
         (= (select doc_disc_fmt d0) (select doc_fmt d0))
         (=> (and (select doc_untitled d0) rescue_enabled)
             (and (select doc_resc d0)
                  (= (select doc_resc_ver d0) (select doc_ver d0))
                  (= (select doc_resc_fmt d0) (select doc_fmt d0)))))))
"""
    else:
        # Baseline HEAD 028475e9: checks only prior approval + Batch::check_current (untitled discarded only)
        pre_remove_guard = """
(and
  (select doc_appr d0)
  (=> (and (select doc_appr_disc d0) (select doc_untitled d0) rescue_enabled)
      (and (select doc_disc d0)
           (= (select doc_disc_ver d0) (select doc_ver d0))
           (= (select doc_disc_fmt d0) (select doc_fmt d0))
           (select doc_resc d0)
           (= (select doc_resc_ver d0) (select doc_ver d0))
           (= (select doc_resc_fmt d0) (select doc_fmt d0)))))
"""
    add(
        "step_close_remove_tab",
        "Inv 1 (No Silent Data Loss) at commands/close.rs remove()",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert {_smt_inv_doc('', 'd0')})
(assert (not exited))
(assert (<= 0 d0)) (assert (< d0 num_docs))
(assert (select doc_open d0))
(assert {pre_remove_guard})
(assert (= doc_open_n (store doc_open d0 false)))
{_frame_except('doc_open')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(num_docs d0 (select doc_ver d0) (select doc_saved_ver d0) (select doc_open_n d0) (select doc_appr d0))",
    )

    # 4. Step: quit_then -> cx.quit() in non-snapshot mode (lifecycle.rs:283-288, 397-399)
    if cfg.rescan_windows_before_quit:
        quit_rescan_guard = """
(=> (and (<= 0 d_bad) (< d_bad num_docs))
  (or (not (select doc_open d_bad))
      (and (= (select doc_ver d_bad) (select doc_saved_ver d_bad))
           (= (select doc_fmt d_bad) (select doc_saved_fmt d_bad)))))
"""
    else:
        quit_rescan_guard = """
(and
  (<= 1 snap_num_docs)
  (<= snap_num_docs num_docs)
  (=> (and (<= 0 d_bad) (< d_bad snap_num_docs))
    (or (not (select doc_open d_bad))
        (and (= (select doc_ver d_bad) (select doc_saved_ver d_bad))
             (= (select doc_fmt d_bad) (select doc_saved_fmt d_bad))))))
"""
    add(
        "step_quit_non_snapshot_exit",
        "Inv 1 (No Silent Data Loss) at lifecycle.rs quit_then() non-snapshot cx.quit()",
        f"""
(declare-const snap_num_docs Int)
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (not exited))
(assert (= quitting_active 1))
(assert {quit_rescan_guard})
(assert (= exited_n true))
{_frame_except('exited')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(snap_num_docs num_docs d_bad (select doc_open d_bad) (select doc_ver d_bad) (select doc_saved_ver d_bad) exited_n)",
    )

    # 5. Step: quit_then -> cx.quit() in snapshot mode (lifecycle.rs:340-348)
    add(
        "step_quit_snapshot_exit",
        "Inv 1 (No Silent Data Loss) at lifecycle.rs quit_then() snapshot cx.quit()",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (not exited))
(assert (= quitting_active 1))
(assert quitting_flag)
; payloads_are_current(&frozen, cx) checks ALL open_buffers(cx) atomically in same cx.update turn
(assert (=> (and (<= 0 d_bad) (< d_bad num_docs))
  (let ((dirty (or (not (= (select doc_ver d_bad) (select doc_saved_ver d_bad)))
                   (not (= (select doc_fmt d_bad) (select doc_saved_fmt d_bad))))))
    (=> (and (select doc_open d_bad) dirty)
        (and (> (select sess_pri_pid d_bad) 0)
             (select payload_exists (select sess_pri_pid d_bad))
             (= (select payload_doc (select sess_pri_pid d_bad)) d_bad)
             (= (select payload_ver (select sess_pri_pid d_bad)) (select doc_ver d_bad))
             (= (select payload_fmt (select sess_pri_pid d_bad)) (select doc_fmt d_bad)))))))
(assert (= exited_n true))
{_frame_except('exited')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
    )

    # 6. Step: remove_payloads unlinks retired payload p0 (lifecycle.rs:720-756)
    if cfg.safe_payload_retirement:
        unlink_guard = """
(and
  (=> (and (<= 0 d_bad) (< d_bad num_docs)) (not (= (select sess_pri_pid d_bad) p0)))
  (=> (and (select retired_replaced p0) (<= 0 d_bad) (< d_bad num_docs))
      (not (= (select sess_bak_pid d_bad) p0))))
"""
    else:
        # Broken negative control: forgets to check session.xml.bak for Retired::Replaced!
        unlink_guard = """
(=> (and (<= 0 d_bad) (< d_bad num_docs)) (not (= (select sess_pri_pid d_bad) p0)))
"""
    add(
        "step_remove_retired_payload",
        "Inv 2 (Session-Payload Referential Integrity) at lifecycle.rs remove_payloads()",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (> p0 0))
(assert (select payload_exists p0))
(assert (or (select retired_clean p0) (select retired_replaced p0)))
(assert {unlink_guard})
(assert (= payload_exists_n (store payload_exists p0 false)))
{_frame_except('payload_exists')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(p0 d_bad (select retired_replaced p0) (select sess_bak_pid d_bad) (select payload_exists_n p0))",
    )

    # 7. Step: Batch::check_current failure & Batch::roll_back (close.rs:540-543, rescue.rs:284-295)
    if cfg.rollback_rescue_on_error:
        rollback_effect = """
(and (= rescue_batch_inflight_n false)
     (= pending_rescue_orphans_n 0))
"""
    else:
        rollback_effect = """
(and (= rescue_batch_inflight_n false)
     (= pending_rescue_orphans_n pending_rescue_orphans)
     (> pending_rescue_orphans 0))
"""
    add(
        "step_rescue_rollback_on_error",
        "Inv 3 (Cancel/Failure Atomicity) at close.rs rescue_and_close() rollback",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert rescue_batch_inflight)
(assert {rollback_effect})
{_frame_except('rescue_batch_inflight', 'pending_rescue_orphans')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(rescue_batch_inflight rescue_batch_inflight_n pending_rescue_orphans pending_rescue_orphans_n)",
    )

    # 8. Step: Concurrent quit_then entry (lifecycle.rs:274-302)
    quit_enter_guard = "(= quitting_active 0)" if cfg.single_flight_quit else "true"
    add(
        "step_quit_enter",
        "Inv 4 (Single-Flight Termination) at lifecycle.rs quit_then() entry",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (not exited))
(assert {quit_enter_guard})
(assert (= quitting_active_n (+ quitting_active 1)))
(assert (= quitting_flag_n true))
(assert (= timer_running_n false))
{_frame_except('quitting_active', 'quitting_flag', 'timer_running')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(quitting_active quitting_active_n quitting_flag_n timer_running_n)",
    )

    # 9. Step: quit_then cancel restores quitting=false & SnapshotTimer (lifecycle.rs:376-385)
    add(
        "step_quit_cancel",
        "Inv 3 & 4 at lifecycle.rs quit_then() Cancel restore",
        f"""
(declare-const timer_was_running Bool)
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (not exited))
(assert (> quitting_active 0))
(assert (= quitting_active_n (- quitting_active 1)))
(assert (= quitting_flag_n false))
(assert (= timer_running_n timer_was_running))
{_frame_except('quitting_active', 'quitting_flag', 'timer_running')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
    )

    # 10. Step: ClosingOnQuit deferred clear while another close's remove() is active (close.rs:179-187)
    if cfg.refcounted_closing_on_quit:
        defer_clear_effect = """
(and (= active_removals_n (- active_removals 1))
     (= closing_on_quit_depth_n (- closing_on_quit_depth 1)))
"""
    else:
        defer_clear_effect = """
(and (= active_removals_n (- active_removals 1))
     (= closing_on_quit_depth_n 0))
"""
    add(
        "step_closing_on_quit_defer_clear",
        "Inv 4 (ClosingOnQuit Guard Integrity) at close.rs:185-187 cx.defer",
        f"""
(assert {_smt_inv_globals('')})
(assert {_smt_inv_doc('', 'd_bad')})
(assert (> active_removals 0))
(assert (>= closing_on_quit_depth active_removals))
(assert {defer_clear_effect})
{_frame_except('active_removals', 'closing_on_quit_depth')}
(assert (not (and {_smt_inv_globals('_n')} {_smt_inv_doc('_n', 'd_bad')})))
""",
        witness="(active_removals active_removals_n closing_on_quit_depth closing_on_quit_depth_n)",
    )

    return obligations


def run_z3_suite(z3_bin: str, cfg: ModelConfig) -> dict[str, Any]:
    """Run all inductive proof obligations for `cfg` in a single batched Z3 process."""
    t0 = time.perf_counter()
    obligations = build_z3_obligations(cfg)

    header = (
        "(set-logic QF_AUFLIA)\n"
        "(set-option :produce-models true)\n"
        "(declare-const d_bad Int)\n"
        "(declare-const d0 Int)\n"
        "(declare-const p0 Int)\n"
        + _smt_state_decls("")
        + _smt_state_decls("_n")
    )
    chunks = [header]
    for idx, (name, _inv, body, _witness) in enumerate(obligations):
        chunks.append(f"; --- {name} ---")
        chunks.append("(push 1)")
        chunks.append(body)
        chunks.append(f'(echo "OBL:{idx}:{name}")')
        chunks.append("(check-sat)")
        chunks.append("(pop 1)")

    script = "\n".join(chunks) + "\n"
    proc = subprocess.run(
        [z3_bin, "-in", "-smt2"],
        input=script,
        capture_output=True,
        text=True,
        timeout=15.0,
    )
    if proc.returncode not in (0, 1):
        raise RuntimeError(f"z3 exited with {proc.returncode}: {proc.stderr.strip()}")

    lines = [line.strip() for line in proc.stdout.splitlines() if line.strip()]
    statuses: dict[int, str] = {}
    i = 0
    while i < len(lines):
        if lines[i].startswith("OBL:"):
            idx = int(lines[i].split(":")[1])
            statuses[idx] = lines[i + 1] if i + 1 < len(lines) else "unknown"
            i += 2
        else:
            i += 1

    # Extract concrete witnesses only for SAT obligations (cheap, only on negative controls / failures)
    results = []
    failed = []
    for idx, (name, inv_label, body, witness_expr) in enumerate(obligations):
        status = statuses.get(idx, "unknown")
        witness = ""
        if status == "sat" and witness_expr:
            w_script = header + body + f"\n(check-sat)\n(get-value {witness_expr})\n"
            w_proc = subprocess.run(
                [z3_bin, "-in", "-smt2"],
                input=w_script,
                capture_output=True,
                text=True,
                timeout=10.0,
            )
            w_lines = [ln.strip() for ln in w_proc.stdout.splitlines() if ln.strip()]
            witness = " ".join(w_lines[1:]) if len(w_lines) > 1 else ""
        entry = {
            "obligation": name,
            "invariant": inv_label,
            "status": status,
            "witness": witness,
        }
        results.append(entry)
        if status != "unsat":
            failed.append(entry)

    return {
        "engine": "z3-smt2-inductive (QF_AUFLIA)",
        "variant": cfg.name,
        "passed": len(failed) == 0,
        "obligations_checked": len(results),
        "failed": failed,
        "results": results,
        "seconds": round(time.perf_counter() - t0, 4),
    }


# ---------------------------------------------------------------------------
# Engine 2: Exhaustive Explicit-State Interleaving Model Checker (BFS)
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class BfsViolation:
    scenario: str
    invariant: str
    summary: str
    trace: list[str]
    states_explored: int


def _is_dirty(doc: tuple) -> bool:
    return doc[5] != doc[7] or doc[6] != doc[8]


def _check_bfs_invariants(
    state: tuple,
    scenario: str,
    cfg: ModelConfig,
    initial_timer_running: bool,
) -> tuple[str, str] | None:
    """Check all 4 critical safety invariants on an explicit BFS state."""
    (
        docs,
        wins_open,
        exited,
        quitting_flag,
        quitting_guard,
        timer_running,
        busy,
        closing_on_quit_count,
        active_removals,
        spurious_quit_on_empty,
        payload_map,
        disk_payloads,
        retired,
        ever_replaced_pids,
        sess_primary,
        sess_bak,
        sess_wiped_empty,
        rescued_disk,
        uncommitted_rescues,
        quits,
        wcloses,
        timer_actor,
        _budgets,
    ) = state

    disk_by_pid = {p[0]: p for p in disk_payloads}
    sess_pri_by_doc = {e[0]: (e[1], e[2]) for e in sess_primary}

    # --- Invariant 1: No Silent Data Loss ---
    for doc in docs:
        doc_id, name, is_untitled, _win, is_open, ver, fmt, _sv, _sf, dv, df, rv, rf = doc
        if (not is_open or exited) and _is_dirty(doc):
            explicitly_discarded = (dv == ver and df == fmt) and (
                (not is_untitled) or (rv == ver and rf == fmt)
            )
            snap_preserved = False
            if exited and doc_id in sess_pri_by_doc:
                pid, sfmt = sess_pri_by_doc[doc_id]
                if pid > 0 and pid in disk_by_pid:
                    rec = disk_by_pid[pid]
                    if rec[1] == doc_id and rec[2] == ver and rec[3] == fmt and sfmt == fmt:
                        snap_preserved = True
            if not explicitly_discarded and not snap_preserved:
                reason = "app exited via cx.quit()" if exited else "tab closed via remove()"
                return (
                    "Invariant 1: No Silent Data Loss",
                    f"Dirty document `{name}` (version={ver}, format={fmt}, untitled={is_untitled}) "
                    f"was lost when {reason}: neither saved, nor explicitly discarded at (v={ver}, f={fmt})"
                    f"{' with verified rescue' if is_untitled else ''}, nor backed by a current payload in session.xml.",
                )

    # --- Invariant 2: Session-Payload Referential Integrity ---
    for doc_id, pid, sfmt in sess_primary:
        if pid > 0:
            if pid not in disk_by_pid:
                return (
                    "Invariant 2: Session-Payload Referential Integrity",
                    f"session.xml references payload #{pid} for doc {doc_id}, but backup/ payload #{pid} was unlinked from disk.",
                )
            if disk_by_pid[pid][3] != sfmt:
                return (
                    "Invariant 2: Session-Payload Referential Integrity",
                    f"session.xml records format={sfmt} for payload #{pid}, but backup/ holds format={disk_by_pid[pid][3]}.",
                )
    # Retired::Clean payloads are intentionally unlinked once session.xml no longer names
    # them (lifecycle.rs:138-141, Buffer.cpp:1413-1425). Retired::Replaced payloads must
    # stay on disk while EITHER session.xml OR session.xml.bak names them (lifecycle.rs:142-144).
    replaced_set = set(ever_replaced_pids)
    for doc_id, pid, sfmt in sess_bak:
        if pid > 0 and pid in replaced_set and pid not in disk_by_pid:
            return (
                "Invariant 2: Session-Payload Referential Integrity",
                f"session.xml.bak references Retired::Replaced payload #{pid} (format={sfmt}) for doc {doc_id}, "
                f"but remove_payloads unlinked it from backup/ while session.xml.bak still names it.",
            )

    # --- Invariant 3: Cancel / Failure Atomicity ---
    any_rescue_inflight = any(q[0] in ("CLOSE_RESCUE_PRESERVE", "CLOSE_CHECK_AND_REMOVE") for q in quits) or any(
        w[0] in ("WC_RESCUE_PRESERVE", "WC_CHECK_AND_REMOVE") for w in wcloses
    )
    if not any_rescue_inflight and len(uncommitted_rescues) > 0:
        return (
            "Invariant 3: Cancel / Failure Atomicity",
            f"Rescue batch failed or cancelled without rolling back {len(uncommitted_rescues)} written rescue file(s) in rescued/.",
        )

    any_quit_in_snap = any(q[0].startswith("SNAP_") for q in quits)
    any_quit_active = any(q[0] not in ("IDLE", "DONE", "CANCELLED") for q in quits)
    if (not exited) and (not any_quit_active):
        if quitting_flag:
            return (
                "Invariant 3: Cancel / Failure Atomicity",
                "All quit_then tasks cancelled/failed without exiting, yet Lifecycle::quitting remained true (permanently blocking SnapshotTimer).",
            )
        if initial_timer_running and (not timer_running):
            return (
                "Invariant 3: Cancel / Failure Atomicity",
                "Quit was cancelled without exiting, yet SnapshotTimer was not restarted.",
            )

    # --- Invariant 4: Single-Flight Termination & Guard Integrity ---
    if any_quit_in_snap and (not quitting_flag or timer_running):
        return (
            "Invariant 4: Single-Flight Termination",
            f"A quit_then task is mid-snapshot/readback/commit, yet Lifecycle::quitting={quitting_flag} "
            f"and SnapshotTimer running={timer_running} (concurrent Quit cancel corrupted quit freeze).",
        )
    if sess_wiped_empty:
        return (
            "Invariant 4: Single-Flight Termination",
            "Concurrent quit_then #2 captured an empty post-close session (after Quit #1 closed tabs and never_empty spawned a blank tab) "
            "and overwrote session.xml with an empty session.",
        )
    if active_removals > 0 and closing_on_quit_count == 0:
        return (
            "Invariant 4: Single-Flight Termination",
            "ClosingOnQuit global was cleared by an earlier close's cx.defer while another close's remove() / RemovedItem observer was still active.",
        )
    if spurious_quit_on_empty:
        return (
            "Invariant 4: Single-Flight Termination",
            "never_empty() saw ClosingOnQuit==false during an active close_all_windows remove() and spuriously triggered quit_on_empty.",
        )

    return None


def _run_bfs_scenario(
    scenario_name: str,
    init_state: tuple,
    cfg: ModelConfig,
    allow_snapshot_mode: bool,
    allow_second_quit: bool,
    allow_win_close: bool,
    allow_timer: bool,
    allow_format_change: bool,
    allow_new_window: bool,
    allow_external_corrupt: bool,
    max_states: int = 120_000,
) -> tuple[BfsViolation | None, int]:
    """Exhaustive shortest-path BFS over all reachable async interleavings."""
    initial_timer_running = bool(init_state[5])
    visited: set[tuple] = {init_state}
    nodes: list[tuple[int, str]] = [(-1, "Initial state")]
    queue: deque[tuple[tuple, int]] = deque([(init_state, 0)])

    def reconstruct(idx: int) -> list[str]:
        out: list[str] = []
        while idx > 0:
            parent_idx, label = nodes[idx]
            out.append(label)
            idx = parent_idx
        out.reverse()
        return out

    def enqueue(next_state: tuple, parent_idx: int, label: str) -> BfsViolation | None:
        if next_state in visited:
            return None
        visited.add(next_state)
        viol = _check_bfs_invariants(next_state, scenario_name, cfg, initial_timer_running)
        if viol is not None:
            trace = reconstruct(parent_idx) + [label]
            return BfsViolation(
                scenario=scenario_name,
                invariant=viol[0],
                summary=viol[1],
                trace=trace,
                states_explored=len(visited),
            )
        if len(visited) <= max_states:
            new_idx = len(nodes)
            nodes.append((parent_idx, label))
            queue.append((next_state, new_idx))
            return None
        return BfsViolation(
            scenario=scenario_name,
            invariant="BFS_COMPLETE",
            summary=f"BFS state cap ({max_states}) reached before exhaustive exploration",
            trace=reconstruct(parent_idx) + [label],
            states_explored=len(visited),
        )

    while queue:
        state, node_idx = queue.popleft()
        (
            docs,
            wins_open,
            exited,
            quitting_flag,
            quitting_guard,
            timer_running,
            busy,
            closing_on_quit_count,
            active_removals,
            spurious_quit_on_empty,
            payload_map,
            disk_payloads,
            retired,
            ever_replaced_pids,
            sess_primary,
            sess_bak,
            sess_wiped_empty,
            rescued_disk,
            uncommitted_rescues,
            quits,
            wcloses,
            timer_actor,
            budgets,
        ) = state

        if exited:
            continue

        edits_left, opens_left, corrupts_left, next_pid, next_rid = budgets
        pmap = {e[0]: e for e in payload_map}
        disk_by_pid = {p[0]: p for p in disk_payloads}

        def replace_state(**kw: Any) -> tuple:
            vals = {
                "docs": docs,
                "wins_open": wins_open,
                "exited": exited,
                "quitting_flag": quitting_flag,
                "quitting_guard": quitting_guard,
                "timer_running": timer_running,
                "busy": busy,
                "closing_on_quit_count": closing_on_quit_count,
                "active_removals": active_removals,
                "spurious_quit_on_empty": spurious_quit_on_empty,
                "payload_map": payload_map,
                "disk_payloads": disk_payloads,
                "retired": retired,
                "ever_replaced_pids": ever_replaced_pids,
                "sess_primary": sess_primary,
                "sess_bak": sess_bak,
                "sess_wiped_empty": sess_wiped_empty,
                "rescued_disk": rescued_disk,
                "uncommitted_rescues": uncommitted_rescues,
                "quits": quits,
                "wcloses": wcloses,
                "timer_actor": timer_actor,
                "budgets": budgets,
            }
            vals.update(kw)
            return (
                vals["docs"],
                vals["wins_open"],
                vals["exited"],
                vals["quitting_flag"],
                vals["quitting_guard"],
                vals["timer_running"],
                vals["busy"],
                vals["closing_on_quit_count"],
                vals["active_removals"],
                vals["spurious_quit_on_empty"],
                vals["payload_map"],
                vals["disk_payloads"],
                vals["retired"],
                vals["ever_replaced_pids"],
                vals["sess_primary"],
                vals["sess_bak"],
                vals["sess_wiped_empty"],
                vals["rescued_disk"],
                vals["uncommitted_rescues"],
                vals["quits"],
                vals["wcloses"],
                vals["timer_actor"],
                vals["budgets"],
            )

        def capture_session_tuple(use_payloads: dict[int, tuple] | None) -> tuple:
            entries = []
            for d in docs:
                if not d[4]:
                    continue
                if d[2] and not _is_dirty(d):
                    continue
                if use_payloads is not None and d[0] in use_payloads:
                    _, pid, _v, pfmt = use_payloads[d[0]]
                    entries.append((d[0], pid, pfmt))
                else:
                    entries.append((d[0], 0, d[6]))
            return tuple(entries)

        def do_remove_payloads(
            cur_disk: tuple,
            cur_retired: tuple,
            cur_pri: tuple,
            cur_bak: tuple,
        ) -> tuple[tuple, tuple]:
            pri_pids = {e[1] for e in cur_pri if e[1] > 0}
            bak_pids = {e[1] for e in cur_bak if e[1] > 0}
            disk_dict = {p[0]: p for p in cur_disk}
            kept_retired = []
            for kind, pid in cur_retired:
                if cfg.safe_payload_retirement:
                    still_named = (pid in pri_pids) if kind == "Clean" else (pid in pri_pids or pid in bak_pids)
                else:
                    still_named = pid in pri_pids
                if still_named:
                    kept_retired.append((kind, pid))
                else:
                    disk_dict.pop(pid, None)
            return tuple(sorted(disk_dict.values())), tuple(kept_retired)

        # ------------------------------------------------------------------
        # 1. Adversarial Environment Events
        # ------------------------------------------------------------------
        if edits_left > 0:
            for i, d in enumerate(docs):
                if not d[4]:
                    continue
                if d[5] < 2:
                    new_d = d[:5] + (d[5] + 1,) + d[6:]
                    new_docs = docs[:i] + (new_d,) + docs[i + 1 :]
                    ns = replace_state(
                        docs=new_docs,
                        budgets=(edits_left - 1, opens_left, corrupts_left, next_pid, next_rid),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"T2 plugin/CLI edit on `{d[1]}` (version {d[5]} -> {d[5]+1}, has_unsaved_edits=true)",
                    )
                    if v:
                        return v, len(visited)

                if allow_format_change and d[6] == 0:
                    new_d = d[:6] + (1,) + d[7:]
                    new_docs = docs[:i] + (new_d,) + docs[i + 1 :]
                    ns = replace_state(
                        docs=new_docs,
                        budgets=(edits_left - 1, opens_left, corrupts_left, next_pid, next_rid),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Encoding/format change on `{d[1]}` (format 0 -> 1, triggers Retired::Replaced on next snapshot)",
                    )
                    if v:
                        return v, len(visited)

                if allow_format_change and _is_dirty(d) and not d[2]:
                    new_d = d[:7] + (d[5], d[6]) + d[9:]
                    new_docs = docs[:i] + (new_d,) + docs[i + 1 :]
                    ns = replace_state(
                        docs=new_docs,
                        budgets=(edits_left - 1, opens_left, corrupts_left, next_pid, next_rid),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"User saves `{d[1]}` clean (has_unsaved_edits=false, triggers Retired::Clean on next snapshot)",
                    )
                    if v:
                        return v, len(visited)

        if allow_new_window and opens_left > 0 and any(q[0] not in ("IDLE", "DONE", "CANCELLED") for q in quits):
            new_win = max(wins_open) + 1 if wins_open else 1
            new_doc_id = len(docs)
            new_doc = (new_doc_id, "c.txt", False, new_win, True, 1, 0, 0, 0, -1, -1, -1, -1)
            ns = replace_state(
                docs=docs + (new_doc,),
                wins_open=wins_open + (new_win,),
                budgets=(edits_left, opens_left - 1, corrupts_left, next_pid, next_rid),
            )
            v = enqueue(
                ns,
                node_idx,
                f"Finder/CLI opens new window W{new_win} with dirty document `c.txt` (version=1) mid-quit",
            )
            if v:
                return v, len(visited)

        if allow_external_corrupt and corrupts_left > 0:
            for q_idx, q in enumerate(quits):
                if q[0] == "SNAP_WAIT_READBACK":
                    new_q = ("CLOSE_CAPTURE_SESSION", q[1], q[2], 0, q[4], 0, (), (), (), (), (), ())
                    new_quits = quits[:q_idx] + (new_q,) + quits[q_idx + 1 :]
                    ns = replace_state(
                        quits=new_quits,
                        budgets=(edits_left, opens_left, corrupts_left - 1, next_pid, next_rid),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: payloads_hold_every_text() readback fails (lifecycle.rs:314-319) -> falls through to NoBackupDoSaveFile",
                    )
                    if v:
                        return v, len(visited)

        # ------------------------------------------------------------------
        # 2. Background SnapshotTimer (lifecycle.rs:208-247, 768-911)
        # ------------------------------------------------------------------
        if allow_timer:
            t_pc, t_jobs, t_changed, t_written = timer_actor
            if t_pc == "IDLE" and timer_running:
                if (not quitting_flag) and (not busy):
                    jobs = []
                    new_pmap = dict(pmap)
                    new_retired = list(retired)
                    deleted = False
                    for d in docs:
                        if not d[4]:
                            # A closed document's payload retires like a clean one's
                            # (lifecycle.rs take_snapshot, audit 0.5.1).
                            closed = new_pmap.get(d[0])
                            if cfg.retire_closed_payloads and closed is not None:
                                new_pmap.pop(d[0])
                                new_retired.append(("Clean", closed[1]))
                                deleted = True
                            continue
                        doc_id, _name, _unt, _w, _op, ver, fmt, _sv, _sf, *_ = d
                        known = new_pmap.get(doc_id)
                        if not _is_dirty(d):
                            if known is not None:
                                new_pmap.pop(doc_id)
                                new_retired.append(("Clean", known[1]))
                                deleted = True
                            continue
                        if known is not None and known[2] == ver and known[3] == fmt:
                            continue
                        if known is not None and known[3] == fmt:
                            existing = known[1]
                            replaces = 0
                        elif known is not None and known[3] != fmt:
                            existing = 0
                            replaces = known[1]
                        else:
                            existing = 0
                            replaces = 0
                        jobs.append((doc_id, existing, replaces, ver, fmt))
                    if jobs or deleted:
                        ns = replace_state(
                            busy=True,
                            payload_map=tuple(sorted(new_pmap.values())),
                            retired=tuple(new_retired),
                            timer_actor=("BG_WRITE_PAYLOADS", tuple(jobs), deleted, ()),
                        )
                        v = enqueue(
                            ns,
                            node_idx,
                            f"SnapshotTimer: take_snapshot(false) acquires busy=true, queues {len(jobs)} payload job(s) (lifecycle.rs:768-845)",
                        )
                        if v:
                            return v, len(visited)
            elif t_pc == "BG_WRITE_PAYLOADS":
                new_disk = dict(disk_by_pid)
                new_pmap = dict(pmap)
                new_retired = list(retired)
                new_ever_rep = set(ever_replaced_pids)
                changed = t_changed
                pid_alloc = next_pid
                for doc_id, existing, replaces, ver, fmt in t_jobs:
                    if existing > 0:
                        pid = existing
                    else:
                        pid = pid_alloc
                        pid_alloc += 1
                        changed = True
                    new_disk[pid] = (pid, doc_id, ver, fmt)
                    if replaces > 0:
                        new_retired.append(("Replaced", replaces))
                        new_ever_rep.add(replaces)
                    new_pmap[doc_id] = (doc_id, pid, ver, fmt)
                next_pc = "BG_WRITE_SESSION" if changed else "BG_DONE"
                ns = replace_state(
                    disk_payloads=tuple(sorted(new_disk.values())),
                    payload_map=tuple(sorted(new_pmap.values())),
                    retired=tuple(new_retired),
                    ever_replaced_pids=tuple(sorted(new_ever_rep)),
                    timer_actor=(next_pc, (), changed, ()),
                    budgets=(edits_left, opens_left, corrupts_left, pid_alloc, next_rid),
                )
                v = enqueue(
                    ns,
                    node_idx,
                    "SnapshotTimer: background write_payload finished, updated Lifecycle::payloads (lifecycle.rs:862-882)",
                )
                if v:
                    return v, len(visited)
            elif t_pc == "BG_WRITE_SESSION":
                new_pri = capture_session_tuple(pmap)
                new_bak = sess_primary if len(sess_primary) > 0 else sess_bak
                ns = replace_state(
                    sess_primary=new_pri,
                    sess_bak=new_bak,
                    timer_actor=("BG_REMOVE_PAYLOADS", (), False, ()),
                )
                v = enqueue(
                    ns,
                    node_idx,
                    "SnapshotTimer: write_session backed up session.xml -> session.xml.bak and published new session.xml (lifecycle.rs:889-891, 1919-1944)",
                )
                if v:
                    return v, len(visited)

                ns_err = replace_state(busy=False, timer_actor=("IDLE", (), False, ()))
                v = enqueue(
                    ns_err,
                    node_idx,
                    "SnapshotTimer: write_session failed -> skipped remove_payloads, dropped Busy (lifecycle.rs:892-907)",
                )
                if v:
                    return v, len(visited)
            elif t_pc == "BG_REMOVE_PAYLOADS":
                new_disk, kept_retired = do_remove_payloads(disk_payloads, retired, sess_primary, sess_bak)
                ns = replace_state(
                    busy=False,
                    disk_payloads=new_disk,
                    retired=kept_retired,
                    timer_actor=("IDLE", (), False, ()),
                )
                v = enqueue(
                    ns,
                    node_idx,
                    "SnapshotTimer: remove_payloads unlinked eligible retired payloads, dropped Busy (lifecycle.rs:896-907)",
                )
                if v:
                    return v, len(visited)
            elif t_pc == "BG_DONE":
                ns = replace_state(busy=False, timer_actor=("IDLE", (), False, ()))
                v = enqueue(ns, node_idx, "SnapshotTimer: take_snapshot finished with no session change, dropped Busy")
                if v:
                    return v, len(visited)

        # ------------------------------------------------------------------
        # 3. Quit Actors (lifecycle.rs:274-402, commands/close.rs:109-205)
        # ------------------------------------------------------------------
        for q_idx, q in enumerate(quits):
            if q_idx > 0 and not allow_second_quit:
                continue
            (
                q_pc,
                q_snap,
                q_timer_was,
                q_rounds,
                q_wins,
                q_ask_idx,
                q_ask_order,
                q_approved,
                q_discarded,
                q_resc_written,
                q_frozen,
                q_cap_sess,
            ) = q

            def set_q(new_q: tuple, **extra: Any) -> tuple:
                return replace_state(quits=quits[:q_idx] + (new_q,) + quits[q_idx + 1 :], **extra)

            if q_pc == "IDLE":
                if q_idx == 1 and quits[0][0] in ("IDLE", "DONE", "CANCELLED"):
                    continue
                if cfg.single_flight_quit and quitting_guard:
                    new_q = ("CANCELLED",) + q[1:]
                    ns = set_q(new_q)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: quit_then() blocked by app-global Quitting single-flight guard -> returns false",
                    )
                    if v:
                        return v, len(visited)
                    continue

                if allow_snapshot_mode and q_snap:
                    new_q = ("SNAP_WAIT_BUSY", True, timer_running, 2, wins_open, 0, (), (), (), (), (), ())
                    ns = set_q(new_q, quitting_flag=True, quitting_guard=True, timer_running=False)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: quit_then() enters snapshot mode (stop_timer -> was={timer_running}, quitting=true, lifecycle.rs:301-302)",
                    )
                    if v:
                        return v, len(visited)
                else:
                    cap = capture_session_tuple(None)
                    order = tuple(d[0] for d in docs if d[4] and d[3] in wins_open)
                    new_q = ("CLOSE_ASKING", False, False, 0, wins_open, 0, order, (), (), (), (), cap)
                    ns = set_q(new_q, quitting_guard=True)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: quit_then() snapshots windows={wins_open} & captures session ({len(cap)} entries), enters close_windows_with_rescues (lifecycle.rs:283-288, 352-366)",
                    )
                    if v:
                        return v, len(visited)

            elif q_pc == "SNAP_WAIT_BUSY":
                if not busy:
                    new_disk = dict(disk_by_pid)
                    new_pmap = dict(pmap)
                    new_retired = list(retired)
                    new_ever_rep = set(ever_replaced_pids)
                    pid_alloc = next_pid
                    for d in docs:
                        if not d[4]:
                            continue
                        doc_id, _nm, _unt, _w, _op, ver, fmt, *_ = d
                        known = new_pmap.get(doc_id)
                        if not _is_dirty(d):
                            if known is not None:
                                new_pmap.pop(doc_id)
                                new_retired.append(("Clean", known[1]))
                            continue
                        if known is not None and known[2] == ver and known[3] == fmt:
                            continue
                        if known is not None and known[3] == fmt:
                            pid = known[1]
                        else:
                            if known is not None:
                                new_retired.append(("Replaced", known[1]))
                                new_ever_rep.add(known[1])
                            pid = pid_alloc
                            pid_alloc += 1
                        new_disk[pid] = (pid, doc_id, ver, fmt)
                        new_pmap[doc_id] = (doc_id, pid, ver, fmt)
                    frozen = tuple(sorted(new_pmap.values()))
                    new_q = ("SNAP_WAIT_READBACK",) + q[1:10] + (frozen, q[11])
                    ns = set_q(
                        new_q,
                        disk_payloads=tuple(sorted(new_disk.values())),
                        payload_map=frozen,
                        retired=tuple(new_retired),
                        ever_replaced_pids=tuple(sorted(new_ever_rep)),
                        budgets=(edits_left, opens_left, corrupts_left, pid_alloc, next_rid),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: take_snapshot(true) finished, froze {len(frozen)} payload(s), awaiting payloads_hold_every_text (lifecycle.rs:309-316)",
                    )
                    if v:
                        return v, len(visited)

            elif q_pc == "SNAP_WAIT_READBACK":
                frozen_map = {e[0]: e for e in q_frozen}
                all_hold = True
                for d in docs:
                    if d[4] and _is_dirty(d):
                        rec = frozen_map.get(d[0])
                        if rec is None or rec[2] != d[5] or rec[3] != d[6] or rec[1] not in disk_by_pid:
                            all_hold = False
                            break
                        dp = disk_by_pid[rec[1]]
                        if dp[2] != d[5] or dp[3] != d[6]:
                            all_hold = False
                            break
                if all_hold:
                    new_q = ("SNAP_WAIT_WRITE_SESSION",) + q[1:]
                    ns = set_q(new_q)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: payloads_hold_every_text() verified all payloads, awaiting write_session (lifecycle.rs:314-335)",
                    )
                    if v:
                        return v, len(visited)
                else:
                    new_q = ("CLOSE_CAPTURE_SESSION",) + q[1:3] + (0,) + q[4:]
                    ns = set_q(new_q)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: payloads_hold_every_text() returned false -> falls through to NoBackupDoSaveFile (lifecycle.rs:314-319)",
                    )
                    if v:
                        return v, len(visited)

            elif q_pc == "SNAP_WAIT_WRITE_SESSION":
                frozen_map = {e[0]: e for e in q_frozen}
                new_pri = capture_session_tuple(frozen_map)
                new_bak = sess_primary if len(sess_primary) > 0 else sess_bak
                new_disk, kept_retired = do_remove_payloads(disk_payloads, retired, new_pri, new_bak)

                still_current = True
                for d in docs:
                    if d[4] and _is_dirty(d):
                        rec = frozen_map.get(d[0])
                        if rec is None or rec[2] != d[5] or rec[3] != d[6]:
                            still_current = False
                            break
                if still_current:
                    new_q = ("DONE",) + q[1:]
                    ns = set_q(
                        new_q,
                        exited=True,
                        sess_primary=new_pri,
                        sess_bak=new_bak,
                        disk_payloads=new_disk,
                        retired=kept_retired,
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: write_session + remove_payloads + payloads_are_current()==true -> calls cx.quit() (lifecycle.rs:326-348)",
                    )
                    if v:
                        return v, len(visited)
                else:
                    if q_rounds > 1:
                        new_q = ("SNAP_WAIT_BUSY",) + q[1:3] + (q_rounds - 1,) + q[4:]
                        ns = set_q(
                            new_q,
                            sess_primary=new_pri,
                            sess_bak=new_bak,
                            disk_payloads=new_disk,
                            retired=kept_retired,
                        )
                        v = enqueue(
                            ns,
                            node_idx,
                            f"Quit #{q_idx+1}: payloads_are_current()==false (late edit!) -> retries snapshot round (lifecycle.rs:340-350)",
                        )
                        if v:
                            return v, len(visited)
                    else:
                        new_q = ("CLOSE_CAPTURE_SESSION",) + q[1:3] + (0,) + q[4:]
                        ns = set_q(
                            new_q,
                            sess_primary=new_pri,
                            sess_bak=new_bak,
                            disk_payloads=new_disk,
                            retired=kept_retired,
                        )
                        v = enqueue(
                            ns,
                            node_idx,
                            f"Quit #{q_idx+1}: QUIT_ROUNDS exhausted -> falls through to NoBackupDoSaveFile (lifecycle.rs:350-366)",
                        )
                        if v:
                            return v, len(visited)

            elif q_pc == "CLOSE_CAPTURE_SESSION":
                cap = capture_session_tuple(None)
                order = tuple(d[0] for d in docs if d[4] and d[3] in q_wins)
                new_q = ("CLOSE_ASKING", q_snap, q_timer_was, 0, q_wins, 0, order, (), (), (), (), cap)
                ns = set_q(new_q)
                v = enqueue(
                    ns,
                    node_idx,
                    f"Quit #{q_idx+1}: captured session & entered close_windows_with_rescues (lifecycle.rs:352-366)",
                )
                if v:
                    return v, len(visited)

            elif q_pc == "CLOSE_ASKING":
                if q_ask_idx >= len(q_ask_order):
                    to_rescue = []
                    for d_id, d_ver, d_fmt in q_discarded:
                        d = docs[d_id]
                        if d[4] and d[2] and _is_dirty(d):
                            to_rescue.append((d_id, d[5], d[6]))
                    new_q = ("CLOSE_RESCUE_PRESERVE",) + q[1:9] + (tuple(to_rescue),) + q[10:]
                    ns = set_q(new_q)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: ask_each finished, Batch::prepare queued {len(to_rescue)} untitled rescue(s) (close.rs:516-523)",
                    )
                    if v:
                        return v, len(visited)
                else:
                    doc_id = q_ask_order[q_ask_idx]
                    d = docs[doc_id]
                    if (not d[4]) or (not _is_dirty(d)):
                        appr = q_approved + ((doc_id, d[5], d[6], False),)
                        new_q = q[:5] + (q_ask_idx + 1, q_ask_order, appr, q_discarded) + q[9:]
                        ns = set_q(new_q)
                        v = enqueue(
                            ns,
                            node_idx,
                            f"Quit #{q_idx+1}: ask_each sees `{d[1]}` clean (version={d[5]}), passes without prompt (close.rs:428-431)",
                        )
                        if v:
                            return v, len(visited)
                    else:
                        # Choice 1: Yes (save succeeds)
                        saved_d = d[:7] + (d[5], d[6]) + d[9:]
                        new_docs = docs[:doc_id] + (saved_d,) + docs[doc_id + 1 :]
                        appr_yes = q_approved + ((doc_id, d[5], d[6], False),)
                        new_q_yes = q[:5] + (q_ask_idx + 1, q_ask_order, appr_yes, q_discarded) + q[9:]
                        ns_yes = set_q(new_q_yes, docs=new_docs)
                        v = enqueue(
                            ns_yes,
                            node_idx,
                            f"Quit #{q_idx+1}: ask_each answers Yes on `{d[1]}` -> save_document succeeds (version={d[5]} saved, close.rs:445-465)",
                        )
                        if v:
                            return v, len(visited)

                        # Choice 2: Yes (save fails)
                        other_quit_active = any(
                            idx != q_idx and oq[0] not in ("IDLE", "DONE", "CANCELLED")
                            for idx, oq in enumerate(quits)
                        )
                        new_q_fail = ("CANCELLED",) + q[1:]
                        ns_fail = set_q(
                            new_q_fail,
                            quitting_flag=False,
                            quitting_guard=other_quit_active if cfg.single_flight_quit else quitting_guard,
                            timer_running=True if q_timer_was else timer_running,
                        )
                        v = enqueue(
                            ns_fail,
                            node_idx,
                            f"Quit #{q_idx+1}: ask_each Yes save_document fails on `{d[1]}` -> aborts close, restores quitting=false & SnapshotTimer (close.rs:458-462, lifecycle.rs:376-385)",
                        )
                        if v:
                            return v, len(visited)

                        # Choice 3: No (discard at exact current version/format)
                        disc_d = d[:9] + (d[5], d[6]) + d[11:]
                        new_docs_no = docs[:doc_id] + (disc_d,) + docs[doc_id + 1 :]
                        appr_no = q_approved + ((doc_id, d[5], d[6], True),)
                        disc_list = q_discarded + ((doc_id, d[5], d[6]),)
                        new_q_no = q[:5] + (q_ask_idx + 1, q_ask_order, appr_no, disc_list) + q[9:]
                        ns_no = set_q(new_q_no, docs=new_docs_no)
                        v = enqueue(
                            ns_no,
                            node_idx,
                            f"Quit #{q_idx+1}: ask_each answers No (discard) on `{d[1]}` at (version={d[5]}, format={d[6]}) (close.rs:466-472)",
                        )
                        if v:
                            return v, len(visited)

                        # Choice 4: Cancel
                        new_q_cancel = ("CANCELLED",) + q[1:]
                        ns_cancel = set_q(
                            new_q_cancel,
                            quitting_flag=False,
                            quitting_guard=other_quit_active if cfg.single_flight_quit else quitting_guard,
                            timer_running=True if q_timer_was else timer_running,
                        )
                        v = enqueue(
                            ns_cancel,
                            node_idx,
                            f"Quit #{q_idx+1}: ask_each answers Cancel on `{d[1]}` -> restores quitting=false & timer={q_timer_was or timer_running} (close.rs:473, lifecycle.rs:376-385)",
                        )
                        if v:
                            return v, len(visited)

            elif q_pc == "CLOSE_RESCUE_PRESERVE":
                if len(q_resc_written) > 0:
                    new_resc = list(rescued_disk)
                    new_uncomm = list(uncommitted_rescues)
                    rid_alloc = next_rid
                    written_rids = []
                    for d_id, r_ver, r_fmt in q_resc_written:
                        rid = rid_alloc
                        rid_alloc += 1
                        new_resc.append((rid, d_id, r_ver, r_fmt))
                        new_uncomm.append((rid, f"q{q_idx}"))
                        written_rids.append((rid, d_id, r_ver, r_fmt))
                    new_q = ("CLOSE_CHECK_AND_REMOVE",) + q[1:9] + (tuple(written_rids),) + q[10:]
                    ns = set_q(
                        new_q,
                        rescued_disk=tuple(new_resc),
                        uncommitted_rescues=tuple(new_uncomm),
                        budgets=(edits_left, opens_left, corrupts_left, next_pid, rid_alloc),
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: Batch::preserve wrote {len(written_rids)} rescue file(s) to rescued/ (rescue.rs:244-261)",
                    )
                    if v:
                        return v, len(visited)

                    other_quit_active = any(
                        idx != q_idx and oq[0] not in ("IDLE", "DONE", "CANCELLED")
                        for idx, oq in enumerate(quits)
                    )
                    new_q_err = ("CANCELLED",) + q[1:]
                    ns_err = set_q(
                        new_q_err,
                        quitting_flag=False,
                        quitting_guard=other_quit_active if cfg.single_flight_quit else quitting_guard,
                        timer_running=True if q_timer_was else timer_running,
                    )
                    v = enqueue(
                        ns_err,
                        node_idx,
                        f"Quit #{q_idx+1}: Batch::preserve failed -> Store::write cleaned up, tabs stay open, quit cancelled (rescue.rs:125-130, close.rs:193-203)",
                    )
                    if v:
                        return v, len(visited)
                else:
                    new_q = ("CLOSE_CHECK_AND_REMOVE",) + q[1:]
                    ns = set_q(new_q)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: Batch::preserve skipped (no untitled discards), entering atomic check+remove (close.rs:524-533)",
                    )
                    if v:
                        return v, len(visited)

            elif q_pc == "CLOSE_CHECK_AND_REMOVE":
                rescue_stale = False
                for _rid, d_id, r_ver, r_fmt in q_resc_written:
                    d = docs[d_id]
                    if (not d[4]) or (not d[2]) or d[5] != r_ver or d[6] != r_fmt:
                        rescue_stale = True
                        break

                any_approved_drifted = False
                if cfg.atomic_pre_remove_recheck:
                    for d_id, a_ver, a_fmt, a_disc in q_approved:
                        d = docs[d_id]
                        if not d[4]:
                            continue
                        if a_disc:
                            if d[5] != a_ver or d[6] != a_fmt:
                                any_approved_drifted = True
                                break
                        else:
                            if _is_dirty(d):
                                any_approved_drifted = True
                                break

                if rescue_stale or any_approved_drifted:
                    written_rids = {r[0] for r in q_resc_written}
                    if cfg.rollback_rescue_on_error:
                        new_resc = tuple(r for r in rescued_disk if r[0] not in written_rids)
                        new_uncomm = tuple(u for u in uncommitted_rescues if u[0] not in written_rids)
                    else:
                        new_resc = rescued_disk
                        new_uncomm = uncommitted_rescues

                    if rescue_stale:
                        other_quit_active = any(
                            idx != q_idx and oq[0] not in ("IDLE", "DONE", "CANCELLED")
                            for idx, oq in enumerate(quits)
                        )
                        new_q_err = ("CANCELLED",) + q[1:9] + ((),) + q[10:]
                        ns_err = set_q(
                            new_q_err,
                            rescued_disk=new_resc,
                            uncommitted_rescues=new_uncomm,
                            quitting_flag=False,
                            quitting_guard=other_quit_active if cfg.single_flight_quit else quitting_guard,
                            timer_running=True if q_timer_was else timer_running,
                        )
                        v = enqueue(
                            ns_err,
                            node_idx,
                            f"Quit #{q_idx+1}: Batch::check_current detected untitled edit during rescue -> "
                            f"{'Batch::roll_back cleaned up' if cfg.rollback_rescue_on_error else 'SKIPPED Batch::roll_back!'} & quit cancelled (close.rs:525-543)",
                        )
                        if v:
                            return v, len(visited)
                    else:
                        order = tuple(d[0] for d in docs if d[4] and d[3] in q_wins)
                        new_q_retry = ("CLOSE_ASKING", q_snap, q_timer_was, 0, q_wins, 0, order, (), (), (), (), q_cap_sess)
                        ns_retry = set_q(
                            new_q_retry,
                            rescued_disk=new_resc,
                            uncommitted_rescues=new_uncomm,
                        )
                        v = enqueue(
                            ns_retry,
                            node_idx,
                            f"Quit #{q_idx+1}: atomic pre-remove re-check caught post-prompt edit -> "
                            f"{'rolled back rescues' if cfg.rollback_rescue_on_error else 'SKIPPED Batch::roll_back!'} & re-entered ask_each",
                        )
                        if v:
                            return v, len(visited)
                else:
                    written_rids = {r[0] for r in q_resc_written}
                    resc_by_doc = {r[1]: (r[2], r[3]) for r in q_resc_written}
                    close_doc_ids = {d_id for d_id, *_ in q_approved}
                    new_docs_list = []
                    for d in docs:
                        if d[0] in close_doc_ids and d[4]:
                            rv, rf = resc_by_doc.get(d[0], (d[11], d[12]))
                            new_docs_list.append(d[:4] + (False,) + d[5:11] + (rv, rf))
                        else:
                            new_docs_list.append(d)
                    new_uncomm = tuple(u for u in uncommitted_rescues if u[0] not in written_rids)
                    new_q = ("CLOSE_WRITE_SESSION",) + q[1:9] + ((),) + q[10:]
                    ns = set_q(
                        new_q,
                        docs=tuple(new_docs_list),
                        uncommitted_rescues=new_uncomm,
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"Quit #{q_idx+1}: rescue_and_close committed & called remove() on {len(close_doc_ids)} tab(s) (close.rs:177-189, 524-533)",
                    )
                    if v:
                        return v, len(visited)

            elif q_pc == "CLOSE_WRITE_SESSION":
                if cfg.rescan_windows_before_quit:
                    unhandled_dirty = [d for d in docs if d[4] and _is_dirty(d)]
                    if unhandled_dirty:
                        order = tuple(d[0] for d in docs if d[4])
                        new_q_rescan = ("CLOSE_ASKING", q_snap, q_timer_was, 0, wins_open, 0, order, (), (), (), (), capture_session_tuple(None))
                        ns_rescan = set_q(new_q_rescan)
                        v = enqueue(
                            ns_rescan,
                            node_idx,
                            f"Quit #{q_idx+1}: pre-quit cx.windows() re-scan found new dirty doc `{unhandled_dirty[0][1]}` -> re-entered ask_each",
                        )
                        if v:
                            return v, len(visited)
                        continue

                wiped_empty = sess_wiped_empty or (len(sess_primary) > 0 and len(q_cap_sess) == 0 and any(
                    idx != q_idx and len(oq[11]) > 0 for idx, oq in enumerate(quits)
                ))
                new_bak = sess_primary if len(sess_primary) > 0 else sess_bak
                new_q = ("DONE",) + q[1:]
                ns = set_q(
                    new_q,
                    exited=True,
                    sess_primary=q_cap_sess,
                    sess_bak=new_bak,
                    sess_wiped_empty=wiped_empty,
                )
                v = enqueue(
                    ns,
                    node_idx,
                    f"Quit #{q_idx+1}: write_session({len(q_cap_sess)} entries) & calls then(cx) -> cx.quit() (lifecycle.rs:387-399)",
                )
                if v:
                    return v, len(visited)

        # ------------------------------------------------------------------
        # 4. Concurrent close_window Actors (main.rs:442-455, close.rs:177-189)
        # ------------------------------------------------------------------
        if allow_win_close:
            for wc_idx, wc in enumerate(wcloses):
                wc_pc, wc_win, wc_ask_idx, wc_order, wc_appr, wc_disc, wc_resc = wc

                def set_wc(new_wc: tuple, **extra: Any) -> tuple:
                    return replace_state(wcloses=wcloses[:wc_idx] + (new_wc,) + wcloses[wc_idx + 1 :], **extra)

                if wc_pc == "IDLE":
                    if wc_win not in wins_open:
                        continue
                    same_win_closing = any(
                        idx != wc_idx and ow[1] == wc_win and ow[0] not in ("IDLE", "DONE", "CANCELLED")
                        for idx, ow in enumerate(wcloses)
                    )
                    if cfg.per_window_closing_guard and (same_win_closing or quitting_guard):
                        new_wc = ("CANCELLED",) + wc[1:]
                        ns = set_wc(new_wc)
                        v = enqueue(
                            ns,
                            node_idx,
                            f"close_window(W{wc_win}) #{wc_idx+1}: blocked by per-window closing guard -> returns early",
                        )
                        if v:
                            return v, len(visited)
                        continue
                    order = tuple(d[0] for d in docs if d[4] and d[3] == wc_win)
                    new_wc = ("WC_ASKING", wc_win, 0, order, (), (), ())
                    ns = set_wc(new_wc)
                    v = enqueue(
                        ns,
                        node_idx,
                        f"close_window(W{wc_win}) #{wc_idx+1}: starts close_all_windows(&[W{wc_win}]) (main.rs:442-444)",
                    )
                    if v:
                        return v, len(visited)

                elif wc_pc == "WC_ASKING":
                    if wc_ask_idx >= len(wc_order):
                        new_wc = ("WC_ENTER_REMOVE",) + wc[1:]
                        ns = set_wc(new_wc)
                        v = enqueue(
                            ns,
                            node_idx,
                            f"close_window(W{wc_win}) #{wc_idx+1}: ask_each completed -> entering rescue_and_close + ClosingOnQuit (close.rs:177-187)",
                        )
                        if v:
                            return v, len(visited)
                    else:
                        doc_id = wc_order[wc_ask_idx]
                        d = docs[doc_id]
                        if (not d[4]) or (not _is_dirty(d)):
                            appr = wc_appr + ((doc_id, d[5], d[6], False),)
                            new_wc = wc[:2] + (wc_ask_idx + 1, wc_order, appr, wc_disc, wc_resc)
                            ns = set_wc(new_wc)
                            v = enqueue(
                                ns,
                                node_idx,
                                f"close_window(W{wc_win}) #{wc_idx+1}: ask_each sees `{d[1]}` clean",
                            )
                            if v:
                                return v, len(visited)
                        else:
                            saved_d = d[:7] + (d[5], d[6]) + d[9:]
                            new_docs = docs[:doc_id] + (saved_d,) + docs[doc_id + 1 :]
                            appr = wc_appr + ((doc_id, d[5], d[6], False),)
                            new_wc = wc[:2] + (wc_ask_idx + 1, wc_order, appr, wc_disc, wc_resc)
                            ns = set_wc(new_wc, docs=new_docs)
                            v = enqueue(
                                ns,
                                node_idx,
                                f"close_window(W{wc_win}) #{wc_idx+1}: ask_each answers Yes on `{d[1]}` -> saved clean",
                            )
                            if v:
                                return v, len(visited)

                elif wc_pc == "WC_ENTER_REMOVE":
                    drifted = False
                    if cfg.atomic_pre_remove_recheck:
                        for d_id, a_ver, a_fmt, a_disc in wc_appr:
                            d = docs[d_id]
                            if d[4] and ((not a_disc and _is_dirty(d)) or (a_disc and (d[5] != a_ver or d[6] != a_fmt))):
                                drifted = True
                                break
                    if drifted:
                        order = tuple(d[0] for d in docs if d[4] and d[3] == wc_win)
                        new_wc = ("WC_ASKING", wc_win, 0, order, (), (), ())
                        ns = set_wc(new_wc)
                        v = enqueue(
                            ns,
                            node_idx,
                            f"close_window(W{wc_win}) #{wc_idx+1}: atomic pre-remove re-check caught edit -> re-entered ask_each",
                        )
                        if v:
                            return v, len(visited)
                    else:
                        close_doc_ids = {d_id for d_id, *_ in wc_appr}
                        new_docs_list = [
                            (d[:4] + (False,) + d[5:]) if (d[0] in close_doc_ids and d[4]) else d
                            for d in docs
                        ]
                        new_coq = (closing_on_quit_count + 1) if cfg.refcounted_closing_on_quit else 1
                        new_wc = ("WC_DEFER_PENDING",) + wc[1:]
                        ns = set_wc(
                            new_wc,
                            docs=tuple(new_docs_list),
                            closing_on_quit_count=new_coq,
                            active_removals=active_removals + 1,
                        )
                        v = enqueue(
                            ns,
                            node_idx,
                            f"close_window(W{wc_win}) #{wc_idx+1}: set ClosingOnQuit (count={new_coq}), ran remove(), queued cx.defer(remove_global) (close.rs:179-187)",
                        )
                        if v:
                            return v, len(visited)

                elif wc_pc == "WC_DEFER_PENDING":
                    spurious = spurious_quit_on_empty or (closing_on_quit_count == 0)
                    new_coq = max(0, closing_on_quit_count - 1) if cfg.refcounted_closing_on_quit else 0
                    new_wc = ("DONE",) + wc[1:]
                    ns = set_wc(
                        new_wc,
                        closing_on_quit_count=new_coq,
                        active_removals=max(0, active_removals - 1),
                        spurious_quit_on_empty=spurious,
                    )
                    v = enqueue(
                        ns,
                        node_idx,
                        f"close_window(W{wc_win}) #{wc_idx+1}: cx.defer cleared ClosingOnQuit -> count={new_coq} (active_removals={max(0, active_removals-1)}, close.rs:185-187)",
                    )
                    if v:
                        return v, len(visited)

    return None, len(visited)


def _make_idle_quit(snap_mode: bool) -> tuple:
    return ("IDLE", snap_mode, False, 0, (), 0, (), (), (), (), (), ())


def _make_idle_wclose(win_id: int) -> tuple:
    return ("IDLE", win_id, 0, (), (), (), ())


def run_bfs_suite(cfg: ModelConfig) -> dict[str, Any]:
    t0 = time.perf_counter()
    scenarios = []

    # Scenario A: Non-snapshot Quit + Close All + T2 Edit + New Window + Rescue + Cancel/Failures + Re-entrant Quit
    init_a = (
        (
            (0, "a.txt", False, 0, True, 0, 0, 0, 0, -1, -1, -1, -1),
            (1, "new 1", True, 0, True, 1, 0, 0, 0, -1, -1, -1, -1),
        ),
        (0,),
        False,
        False,
        False,
        False,
        False,
        0,
        0,
        False,
        (),
        (),
        (),
        (),
        ((0, 0, 0), (1, 0, 0)),
        (),
        False,
        (),
        (),
        (_make_idle_quit(False), _make_idle_quit(False)),
        (),
        ("IDLE", (), False, ()),
        (1, 1, 0, 1, 1),
    )
    scenarios.append((
        "A_nonsnapshot_quit_t2_edit_newwin_rescue",
        init_a,
        dict(
            allow_snapshot_mode=False,
            allow_second_quit=True,
            allow_win_close=False,
            allow_timer=False,
            allow_format_change=False,
            allow_new_window=True,
            allow_external_corrupt=False,
        ),
    ))

    # Scenario B: Snapshot-mode Quit + Background SnapshotTimer + Re-entrant Quit + Readback Failure + Cancel
    init_b = (
        (
            (0, "a.txt", False, 0, True, 1, 0, 0, 0, -1, -1, -1, -1),
        ),
        (0,),
        False,
        False,
        False,
        True,
        False,
        0,
        0,
        False,
        (),
        (),
        (),
        (),
        (),
        (),
        False,
        (),
        (),
        (_make_idle_quit(True), _make_idle_quit(True)),
        (),
        ("IDLE", (), False, ()),
        (1, 0, 1, 1, 1),
    )
    scenarios.append((
        "B_snapshot_quit_reentrant_timer_readback",
        init_b,
        dict(
            allow_snapshot_mode=True,
            allow_second_quit=True,
            allow_win_close=False,
            allow_timer=True,
            allow_format_change=False,
            allow_new_window=False,
            allow_external_corrupt=True,
        ),
    ))

    # Scenario C: Multi-Window Concurrent close_window + ClosingOnQuit + never_empty / quit_on_empty
    init_c = (
        (
            (0, "a.txt", False, 0, True, 1, 0, 0, 0, -1, -1, -1, -1),
            (1, "b.txt", False, 1, True, 1, 0, 0, 0, -1, -1, -1, -1),
        ),
        (0, 1),
        False,
        False,
        False,
        False,
        False,
        0,
        0,
        False,
        (),
        (),
        (),
        (),
        (),
        (),
        False,
        (),
        (),
        (),
        (_make_idle_wclose(0), _make_idle_wclose(1)),
        ("IDLE", (), False, ()),
        (1, 0, 0, 1, 1),
    )
    scenarios.append((
        "C_multi_window_closing_on_quit_race",
        init_c,
        dict(
            allow_snapshot_mode=False,
            allow_second_quit=False,
            allow_win_close=True,
            allow_timer=False,
            allow_format_change=False,
            allow_new_window=False,
            allow_external_corrupt=False,
        ),
    ))

    # Scenario D: Snapshot Payload Retirement (Retired::Clean & Retired::Replaced vs session.xml & session.xml.bak)
    init_d = (
        (
            (0, "a.txt", False, 0, True, 1, 0, 0, 0, -1, -1, -1, -1),
        ),
        (0,),
        False,
        False,
        False,
        True,
        False,
        0,
        0,
        False,
        (),
        (),
        (),
        (),
        (),
        (),
        False,
        (),
        (),
        (_make_idle_quit(True),),
        (),
        ("IDLE", (), False, ()),
        (2, 0, 0, 1, 1),
    )
    scenarios.append((
        "D_snapshot_payload_retirement_session_bak",
        init_d,
        dict(
            allow_snapshot_mode=True,
            allow_second_quit=False,
            allow_win_close=False,
            allow_timer=True,
            allow_format_change=True,
            allow_new_window=False,
            allow_external_corrupt=False,
        ),
    ))

    violations: list[BfsViolation] = []
    scenario_stats = []
    total_states = 0
    for sc_name, init_st, kwargs in scenarios:
        st_t = time.perf_counter()
        viol, explored = _run_bfs_scenario(sc_name, init_st, cfg, **kwargs)
        dt = time.perf_counter() - st_t
        total_states += explored
        scenario_stats.append({
            "scenario": sc_name,
            "states_explored": explored,
            "passed": viol is None,
            "seconds": round(dt, 4),
        })
        if viol is not None:
            violations.append(viol)

    return {
        "engine": "explicit-bfs",
        "variant": cfg.name,
        "passed": len(violations) == 0,
        "total_states_explored": total_states,
        "scenarios": scenario_stats,
        "violations": [
            {
                "scenario": v.scenario,
                "invariant": v.invariant,
                "summary": v.summary,
                "trace": v.trace,
                "states_explored": v.states_explored,
            }
            for v in violations
        ],
        "seconds": round(time.perf_counter() - t0, 4),
    }


# ---------------------------------------------------------------------------
# Pretty Reporting & CLI Entrypoint
# ---------------------------------------------------------------------------

def format_violation(v: dict[str, Any], indent: str = "  ") -> str:
    lines = [
        f"{indent}Scenario : {v['scenario']} (found after {v['states_explored']} states)",
        f"{indent}Violated : {v['invariant']}",
        f"{indent}Cause    : {v['summary']}",
        f"{indent}Shortest counterexample trace ({len(v['trace'])} steps):",
    ]
    for i, step in enumerate(v["trace"], 1):
        lines.append(f"{indent}  {i}. {step}")
    return "\n".join(lines)


def run_single_variant(z3_bin: str, variant_name: str, verbose: bool) -> tuple[bool, dict[str, Any]]:
    cfg = VARIANTS[variant_name]
    z3_res = run_z3_suite(z3_bin, cfg)
    bfs_res = run_bfs_suite(cfg)
    passed = z3_res["passed"] and bfs_res["passed"]
    return passed, {"variant": variant_name, "description": cfg.description, "z3": z3_res, "bfs": bfs_res, "passed": passed}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Formal verifier (Z3 SMT-LIB2 + Exhaustive BFS) for Tessera's Close/Quit/Snapshot/Rescue lifecycle."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Run full verification suite: prove `fixed` passes AND prove baseline + negative controls fail (default).",
    )
    parser.add_argument(
        "--mode",
        choices=list(VARIANTS.keys()),
        help="Run a single model variant (`fixed`, `baseline`, or a specific broken variant).",
    )
    parser.add_argument("--z3-bin", default=None, help="Explicit path to z3 binary.")
    parser.add_argument("-v", "--verbose", action="store_true", help="Print per-obligation and per-scenario details.")
    parser.add_argument("--json", action="store_true", help="Emit JSON summary to stdout.")
    args = parser.parse_args(argv)

    t_start = time.perf_counter()
    z3_bin = resolve_z3_binary(args.z3_bin)
    z3_ver = get_z3_version(z3_bin)

    if args.mode:
        passed, res = run_single_variant(z3_bin, args.mode, args.verbose)
        total_s = round(time.perf_counter() - t_start, 3)
        if args.json:
            print(json.dumps({"z3_version": z3_ver, "seconds": total_s, "result": res}, indent=2))
            return 0 if passed else 1
        print(f"Tessera Lifecycle Formal Verifier — mode={args.mode} ({z3_ver})")
        print(f"Description: {res['description']}")
        print(
            f"  [Z3 SMT-LIB2]  {'PASS' if res['z3']['passed'] else 'FAIL'} "
            f"({res['z3']['obligations_checked']} obligations, {res['z3']['seconds']}s)"
        )
        for f in res["z3"]["failed"]:
            print(f"    SAT counterexample in {f['obligation']} ({f['invariant']}): {f['witness']}")
        print(
            f"  [Explicit BFS] {'PASS' if res['bfs']['passed'] else 'FAIL'} "
            f"({res['bfs']['total_states_explored']} states, {res['bfs']['seconds']}s)"
        )
        for v in res["bfs"]["violations"]:
            print(format_violation(v, indent="    "))
        print(f"Overall: {'PASS' if passed else 'FAIL'} ({total_s}s)")
        return 0 if passed else 1

    fixed_ok, fixed_res = run_single_variant(z3_bin, "fixed", args.verbose)
    baseline_ok, baseline_res = run_single_variant(z3_bin, "baseline", args.verbose)

    neg_results = []
    all_neg_caught = True
    for neg_name in NEGATIVE_CONTROL_VARIANTS:
        neg_ok, neg_res = run_single_variant(z3_bin, neg_name, args.verbose)
        caught_z3 = any(f["status"] == "sat" for f in neg_res["z3"]["failed"])
        caught_bfs = any(v["invariant"] != "BFS_COMPLETE" for v in neg_res["bfs"]["violations"])
        caught = caught_z3 and caught_bfs
        if not caught:
            all_neg_caught = False
        neg_results.append({
            "variant": neg_name,
            "caught_by_z3": caught_z3,
            "caught_by_bfs": caught_bfs,
            "result": neg_res,
        })

    baseline_caught = any(f["status"] == "sat" for f in baseline_res["z3"]["failed"]) and any(
        v["invariant"] != "BFS_COMPLETE" for v in baseline_res["bfs"]["violations"]
    )
    suite_ok = fixed_ok and baseline_caught and all_neg_caught
    total_s = round(time.perf_counter() - t_start, 3)

    if args.json:
        print(
            json.dumps(
                {
                    "z3_version": z3_ver,
                    "seconds": total_s,
                    "suite_passed": suite_ok,
                    "fixed": fixed_res,
                    "baseline": baseline_res,
                    "negative_controls": neg_results,
                },
                indent=2,
            )
        )
        return 0 if suite_ok else 1

    print(f"=== Tessera Lifecycle Formal Verification Suite ({z3_ver}) ===")
    print()
    print(f"[1/3] FIXED model (Track 2 guards enabled): {'PASS' if fixed_ok else 'FAIL'}")
    print(
        f"  Z3 SMT-LIB2 unbounded inductive proof : "
        f"{'UNSAT/PROVED' if fixed_res['z3']['passed'] else 'FAIL'} "
        f"({fixed_res['z3']['obligations_checked']} obligations, {fixed_res['z3']['seconds']}s)"
    )
    if args.verbose:
        for r in fixed_res["z3"]["results"]:
            print(f"    - {r['obligation']}: {r['status']} — {r['invariant']}")
    print(
        f"  Exhaustive explicit-state BFS         : "
        f"{'0 VIOLATIONS' if fixed_res['bfs']['passed'] else 'FAIL'} "
        f"({fixed_res['bfs']['total_states_explored']} states across {len(fixed_res['bfs']['scenarios'])} scenarios, {fixed_res['bfs']['seconds']}s)"
    )
    if args.verbose:
        for sc in fixed_res["bfs"]["scenarios"]:
            print(f"    - {sc['scenario']}: {sc['states_explored']} states, passed={sc['passed']} ({sc['seconds']}s)")
    if not fixed_ok:
        for f in fixed_res["z3"]["failed"]:
            print(f"  UNEXPECTED Z3 FAIL: {f['obligation']} -> {f['witness']}")
        for v in fixed_res["bfs"]["violations"]:
            print(format_violation(v, indent="  "))

    print()
    print(f"[2/3] BASELINE model (HEAD 028475e9 — must FAIL and reproduce Findings #1 & #2): {'CAUGHT' if baseline_caught else 'MISSED!'}")
    print(
        f"  Z3 SMT-LIB2  : {len(baseline_res['z3']['failed'])}/{baseline_res['z3']['obligations_checked']} obligations refuted (SAT)"
    )
    print(
        f"  Explicit BFS : {len(baseline_res['bfs']['violations'])} scenario(s) violated with minimal counterexamples"
    )
    for v in baseline_res["bfs"]["violations"]:
        print(format_violation(v, indent="  "))

    print()
    print(f"[3/3] Negative Controls ({len(NEGATIVE_CONTROL_VARIANTS)} isolated broken variants — each must FAIL in BOTH Z3 and BFS): {'ALL CAUGHT' if all_neg_caught else 'MISSED!'}")
    for nr in neg_results:
        r = nr["result"]
        status = "CAUGHT (Z3=SAT, BFS=CEX)" if (nr["caught_by_z3"] and nr["caught_by_bfs"]) else (
            f"INCOMPLETE (Z3={'SAT' if nr['caught_by_z3'] else 'UNSAT'}, BFS={'CEX' if nr['caught_by_bfs'] else 'PASS'})"
        )
        print(f"  - {nr['variant']}: {status}")
        if args.verbose or not (nr["caught_by_z3"] and nr["caught_by_bfs"]):
            for f in r["z3"]["failed"]:
                print(f"      Z3 SAT [{f['obligation']}]: {f['witness']}")
            for v in r["bfs"]["violations"]:
                print(format_violation(v, indent="      "))
        else:
            first_v = r["bfs"]["violations"][0]
            print(f"      -> {first_v['invariant']} ({len(first_v['trace'])} steps): {first_v['summary']}")

    print()
    print(f"=== Result: {'PASS' if suite_ok else 'FAIL'} in {total_s}s ===")
    return 0 if suite_ok else 1


if __name__ == "__main__":
    sys.exit(main())
