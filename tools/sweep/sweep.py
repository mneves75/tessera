#!/usr/bin/env python3
"""Live feature sweep: drives every Notepad++ menu command of a running Tessera through its
native menu bar (cua-driver `invoke_menu`) and records pass/fail/excluded per command with
evidence. Stdlib only. Run as `python3 -I tools/sweep/sweep.py run --app <Tessera.app>`.

Each command's check is a recipe in `expect.json` (next to this file): fixture and setup steps
through `tessera-cli` and the menu, the menu invocation under test, then checks of the buffer
text, the caret, the clipboard, the disk, dialogs, toggles, windows or pixels. See README.md.
"""

from __future__ import annotations

import argparse
import base64
import fnmatch
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
COVERAGE = REPO / "docs/spec/command-coverage.md"
DEFAULT_ROOT = Path.home() / "Library/Developer/Tessera/sweep"
SEP = " › "


# ---------------------------------------------------------------------------------------------
# Command table


def parse_table(path: Path = COVERAGE) -> list[dict]:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) != 5 or not cells[2].startswith("`IDM"):
            continue
        menu, label, ident, value, status = cells
        rows.append({
            "menu": menu,
            "command": label,
            "id": ident.strip("`"),
            "value": value,
            "status": status,
            "performed": status in ("Zed", "Tessera"),
        })
    return rows


# ---------------------------------------------------------------------------------------------
# Low-level drivers


class HarnessGap(Exception):
    """The recipe names something the harness cannot reach (an id missing from the table)."""


class DriverError(Exception):
    pass


def cua(tool: str, args: dict, timeout: float = 90) -> tuple[int, dict]:
    try:
        proc = subprocess.run(["cua-driver", "call", tool, json.dumps(args)], capture_output=True,
                              text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return 124, {"error": f"cua-driver {tool} timed out"}
    try:
        data = json.loads(proc.stdout) if proc.stdout.strip() else {}
    except json.JSONDecodeError:
        data = {"raw": proc.stdout[:2000]}
    if proc.stderr.strip() and not data:
        data = {"stderr": proc.stderr[:2000]}
    return proc.returncode, data


def frontmost_pid() -> int | None:
    try:
        asn = subprocess.run(["lsappinfo", "front"], capture_output=True, text=True, timeout=10).stdout.strip()
        out = subprocess.run(["lsappinfo", "info", "-only", "pid", asn], capture_output=True, text=True,
                             timeout=10).stdout
    except subprocess.TimeoutExpired:
        return None
    m = re.search(r"pid\s*=\s*(\d+)", out)
    return int(m.group(1)) if m else None


def set_pasteboard_flavor(uti: str, value: str) -> None:
    """Puts `value` on the general pasteboard under `uti` only (HTML/RTF fixtures)."""
    script = (
        "ObjC.import('AppKit');"
        "var pb = $.NSPasteboard.generalPasteboard; pb.clearContents;"
        f"pb.setStringForType($({json.dumps(value)}), $({json.dumps(uti)}));"
    )
    subprocess.run(["osascript", "-l", "JavaScript", "-e", script], capture_output=True, timeout=20)


def norm(label: str) -> str:
    s = label.replace("…", "").replace("...", "").replace("&", "")
    s = s.replace("Notepad++", "Tessera")
    return re.sub(r"\s+", " ", s).strip().casefold()


# The identifiers of Cancel in macOS's Open and Save panels and its Print panel, whose labels follow the system language.
SYSTEM_CANCEL = ("CancelButton", "PDCancel")

# A label no menu has: the driver answers it with the items that are there.
NO_ITEM = "no such item"


def menu_labels(items: str) -> list[str]:
    """The labels in the driver's `"Undo", "Redo", …` list, which escapes quotes and backslashes."""
    return [re.sub(r"\\(.)", r"\1", m) for m in re.findall(r'"((?:[^"\\]|\\.)*)"', items)]


def toggle_field(toggles: dict[str, dict | None], check: dict):
    """What a toggle check compares, or None while the control or its value is not there."""
    return (toggles.get(check["label"]) or {}).get(check.get("field", "value"))


def item_disabled(live_path: list[str], message: str) -> bool:
    """Whether the driver refused because the last item of the path is disabled, not a menu above it or an error."""
    return message.startswith(f"menu_path_unavailable: invoke_menu: path segment {len(live_path) - 1} is disabled")


# ---------------------------------------------------------------------------------------------
# Image diff (sips converts the PNG to a top-down 32-bit BMP; rows compare as bytes)


def load_bmp(png: Path) -> tuple[int, int, int, bytes, int]:
    bmp = png.with_suffix(".bmp")
    subprocess.run(["sips", "-s", "format", "bmp", str(png), "--out", str(bmp)], capture_output=True,
                   timeout=30)
    data = bmp.read_bytes()
    bmp.unlink(missing_ok=True)
    off = int.from_bytes(data[10:14], "little")
    w = int.from_bytes(data[18:22], "little", signed=True)
    h = int.from_bytes(data[22:26], "little", signed=True)
    bpp = int.from_bytes(data[28:30], "little")
    return w, abs(h), bpp // 8, data[off:], 1 if h < 0 else -1


def pixel_diff(a: Path, b: Path, region: str = "all") -> dict:
    """Counts changed pixels between two window shots in a region; ignores a caret-like change."""
    wa, ha, ba, da, oa = load_bmp(a)
    wb, hb, bb, db, ob = load_bmp(b)
    if (wa, ha) != (wb, hb):
        return {"changed": wa * ha, "size_changed": True, "bbox": None, "significant": True}
    stride = ((wa * ba + 3) // 4) * 4
    top, bottom = 0, ha
    strip = max(1, int(ha * 0.045))
    if region == "status":
        top = ha - strip
    elif region == "tabs":  # 1024x700 pt window: tab strip at y 62-90, editor from ~92, status bar at 672
        top, bottom = int(ha * 0.085), int(ha * 0.13)
    elif region == "editor":
        top, bottom = int(ha * 0.135), ha - strip
    changed, xs, ys = 0, [], []
    for y in range(top, bottom):
        ra = y if oa == 1 else ha - 1 - y
        rb = y if ob == 1 else hb - 1 - y
        rowa = da[ra * stride: ra * stride + wa * ba]
        rowb = db[rb * stride: rb * stride + wb * bb]
        if rowa == rowb:
            continue
        for x in range(wa):
            if rowa[x * ba: x * ba + 3] != rowb[x * bb: x * bb + 3]:
                changed += 1
                xs.append(x)
                ys.append(y)
    bbox = [min(xs), min(ys), max(xs), max(ys)] if xs else None
    caret_like = bbox is not None and (bbox[2] - bbox[0]) <= 4
    return {"changed": changed, "bbox": bbox, "significant": changed >= 40 and not caret_like}


# ---------------------------------------------------------------------------------------------
# The app under test


class App:
    def __init__(self, bundle: Path, run_dir: Path, log):
        self.bundle = bundle
        self.binary = bundle / "Contents/MacOS/Tessera"
        self.cli_path = bundle / "Contents/MacOS/tessera-cli"
        self.run_dir = run_dir
        self.log = log
        self.proc: subprocess.Popen | None = None
        self.generation = 0
        self.data_dir: Path | None = None
        self.levels: dict[tuple[str, ...], list[str]] = {}
        self.opened = 0
        self.start_doc = run_dir / "docs/start.txt"
        self.state_key: str | None = None
        self.restarts: list[str] = []

    # lifecycle ---------------------------------------------------------------------------
    def start(self, reason: str = "start") -> None:
        self.stop()
        self.generation += 1
        self.data_dir = self.run_dir / f"data-{self.generation}"
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.start_doc.parent.mkdir(parents=True, exist_ok=True)
        self.start_doc.write_text("start\n", encoding="utf-8")
        logf = open(self.run_dir / f"app-{self.generation}.log", "wb")
        self.proc = subprocess.Popen([str(self.binary), str(self.start_doc)], env=self.env(), stdout=logf,
                                     stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                     start_new_session=True)
        logf.close()
        self.restarts.append(reason)
        self.log(f"app start #{self.generation} pid={self.proc.pid} ({reason})")
        deadline = time.time() + 60
        while time.time() < deadline:
            if not self.alive():
                raise DriverError(f"app exited during start (code {self.proc.returncode})")
            w = self.main_window()
            if w and self.cli("list").returncode == 0:
                break
            time.sleep(1)
        else:
            raise DriverError("app window did not appear within 60 s")
        time.sleep(3)  # the menu bar fills in after the first frame
        self.front(force=True)
        self.load_menu()
        while not self.ax_elements():  # the app builds its accessibility tree at the first read
            if time.time() > deadline:
                raise DriverError("the window's accessibility tree stayed empty")
            time.sleep(0.5)
        self.opened = 0
        self.state_key = None

    def stop(self) -> None:
        if self.proc and self.proc.poll() is None:
            # Our own process, by PID only.
            os.kill(self.proc.pid, signal.SIGKILL)
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                pass

    def alive(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    @property
    def pid(self) -> int:
        assert self.proc
        return self.proc.pid

    def env(self) -> dict:
        env = dict(os.environ)
        env["TESSERA_DATA_DIR"] = str(self.data_dir)
        return env

    # windows -----------------------------------------------------------------------------
    def windows(self) -> list[dict]:
        if not self.alive():
            return []
        rc, data = cua("list_windows", {"pid": self.pid})
        out = []
        for w in data.get("windows", []):
            if w.get("pid", w.get("owner_pid")) != self.pid:
                continue
            b = w.get("bounds") or {}
            if b.get("width", 0) < 2 or b.get("height", 0) < 40:  # unrendered windows and the menu-bar strip
                continue
            out.append(w)
        return out

    def main_window(self, wins: list[dict] | None = None) -> dict | None:
        wins = self.windows() if wins is None else wins
        mains = [w for w in wins if (w.get("title") or "").endswith(" - Tessera") or w.get("title") == "Tessera"]
        if not mains:
            mains = [w for w in wins if w.get("layer") == 0]
        if not mains:
            return None
        return max(mains, key=lambda w: w["bounds"]["width"] * w["bounds"]["height"])

    def wid(self) -> int:
        w = self.main_window()
        if not w:
            raise DriverError("no main window")
        return w["window_id"]

    def title(self) -> str:
        w = self.main_window()
        return (w or {}).get("title") or ""

    def dialogs(self) -> list[dict]:
        wins = self.windows()
        main = self.main_window(wins)
        return [w for w in wins if not main or w["window_id"] != main["window_id"]]

    def front(self, force: bool = False) -> None:
        if not force and frontmost_pid() == self.pid:
            return
        cua("bring_to_front", {"pid": self.pid})
        time.sleep(0.3)

    # cli ---------------------------------------------------------------------------------
    def cli(self, *args: str, timeout: float = 30) -> subprocess.CompletedProcess:
        try:
            return subprocess.run([str(self.cli_path), *args], capture_output=True, text=True,
                                  env=self.env(), timeout=timeout)
        except subprocess.TimeoutExpired as e:
            return subprocess.CompletedProcess(e.cmd, 124, "", "timeout")

    def docs(self) -> list[str]:
        """Open document paths; `tessera-cli list` marks unsaved ones with a trailing `*`."""
        r = self.cli("list")
        if r.returncode != 0:  # a failed or timed-out listing is not an empty one
            raise DriverError(f"tessera-cli list failed (code {r.returncode}): {r.stderr.strip()[:200]}")
        return [l.rstrip().rstrip("*") for l in r.stdout.splitlines() if l.strip()]

    def text(self, path: Path) -> str | None:
        r = self.cli("text", str(path))
        return r.stdout if r.returncode == 0 else None

    # menus -------------------------------------------------------------------------------
    def load_menu(self) -> None:
        """Forgets the levels read so far. The driver never lists a closed menu, so each is read when needed."""
        self.levels = {}
        self.log(f"menu bar: {len(self.level([]))} menus")

    def level(self, path: list[str]) -> list[str]:
        """The live labels under `path`, from the refusal that names the items beside a missing one."""
        key = tuple(path)
        if key not in self.levels:
            self.front()
            _, data = cua("invoke_menu", {"pid": self.pid, "window_id": self.wid(), "path": [*path, NO_ITEM]})
            message = (data.get("refusal") or {}).get("message", "")
            if "may still be open" in message:
                cua("press_key", {"pid": self.pid, "window_id": self.wid(), "key": "escape"})
            if "lists no titled items" in message:
                return []
            _, listed, items = message.partition("Items there: ")
            if not listed:
                raise DriverError(f"menu level {path} not listed: {message or json.dumps(data)[:300]}")
            self.levels[key] = menu_labels(items)
        return self.levels[key]

    def resolve(self, table_path: list[str]) -> list[str] | None:
        """Maps a table path to live labels; a grouping level the live menu lacks is skipped."""
        def go(segs, acc):
            if not segs:
                return acc
            want = norm(segs[0])
            if "*" in want:  # names a document or another entry that changes while the app runs
                self.levels.pop(tuple(acc), None)
            for label in self.level(acc):
                lbl = norm(label)
                if fnmatch.fnmatchcase(lbl, want) if "*" in want else lbl == want:
                    r = go(segs[1:], acc + [label])
                    if r:
                        return r
            if acc and len(segs) > 1:  # e.g. "Language › A" flattened
                return go(segs[1:], acc)
            return None
        return go(table_path, [])

    def invoke(self, live_path: list[str]) -> tuple[bool, str]:
        self.front()
        rc, data = cua("invoke_menu", {"pid": self.pid, "window_id": self.wid(), "path": live_path})
        if rc == 0 and data.get("status") != "refused":
            return True, "invoked"
        ref = data.get("refusal") or {}
        return False, f"{ref.get('code', 'error')}: {ref.get('message', json.dumps(data)[:300])}"

    # ax ----------------------------------------------------------------------------------
    def ax_elements(self, wid: int | None = None, depth: int = 3) -> list[dict]:
        rc, data = cua("get_window_state", {"pid": self.pid, "window_id": wid or self.wid(),
                                            "include_screenshot": False, "tree_format": "elements",
                                            "max_depth": depth, "max_elements": 400})
        return [e for e in data.get("elements", []) if not e.get("role", "").startswith("AXMenu")]

    def caret(self) -> tuple[int, int] | None:
        for e in self.ax_elements():
            m = re.match(r"Line (\d+), column (\d+)", e.get("label") or "")
            if m:
                return int(m.group(1)), int(m.group(2))
        return None

    def toggles(self) -> dict[str, dict]:
        out: dict[str, dict] = {}
        for e in self.ax_elements():
            if e.get("role") == "AXCheckBox" and e.get("label"):
                out.setdefault(e["label"], {"value": e.get("value"),
                                            "enabled": "AXPress" in (e.get("actions") or [])})
        return out

    def shot(self, out: Path, wid: int | None = None) -> Path | None:
        out.parent.mkdir(parents=True, exist_ok=True)
        try:
            wid = wid or self.wid()
        except DriverError:  # no window to photograph; the caller's own evidence stays
            return None
        rc, data = cua("get_window_state", {"pid": self.pid, "window_id": wid,
                                            "include_accessibility_tree": False,
                                            "screenshot_out_file": str(out)})
        return out if out.exists() else None

    def press(self, key: str, mods: list[str] | None = None, wid: int | None = None) -> None:
        args = {"pid": self.pid, "key": key, "post_action_wait": "none"}
        if mods:
            args["modifiers"] = mods
        if wid:
            args["window_id"] = wid
        cua("press_key", args)

    def click_button(self, wid: int, label: str, roles: tuple[str, ...] = ("AXButton",)) -> bool:
        """Presses the button with this label or accessibility identifier in `wid`, or in the main window,
        where alerts are AXSheets (their own untitled window has an empty accessibility tree)."""
        main = self.main_window()
        for w in dict.fromkeys([wid, main and main["window_id"]]):
            if not w:
                continue
            # element tokens live in a named session; a one-shot CLI call's session ends with it
            rc, data = cua("get_window_state", {"pid": self.pid, "window_id": w, "include_screenshot": False,
                                                "tree_format": "elements", "query": label, "max_elements": 5000,
                                                # a system Save panel's tree takes ~3 s to walk; the 1 s default cuts it
                                                "timeout_ms": 15000, "session": "tessera-sweep"})
            for e in data.get("elements", []):
                named = label == e.get("automation_id") or norm(e.get("label") or e.get("title") or "") == norm(label)
                if e.get("role") in roles and named:
                    rc, _ = cua("click", {"pid": self.pid, "window_id": w, "element_token": e["element_token"],
                                          "post_action_wait": "none", "session": "tessera-sweep"})
                    return rc == 0
        return False

    def sheet_text(self) -> str:
        rc, data = cua("get_window_state", {"pid": self.pid, "window_id": self.wid(), "include_screenshot": False,
                                            "tree_format": "elements", "max_depth": 8})
        return " ".join(e.get("label") or "" for e in data.get("elements", [])
                        if e.get("role") == "AXStaticText" and not (e.get("label") or "").startswith("_NS:"))

    def dismiss_dialogs(self, prefer: tuple[str, ...] = (*SYSTEM_CANCEL, "Cancel", "Close", "No", "OK")) -> list[str]:
        """Closes every extra window: Escape first, then a dismissing button."""
        notes = []
        for _ in range(4):
            ds = self.dialogs()
            if not ds:
                return notes
            for d in ds:
                notes.append(d.get("title") or str(d["window_id"]))
                self.press("escape", wid=d["window_id"])
            time.sleep(0.6)
            for d in self.dialogs():
                for label in prefer:
                    if self.click_button(d["window_id"], label):
                        time.sleep(0.6)
                        break
        return notes


# ---------------------------------------------------------------------------------------------
# Recipes


def load_expect(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    return data


def recipe_for(expect: dict, ident: str) -> dict | None:
    """The command's recipe with `{n}`, `{id}`, `$codec` and fixture names filled in."""
    recipe = expect["commands"].get(ident)
    if recipe is None:
        for fam in expect.get("families", []):
            if fnmatch.fnmatchcase(ident, fam["match"]):
                recipe = fam["recipe"]
                break
    if recipe is None:
        return None
    m = re.search(r"(\d+)\D*$", ident)
    fixtures = dict(expect.get("fixtures", {}))
    fixtures["$codec"] = expect.get("codecs", {}).get(ident, "")

    def fill(v):
        if isinstance(v, str):
            if v in fixtures:
                return fixtures[v]
            return v.replace("{id}", ident).replace("{n}", m.group(1) if m else "")
        if isinstance(v, list):
            return [fill(x) for x in v]
        if isinstance(v, dict):
            return {k: fill(x) for k, x in v.items()}
        return v
    return fill(recipe)


class Ctx:
    def __init__(self, row: dict, folder: Path):
        self.row = row
        self.folder = folder
        self.docs: dict[str, Path] = {}
        self.last: Path | None = None
        self.remembered: str | None = None
        self.notes: list[str] = []
        self.baseline_shot: Path | None = None
        self.expected_override: dict = {}


class Sweep:
    def __init__(self, app: App, expect: dict, run_dir: Path, log):
        self.app = app
        self.expect = expect
        self.run_dir = run_dir
        self.shots = run_dir / "shots"
        self.log = log
        self.table = {r["id"]: r for r in parse_table()}
        self.codecs = expect.get("codecs", {})

    # helpers -----------------------------------------------------------------------------
    def table_path(self, ident: str) -> list[str]:
        r = self.table.get(ident)
        if r is None:
            raise HarnessGap(f"{ident} is not in docs/spec/command-coverage.md")
        return r["menu"].split(SEP) + [r["command"]]

    def live_path(self, ident: str, alt_paths: list[list[str]] | None = None) -> list[str] | None:
        candidates = alt_paths if alt_paths else [self.table_path(ident)]
        for path in candidates:
            live = self.app.resolve(path)
            if live:
                return live
        # a level can be read before every submenu or dynamic Window entry is filled
        self.app.load_menu()
        for path in candidates:
            live = self.app.resolve(path)
            if live:
                return live
        return None

    def menu_id(self, ident: str) -> tuple[bool, str]:
        live = self.live_path(ident)
        if not live:
            return False, f"{ident}: not in live menu"
        ok, msg = self.app.invoke(live)
        time.sleep(0.5)
        return ok, msg

    def wait_text(self, path: Path, pred, timeout: float = 4.0) -> tuple[bool, str | None]:
        end = time.time() + timeout
        txt = None
        while True:
            txt = self.app.text(path)
            if txt is not None and pred(txt):
                return True, txt
            if time.time() > end:
                return False, txt
            time.sleep(0.25)

    def alias_of(self, title: str, ctx: Ctx) -> str | None:
        t = title.lstrip("*").rsplit(" - Tessera", 1)[0]
        for alias, p in ctx.docs.items():
            if t == str(p) or t.endswith("/" + p.name):
                return alias
        if t == str(self.app.start_doc):
            return "start"
        return os.path.basename(t) or None

    def doc_aliases(self, ctx: Ctx) -> list[str]:
        out = []
        for p in self.app.docs():
            alias = None
            for a, q in ctx.docs.items():
                if p == str(q):
                    alias = a
            if p == str(self.app.start_doc):
                alias = "start"
            out.append(alias or os.path.basename(p))
        return out

    # steps -------------------------------------------------------------------------------
    def open_doc(self, ctx: Ctx, alias: str, content, ext: str = ".txt", mtime_ago: float | None = None) -> None:
        p = ctx.folder / f"{alias}{ext}"
        p.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            p.write_bytes(content)
        else:
            p.write_bytes(content.encode("utf-8"))
        if mtime_ago is not None:
            t = time.time() - mtime_ago
            os.utime(p, (t, t))
        ctx.docs[alias] = p
        ctx.last = p
        self.app.cli("open", str(p))
        self.app.opened += 1
        end = time.time() + 8
        while time.time() < end:
            if str(p) in self.app.docs() and self.app.text(p) is not None:
                break
            time.sleep(0.25)
        time.sleep(0.3)

    def step(self, ctx: Ctx, s: list) -> None:
        op, args = s[0], s[1:]
        app = self.app
        if op == "open":  # ["open", text, {opts}]
            opts = args[1] if len(args) > 1 else {}
            content = args[0]
            if "hex" in opts:
                content = bytes.fromhex(opts["hex"])
            elif "b64" in opts:
                content = base64.b64decode(opts["b64"])
            self.open_doc(ctx, opts.get("alias", "doc"), content, opts.get("ext", ".txt"), opts.get("mtime_ago"))
        elif op == "open_charset":
            self.open_doc(ctx, "doc", charset_fixture(self.codecs[ctx.row["id"]]), ".txt")
        elif op == "write_file":  # ["write_file", alias, text, ext] (not opened)
            p = ctx.folder / f"{args[0]}{args[2] if len(args) > 2 else '.txt'}"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(args[1], encoding="utf-8")
            ctx.docs[args[0]] = p
        elif op == "open_path_text":  # ["open_path_text", alias, strip]: text is that fixture's path, minus `strip` chars
            text = str(ctx.docs[args[0]])
            if len(args) > 1 and args[1]:
                text = text[:-args[1]]
            self.open_doc(ctx, "doc", text, ".txt")
            app.cli("goto", "1", str(len(text) + 1))
        elif op == "activate":
            app.cli("open", str(ctx.docs[args[0]]))
            time.sleep(0.6)
        elif op == "goto":
            app.cli("goto", str(args[0]), str(args[1]))
            time.sleep(0.25)
        elif op == "cli":
            r = app.cli("run", args[0])
            if r.returncode != 0:
                ctx.notes.append(f"cli {args[0]}: {(r.stderr or r.stdout).strip()[:160]}")
            time.sleep(0.4)
        elif op == "menu":  # by command id, through the live menu
            ok, msg = self.menu_id(args[0])
            if not ok:
                ctx.notes.append(f"setup menu {args[0]}: {msg}")
            time.sleep(0.4)
        elif op == "keys":  # ["keys", "shift+right", n]
            parts = args[0].split("+")
            for _ in range(args[1] if len(args) > 1 else 1):
                app.press(parts[-1], parts[:-1] or None)
            time.sleep(0.3)
        elif op == "type":
            for ch in args[0]:
                app.press(ch.lower(), ["shift"] if ch.isupper() else None)
            time.sleep(0.4)
        elif op == "clip":
            cua("clipboard_write", {"text": args[0]})
        elif op == "clipflavor":
            set_pasteboard_flavor(args[0], args[1])
        elif op == "sleep":
            time.sleep(args[0])
        elif op == "escape":
            app.press("escape")
            time.sleep(0.3)
        elif op == "dismiss":
            ctx.notes.extend(f"dismissed {t}" for t in app.dismiss_dialogs())
        elif op == "click":  # click a button in the newest dialog
            end = time.time() + 4
            while time.time() < end:
                ds = app.dialogs()
                if ds:
                    if app.click_button(ds[-1]["window_id"], args[0]):
                        time.sleep(0.8)
                        return
                time.sleep(0.3)
            ctx.notes.append(f"no dialog button {args[0]!r}")
        elif op == "answer":  # answer a question dialog if one shows
            end = time.time() + 4
            while time.time() < end:
                for d in app.dialogs():
                    for label in args:
                        if app.click_button(d["window_id"], label):
                            ctx.notes.append(f"answered {label} in {d.get('title')!r}")
                            time.sleep(0.8)
                            return
                time.sleep(0.3)
            ctx.notes.append("no question dialog appeared")
        elif op == "toolbar":  # press a toolbar check box by its label
            if not app.click_button(app.wid(), args[0], roles=("AXCheckBox",)):
                ctx.notes.append(f"no toolbar check box {args[0]!r}")
            time.sleep(0.8)
        elif op == "remember":
            ctx.remembered = self.alias_of(app.title(), ctx)
        elif op == "chmod_back":
            p = ctx.docs[args[0]] if args else ctx.last
            os.chmod(p, 0o644)
        elif op == "baseline":
            ctx.baseline_shot = app.shot(self.shots / f"{ctx.row['id']}-base.png")
        elif op == "focus_editor":
            app.front()
        else:
            raise DriverError(f"unknown step {op}")

    # checks ------------------------------------------------------------------------------
    def check(self, ctx: Ctx, c: dict, before: dict) -> tuple[str, str]:
        kind = c["kind"]
        app = self.app
        doc = ctx.docs.get(c.get("doc", "doc"), ctx.last)
        if kind == "text":
            if "equals" in c:
                want = c["equals"]
                ok, got = self.wait_text(doc, lambda t: t == want)
                return ("pass" if ok else "fail"), f"text={got!r}" + ("" if ok else f" want={want!r}")
            if "regex" in c:
                rx = re.compile(c["regex"], re.S)
                ok, got = self.wait_text(doc, lambda t: bool(rx.search(t)))
                return ("pass" if ok else "fail"), f"text={got!r} /{c['regex']}/"
            if "contains" in c:
                ok, got = self.wait_text(doc, lambda t: c["contains"] in t)
                return ("pass" if ok else "fail"), f"text={got!r} contains {c['contains']!r}"
            if "permutation_of" in c:
                orig = sorted(c["permutation_of"].split("\n"))
                ok, got = self.wait_text(doc, lambda t: sorted(t.split("\n")) == orig)
                return ("pass" if ok else "fail"), f"text={got!r} (a reordering of the lines)"
            if "casefold_of" in c:
                o = c["casefold_of"]
                ok, got = self.wait_text(doc, lambda t: t.lower() == o.lower() and t != o)
                return ("pass" if ok else "fail"), f"text={got!r} (same letters, case changed)"
            if "unwrapped_of" in c:
                o = c["unwrapped_of"]
                squash = lambda s: re.sub(r"\s", "", s)
                ok, got = self.wait_text(doc, lambda t: t.count("\n") > o.count("\n") and squash(t) == squash(o))
                return ("pass" if ok else "fail"), f"lines {o.count(chr(10)) + 1} -> {(got or '').count(chr(10)) + 1}, text kept"
            if "decode" in c:
                raw = doc.read_bytes()
                want = raw.decode(c["decode"], errors="replace")
                ok, got = self.wait_text(doc, lambda t: t == want)
                return ("pass" if ok else "fail"), f"text={got!r} want={want!r} ({c['decode']} of {raw.hex()})"
            if c.get("unchanged"):
                time.sleep(1.0)
                got = app.text(doc)
                ok = got == before["text"]
                return ("pass" if ok else "fail"), f"text={got!r} (unchanged from {before['text']!r})"
            if c.get("changed"):
                ok, got = self.wait_text(doc, lambda t: t != before["text"])
                return ("pass" if ok else "fail"), f"text {before['text']!r} -> {got!r}"
        if kind == "disk":
            want = bytes.fromhex(c["hex"]) if "hex" in c else c["equals"].encode("utf-8")
            target = ctx.docs.get(c.get("doc", "doc"), doc)
            end = time.time() + 5
            got = b""
            while time.time() < end:
                got = target.read_bytes()
                if got == want:
                    return "pass", f"{target.name} bytes={got.hex()}"
                time.sleep(0.3)
            return "fail", f"{target.name} bytes={got.hex()} want={want.hex()}"
        if kind == "clipboard":
            end = time.time() + 4
            got = None
            while time.time() < end:
                rc, data = cua("clipboard_read", {"include_text": True})
                got = data.get("text")
                if got is not None and clip_ok(c, got, ctx):
                    return "pass", f"clipboard={got[:200]!r}"
                time.sleep(0.3)
            return "fail", f"clipboard={(got or '')[:200]!r} want {describe_clip(c, ctx)}"
        if kind == "caret":
            end = time.time() + 3
            got = None
            while time.time() < end:
                got = app.caret()
                if got and caret_ok(c, got, before.get("caret")):
                    return "pass", f"caret {before.get('caret')} -> {got}"
                time.sleep(0.3)
            return "fail", f"caret {before.get('caret')} -> {got}, want {c}"
        if kind == "toggle":
            label = c["label"]
            end = time.time() + 3
            got = None
            while time.time() < end:
                got = app.toggles().get(label)
                b = before["toggles"].get(label)
                old, new = toggle_field(before["toggles"], c), toggle_field({label: got}, c)
                if old is not None and new is not None and old != new:
                    return "pass", f"{label}: {b} -> {got}"
                time.sleep(0.3)
            return "fail", f"{label}: {before['toggles'].get(label)} -> {got}"
        if kind == "enabled":
            got = app.toggles()
            bad = {k: (got.get(k) or {}).get("enabled") for k, v in c["states"].items()
                   if (got.get(k) or {}).get("enabled") != v}
            return ("fail" if bad else "pass"), f"toolbar enabled {({k: (got.get(k) or {}).get('enabled') for k in c['states']})}"
        if kind == "dialog":
            end = time.time() + 4
            new = []
            while time.time() < end:
                new = [w for w in app.dialogs() if w["window_id"] not in before["dialog_ids"]]
                if new:
                    break
                time.sleep(0.3)
            if new:
                time.sleep(1.5)  # system panels replace a placeholder window with the real one
                new = [w for w in app.dialogs() if w["window_id"] not in before["dialog_ids"]] or new
                w = max(new, key=lambda x: (x.get("bounds") or {}).get("height", 0))
                # an untitled window is an alert sheet; its content shows in the main window's shot
                shot = app.shot(self.shots / f"{ctx.row['id']}-dialog.png", w["window_id"] if w.get("title") else None)
                notes = app.dismiss_dialogs()
                gone = not app.dialogs()
                res = "pass" if gone else "fail"
                return res, f"window {w.get('title')!r} appeared; dismissed={gone} shot={shot}"
            # an in-window modal (Zed's) shows as a pixel change instead
            shot = app.shot(self.shots / f"{ctx.row['id']}-dialog.png")
            d = pixel_diff(before["shot"], shot, "all") if before.get("shot") and shot else {"significant": False}
            app.press("escape")
            time.sleep(0.5)
            if d.get("significant"):
                return "pass", f"in-window modal: {d['changed']} px changed; escaped; shot={shot}"
            return "fail", f"no dialog window and no visible change; shot={shot}"
        if kind == "pixels":
            region = c.get("region", "editor")
            base = ctx.baseline_shot or before.get("shot")
            time.sleep(c.get("settle", 0.8))
            shot = app.shot(self.shots / f"{ctx.row['id']}-after.png")
            if not base or not shot:
                return "fail", "screenshot unavailable"
            d = pixel_diff(base, shot, region)
            res = "pass" if d["significant"] else "fail"
            return res, f"{region}: {d['changed']} px changed bbox={d['bbox']} base={base.name} after={shot.name}"
        if kind == "title":
            end = time.time() + 4
            t = app.title()
            while time.time() < end:
                t = app.title()
                if title_ok(c, t, before["title"]):
                    return "pass", f"title {before['title']!r} -> {t!r}"
                time.sleep(0.3)
            return "fail", f"title {before['title']!r} -> {t!r}, want {c}"
        if kind == "active":
            want = ctx.remembered if c["alias"] == "$remembered" else c["alias"]
            wants = want if isinstance(want, list) else [want]
            end = time.time() + 4
            got = None
            while time.time() < end:
                got = self.alias_of(app.title(), ctx)
                if got in wants:
                    return "pass", f"active document {got}"
                time.sleep(0.3)
            return "fail", f"active document {got}, want {wants}"
        if kind == "docs":
            end = time.time() + 5
            got = None
            while time.time() < end:
                got = self.doc_aliases(ctx)
                if docs_ok(c, got, before["docs"]):
                    return "pass", f"documents {before['docs']} -> {got}"
                time.sleep(0.4)
            return "fail", f"documents {before['docs']} -> {got}, want {c}"
        if kind == "window":
            end = time.time() + c.get("wait", 4)
            w = None
            while time.time() < end:
                w = app.main_window()
                if w and before.get("window") and (
                        w.get("layer") != before["window"].get("layer")
                        or w.get("bounds") != before["window"].get("bounds")):
                    return "pass", f"window layer/bounds {before['window'].get('layer')}/{before['window'].get('bounds')} -> {w.get('layer')}/{w.get('bounds')}"
                time.sleep(0.4)
            return "fail", f"window unchanged {w and (w.get('layer'), w.get('bounds'))}"
        if kind == "mode":
            m = ctx.last.stat().st_mode
            ok = not (m & 0o200) if c.get("write_bit") is False else bool(m & 0o200)
            end = time.time() + 3
            while not ok and time.time() < end:
                time.sleep(0.3)
                m = ctx.last.stat().st_mode
                ok = not (m & 0o200) if c.get("write_bit") is False else bool(m & 0o200)
            return ("pass" if ok else "fail"), f"{ctx.last.name} mode={oct(m & 0o777)}"
        if kind == "hash":
            data = c["of"].encode("utf-8")
            want = hashlib.new(c["algo"], data).hexdigest()
            end = time.time() + 4
            got = None
            while time.time() < end:
                rc, d = cua("clipboard_read", {"include_text": True})
                got = (d.get("text") or "").strip()
                if got.lower() == want:
                    return "pass", f"clipboard={got}"
                time.sleep(0.3)
            return "fail", f"clipboard={got!r} want {want}"
        if kind == "alive":
            time.sleep(1.0)
            return ("unverifiable" if app.alive() else "fail"), c.get("why", "invoked; no observable effect checked")
        raise DriverError(f"unknown check {kind}")

    # one command -------------------------------------------------------------------------
    def run_one(self, row: dict) -> dict:
        ident = row["id"]
        res = {"menu": row["menu"], "command": row["command"], "id": ident, "status": row["status"],
               "check": "", "result": "", "evidence": "", "shot": None}
        t0 = time.time()
        recipe = recipe_for(self.expect, ident) if row["performed"] else {}
        if recipe is None:
            res.update(check="none", result="unverifiable", evidence="no recipe in expect.json")
            return res
        if "excluded" in recipe:
            res.update(check="excluded", result="excluded", evidence=recipe["excluded"])
            return res
        checks = recipe.get("checks", [])
        res["check"] = ", ".join(describe_check(c) for c in checks) if row["performed"] else "shown disabled"
        for attempt in (1, 2):
            try:
                out = self.execute(row, recipe, checks) if row["performed"] else self.shown_disabled(row)
            except DriverError as e:
                out = {"result": "fail", "evidence": f"harness error: {e}"}
            except Exception as e:  # a harness bug records this row and keeps the run going
                self.app.state_key = "dirty"
                res.update(result="harness_gap", evidence=f"{type(e).__name__}: {e}")
                break
            if not self.app.alive():
                out["result"] = "fail"
                out["evidence"] += f" | APP EXITED (code {self.app.proc.returncode})"
                try:
                    self.app.start(f"crash after {ident}")
                except DriverError as e:
                    self.app.state_key = "dirty"
                    out["evidence"] += f" | restart failed: {e}"
                res.update(out)
                break
            if out["result"] != "fail" or attempt == 2:
                if attempt == 2:
                    out["evidence"] = f"retry: {out['evidence']} | first attempt: {res['evidence']}"
                    res["retried"] = True
                res.update(out)
                break
            # One retry from a fresh app: a failure must reproduce before it is reported.
            res["evidence"] = out["evidence"]
            res["shot"] = self.fail_shot(f"{ident}-fail1.png")
            self.app.state_key = "dirty"
        if res["result"] == "fail" and self.app.alive():
            res["shot"] = self.fail_shot(f"{ident}-fail.png")
        if self.app.alive() and self.app.dialogs():
            self.app.dismiss_dialogs()
            if self.app.dialogs():
                self.app.state_key = "dirty"
        res["secs"] = round(time.time() - t0, 1)
        return res

    def fail_shot(self, name: str) -> str | None:
        shot = self.app.shot(self.shots / name)
        return str(shot) if shot else None

    def shown_disabled(self, row: dict) -> dict:
        if self.app.state_key == "dirty" or not self.app.alive():
            self.app.start(f"after a state change before {row['id']}")
        live = self.live_path(row["id"])
        ran, msg = self.app.invoke(live) if live else (False, "not in the live menu")
        ok = live is not None and not ran and item_disabled(live, msg)
        return {"result": "disabled" if ok else "fail",
                "evidence": f"live menu {live}: {msg}; table: {row['status'][:80]}"}

    def execute(self, row: dict, recipe: dict, checks: list[dict]) -> dict:
        app = self.app
        ident = row["id"]
        group = recipe.get("group")
        groups = self.expect.get("groups", {})
        # state_key: None (plain documents), a group name, or "dirty" (a recipe left global state)
        if group:
            restart = app.state_key != group
        else:
            restart = bool(recipe.get("fresh")) or app.state_key is not None or app.opened > 24
        if restart or not app.alive():
            reason = "fresh" if recipe.get("fresh") else (f"group {group}" if group else
                                                          "after a state change" if app.state_key else "document limit")
            app.start(f"{reason} before {ident}")
        ctx = Ctx(row, self.run_dir / "docs" / (group or ident))
        if group and app.state_key != group:
            gctx = Ctx(row, ctx.folder)
            for s in groups[group]["setup"]:
                self.step(gctx, s)
            app.group_docs = dict(gctx.docs)
            app.state_key = group
        if group:
            ctx.docs.update(getattr(app, "group_docs", {}))
        app.front()
        for s in recipe.get("setup", []):
            self.step(ctx, s)
        alt_paths = recipe.get("menu_paths")
        if alt_paths:
            alt_paths = [
                [re.sub(r"\$([A-Za-z0-9_]+)", lambda m: ctx.docs[m.group(1)].name if m.group(1) in ctx.docs else m.group(0), seg) for seg in p]
                for p in alt_paths
            ]
        live = self.live_path(ident, alt_paths)
        if not live:
            return {"result": "fail", "evidence": f"menu path {alt_paths or self.table_path(ident)} not found in the live menu"}
        before = self.capture(ctx, checks)
        ok, msg = app.invoke(live)
        if not ok:
            if item_disabled(live, msg):
                why = recipe.get("disabled_ok")
                return {"result": "unverifiable" if why else "fail",
                        "evidence": f"menu item disabled in this context ({msg}); {why or 'expected enabled'}"}
            return {"result": "fail", "evidence": f"invoke_menu refused: {msg}"}
        time.sleep(recipe.get("wait", 0.6))
        # a dialog check reads the dialog before any later step
        results = []
        for c in checks:
            if c["kind"] == "dialog":
                results.append(self.check(ctx, c, before))
        for s in recipe.get("after", []):
            self.step(ctx, s)
        for c in checks:
            if c["kind"] != "dialog":
                results.append(self.check(ctx, c, before))
        for s in recipe.get("cleanup", []):
            self.step(ctx, s)
        stray = app.dismiss_dialogs() if app.alive() else []
        if recipe.get("restart_after"):
            app.state_key = "dirty"
        order = {"fail": 0, "unverifiable": 1, "pass": 2}
        result = min((r[0] for r in results), key=lambda r: order[r]) if results else "unverifiable"
        ev = " | ".join(r[1] for r in results)
        if ctx.notes:
            ev += " | notes: " + "; ".join(ctx.notes)
        if stray:
            ev += f" | dismissed after: {stray}"
        return {"result": result, "evidence": ev}

    def capture(self, ctx: Ctx, checks: list[dict]) -> dict:
        app = self.app
        kinds = {c["kind"] for c in checks}
        before: dict = {"dialog_ids": {w["window_id"] for w in app.dialogs()}}
        if kinds & {"text"} and ctx.last:
            before["text"] = app.text(ctx.last)
        if "caret" in kinds:
            before["caret"] = app.caret()
        if kinds & {"toggle", "enabled"}:
            wanted = [c for c in checks if c["kind"] == "toggle"]
            before["toggles"] = app.toggles()
            end = time.time() + 5
            while any(toggle_field(before["toggles"], c) is None for c in wanted) and time.time() < end:
                time.sleep(0.3)  # the accessibility tree can still be incomplete
                before["toggles"] = app.toggles()
        if kinds & {"pixels", "dialog"} and not ctx.baseline_shot:
            before["shot"] = app.shot(self.shots / f"{ctx.row['id']}-before.png")
        if kinds & {"title", "active"}:
            before["title"] = app.title()
        if "docs" in kinds:
            before["docs"] = self.doc_aliases(ctx)
        if "window" in kinds:
            before["window"] = app.main_window()
        if "clipboard" in kinds or "hash" in kinds:
            if not any(c.get("keep_clipboard") for c in checks):
                cua("clipboard_write", {"text": "SWEEP-SENTINEL"})
        return before

    # round trips -------------------------------------------------------------------------
    def roundtrips(self) -> list[dict]:
        out = [self.rt_close_no_yes(), self.rt_encoding(), self.rt_exit()]
        return out

    def _rt(self, name: str, fn) -> dict:
        t0 = time.time()
        res = {"menu": "Round trip", "command": name, "id": "-", "status": "-", "check": name,
               "result": "", "evidence": "", "shot": None}
        try:
            r, ev = fn()
        except DriverError as e:
            r, ev = "fail", f"harness error: {e}"
        res.update(result=r, evidence=ev, secs=round(time.time() - t0, 1))
        if r == "fail" and self.app.alive():
            res["shot"] = str(self.app.shot(self.shots / f"rt-{name.split()[0]}-fail.png"))
        return res

    def rt_close_no_yes(self) -> dict:
        def run():
            app = self.app
            app.start("round trip: close questions")
            ctx = Ctx({"id": "RT_CLOSE"}, self.run_dir / "docs/rt-close")
            self.open_doc(ctx, "doc", "original\n")
            p = ctx.docs["doc"]
            ev = []
            for answer, want_disk in (("No", "original\n"), ("Yes", "original\noriginal\n")):
                if str(p) not in app.docs():
                    self.open_doc(ctx, "doc", p.read_text(encoding="utf-8"))
                app.cli("goto", "1", "1")
                app.cli("run", "IDM_EDIT_DUP_LINE")
                ok, txt = self.wait_text(p, lambda t: t != p.read_text(encoding="utf-8"))
                before_ids = {w["window_id"] for w in app.dialogs()}
                ok, msg = self.menu_id("IDM_FILE_CLOSE")
                q = None
                end = time.time() + 5
                while time.time() < end and not q:
                    new = [w for w in app.dialogs() if w["window_id"] not in before_ids]
                    q = new[-1] if new else None
                    time.sleep(0.3)
                if not q:
                    return "fail", f"{answer}: no Save question after File › Close ({msg})"
                shot = app.shot(self.shots / f"rt-close-question-{answer}.png")
                question = app.sheet_text()
                clicked = app.click_button(q["window_id"], answer)
                time.sleep(1.5)
                disk = p.read_text(encoding="utf-8")
                closed = str(p) not in app.docs()
                ev.append(f"{answer}: question {question!r} shot={shot} clicked={clicked} "
                          f"closed={closed} disk={disk!r}")
                if not (clicked and closed and disk == want_disk):
                    return "fail", " | ".join(ev)
            return "pass", " | ".join(ev)
        return self._rt("Close with the Save question: No keeps the disk, Yes writes it", run)

    def rt_encoding(self) -> dict:
        def run():
            app = self.app
            app.start("round trip: encoding")
            ctx = Ctx({"id": "RT_ENC"}, self.run_dir / "docs/rt-enc")
            text = "héllo wörld €\n"
            self.open_doc(ctx, "doc", text)
            p = ctx.docs["doc"]
            ev = []
            for conv, want in (("IDM_FORMAT_CONV2_UTF_16LE", b"\xff\xfe" + text.encode("utf-16-le")),
                               ("IDM_FORMAT_CONV2_AS_UTF_8", text.encode("utf-8"))):
                ok1, m1 = self.menu_id(conv)
                ok2, m2 = self.menu_id("IDM_FILE_SAVE")
                end = time.time() + 5
                got = p.read_bytes()
                while time.time() < end and got != want:
                    time.sleep(0.3)
                    got = p.read_bytes()
                ev.append(f"{conv}+Save: disk={got.hex()} want={want.hex()}")
                if got != want:
                    return "fail", " | ".join(ev)
            return "pass", " | ".join(ev)
        return self._rt("Encoding UTF-8 -> UTF-16 LE BOM -> UTF-8 on disk", run)

    def rt_exit(self) -> dict:
        def run():
            app = self.app
            app.start("round trip: exit")
            ok, msg = self.menu_id("IDM_FILE_EXIT")
            end = time.time() + 15
            while time.time() < end and app.alive():
                time.sleep(0.5)
            if app.alive():
                shot = app.shot(self.shots / "rt-exit-fail.png")
                return "fail", f"File › Exit with only a clean document: still running after 15 s ({msg}) shot={shot}"
            code = app.proc.returncode  # negative: killed by that signal
            if not ok or code != 0:
                return "fail", f"File › Exit with only a clean document: menu ok={ok} ({msg}), exit code {code}"
            return "pass", f"File › Exit with only a clean document: process exited with code {code}"
        return self._rt("File › Exit on a clean throwaway document", run)


# ---------------------------------------------------------------------------------------------
# Small predicates


def charset_fixture(codec: str) -> bytes:
    """ASCII around high bytes that `codec` decodes strictly; never valid UTF-8. A multibyte codec
    gets a fixture holding at least one two-byte character, whatever its alias."""
    for cand in (b"x\xb0\xa1y\xc4\xe3z\n", b"x\xb1\xa1y\n", b"x\x82\xa0y\n"):
        try:
            if len(cand.decode(codec)) < len(cand):
                return cand
        except UnicodeDecodeError:
            continue
    picks = []
    for b in range(0xC0, 0xFF):
        try:
            ch = bytes([b]).decode(codec)
        except UnicodeDecodeError:
            continue
        if ch.isalpha():
            picks.append(b)
        if len(picks) == 4:
            break
    if not picks:  # an ASCII fixture would equal the buffer whether or not the command reinterprets it
        raise HarnessGap(f"no non-ASCII fixture for codec {codec}")
    body = b"x"
    for b in picks:
        body += bytes([b]) + b"y"
    return body + b"\n"


def clip_ok(c: dict, got: str, ctx: Ctx) -> bool:
    norm_got = got.replace("\r\n", "\n")
    if "equals" in c:
        return norm_got == c["equals"]
    if "equals_path" in c:
        p = ctx.docs[c["equals_path"]]
        want = {"full": str(p), "name": p.name, "dir": str(p.parent)}[c.get("part", "full")]
        return norm_got.rstrip("\n") == want
    if "contains_all" in c:
        items = [str(ctx.docs[a]) if c.get("paths") else ctx.docs[a].name for a in c["contains_all"]]
        return all(i in norm_got for i in items)
    if "contains" in c:
        return c["contains"] in norm_got
    if "regex" in c:
        return bool(re.search(c["regex"], norm_got, re.S))
    return norm_got != "SWEEP-SENTINEL"


def describe_clip(c: dict, ctx: Ctx) -> str:
    return json.dumps({k: v for k, v in c.items() if k != "kind"})


def caret_ok(c: dict, got: tuple[int, int], before) -> bool:
    if c.get("moved"):
        return got != before
    if "line" in c and got[0] != c["line"]:
        return False
    if "col" in c and got[1] != c["col"]:
        return False
    if "col_in" in c and got[1] not in c["col_in"]:
        return False
    return True


def title_ok(c: dict, t: str, before: str) -> bool:
    if "regex" in c:
        return bool(re.search(c["regex"], t))
    return t != before


def docs_ok(c: dict, got: list[str], before: list[str]) -> bool:
    """Every condition given must hold."""
    ok = True
    if "equals" in c:
        ok &= sorted(got) == sorted(c["equals"])
    if "contains" in c:
        ok &= any(c["contains"] in g for g in got)
    if "lacks" in c:
        ok &= all(a not in got for a in c["lacks"])
    if "has" in c:
        ok &= all(a in got for a in c["has"])
    if "count_delta" in c:
        ok &= len(got) - len(before) == c["count_delta"]
    if not set(c) & {"equals", "contains", "lacks", "has", "count_delta"}:
        ok = got != before
    return ok


def describe_check(c: dict) -> str:
    k = c["kind"]
    extra = {x: y for x, y in c.items() if x != "kind"}
    if k == "text" and "equals" in extra:
        return "text (exact)"
    if k == "text":
        return "text (" + ",".join(extra) + ")"
    if k in ("toggle", "enabled"):
        return f"{k} ({extra.get('label') or ','.join(extra.get('states', {}))})"
    if k == "pixels":
        return f"pixels ({extra.get('region', 'editor')})"
    if k == "alive":
        return "smoke"
    return k


# ---------------------------------------------------------------------------------------------
# Report


def write_report(results: list[dict], out_json: Path, out_md: Path, meta: dict) -> dict:
    totals: dict[str, int] = {}
    for r in results:
        totals[r["result"]] = totals.get(r["result"], 0) + 1
    meta = dict(meta, totals=totals, retried=[r["id"] for r in results if r.get("retried")])
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps({"meta": meta, "results": results}, indent=1, ensure_ascii=False),
                        encoding="utf-8")
    lines = [f"# Feature sweep {meta['run_id']}", "",
             f"App: `{meta['app']}`  ", f"Started {meta['started']}, took {meta.get('minutes', '?')} min.  ",
             "Totals: " + ", ".join(f"{k} {v}" for k, v in sorted(totals.items())) + "  ",
             "Retried once after a first failure: " + (", ".join(f"`{i}`" for i in meta["retried"]) or "none") + "  ",
             f"Clipboard: {meta.get('clipboard', '')}", "",
             "| Menu | Command | Id | Check | Result | Evidence |", "|---|---|---|---|---|---|"]
    for r in results:
        ev = (r.get("evidence") or "").replace("|", "\\|").replace("\n", " ")
        if r.get("shot"):
            ev += f" [shot]({r['shot']})"
        lines.append(f"| {r['menu']} | {r['command'].replace('|', '/')} | `{r['id']}` | {r['check']} | "
                     f"**{r['result']}** | {ev[:600]} |")
    out_md.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return totals


# ---------------------------------------------------------------------------------------------
# CLI


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run", help="drive the app and write results")
    r.add_argument("--app", type=Path, required=True, help="Tessera.app bundle to launch (never the owner's instance)")
    r.add_argument("--root", type=Path, default=DEFAULT_ROOT, help="throwaway evidence root")
    r.add_argument("--run-id", default=time.strftime("%Y%m%d-%H%M%S"))
    r.add_argument("--only", default="", help="comma-separated IDM ids or fnmatch patterns")
    r.add_argument("--menu", default="", help="only rows whose menu starts with this")
    r.add_argument("--no-roundtrips", action="store_true")
    r.add_argument("--roundtrips-only", action="store_true")
    p = sub.add_parser("plan", help="print each command's check without running anything")
    p.add_argument("--only", default="")
    args = ap.parse_args()

    expect = load_expect(HERE / "expect.json")
    rows = parse_table()
    if args.only:
        pats = [s.strip() for s in args.only.split(",") if s.strip()]
        rows = [r for r in rows if any(fnmatch.fnmatchcase(r["id"], p) for p in pats)]
    if getattr(args, "menu", ""):
        rows = [r for r in rows if r["menu"].startswith(args.menu)]

    if args.cmd == "plan":
        missing = 0
        for row in rows:
            rec = recipe_for(expect, row["id"])
            if not row["performed"]:
                kind = "shown disabled"
            elif rec is None:
                kind = "NO RECIPE"
                missing += 1
            elif "excluded" in rec:
                kind = "excluded: " + rec["excluded"]
            else:
                kind = ", ".join(describe_check(c) for c in rec.get("checks", []))
            print(f"{row['id']:<48} {kind}")
        print(f"{len(rows)} rows, {missing} without a recipe")
        return 1 if missing else 0

    if not args.app.joinpath("Contents/MacOS/Tessera").exists():
        print(f"no Tessera binary in {args.app}", file=sys.stderr)
        return 2
    run_dir = args.root / args.run_id
    out_json = args.root / "results" / f"{args.run_id}.json"
    out_md = args.root / "results" / f"{args.run_id}.md"
    taken = [p for p in (run_dir, out_json, out_md) if p.exists()]
    if taken:
        print(f"run id {args.run_id!r} already used under {args.root}: {', '.join(map(str, taken))}; "
              "pick another --run-id", file=sys.stderr)
        return 2
    run_dir.mkdir(parents=True)
    log_path = run_dir / "sweep.log"

    def log(msg: str) -> None:
        line = f"{time.strftime('%H:%M:%S')} {msg}"
        print(line, flush=True)
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(line + "\n")

    app = App(args.app, run_dir, log)
    sweep = Sweep(app, expect, run_dir, log)
    started = time.time()
    meta = {"run_id": args.run_id, "app": str(args.app), "started": time.strftime("%Y-%m-%d %H:%M:%S"),
            "clipboard": "overwritten by the sweep (sentinels and fixture values)"}
    results: list[dict] = []
    try:
        app.start("initial")
        if not args.roundtrips_only:
            for i, row in enumerate(rows, 1):
                res = sweep.run_one(row)
                results.append(res)
                log(f"[{i}/{len(rows)}] {row['id']}: {res['result']} {res.get('evidence', '')[:220]}")
                if i % 20 == 0:
                    write_report(results, out_json, out_md, meta)
        if not args.no_roundtrips:
            for res in sweep.roundtrips():
                results.append(res)
                log(f"[round trip] {res['command']}: {res['result']} {res['evidence'][:300]}")
    finally:
        app.stop()
        meta["minutes"] = round((time.time() - started) / 60, 1)
        totals = write_report(results, out_json, out_md, meta)
        log(f"done in {meta['minutes']} min: {totals}; {out_md}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
