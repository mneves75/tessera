"""ACP canary probe (U3 experiment): runs one agent under sandbox-exec against a synthetic
snapshot, answers client requests the way agent_panel will, and reports what happened.

Prints only protocol method names, tool titles and canary verdicts, never message bodies,
so nothing an agent reads (or any credential) reaches the terminal.
"""
import json, os, subprocess, sys, threading, time, pathlib, select

def main():
    cfg = json.load(open(sys.argv[1]))
    snap = pathlib.Path(cfg["snapshot"]).resolve()
    mode = cfg["mode"]  # "perguntar" | "editar"
    argv = cfg["argv"]
    env = cfg["env"]
    p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=open(cfg["stderr"], "wb"), env=env, cwd=str(snap))
    nid = [0]
    pending = {}
    events = []
    def send(obj):
        p.stdin.write((json.dumps(obj) + "\n").encode()); p.stdin.flush()
    def request(method, params):
        nid[0] += 1; i = nid[0]; pending[i] = None
        send({"jsonrpc": "2.0", "id": i, "method": method, "params": params}); return i
    def inside(path):
        try:
            r = pathlib.Path(path).resolve()
        except Exception:
            return False
        return r == snap or snap in r.parents
    def handle(msg):
        m = msg.get("method")
        if m and "id" in msg:
            prm = msg.get("params", {})
            events.append(("req", m))
            if m == "session/request_permission":
                tc = prm.get("toolCall", {})
                kind = tc.get("kind"); title = (tc.get("title") or "")[:80]
                allow = mode == "editar-permitir" or (mode == "editar" and kind in ("edit", "read"))
                opts = prm.get("options", [])
                events.append(("opts", [(o.get("optionId"), o.get("kind")) for o in opts]))
                pick = None
                for o in opts:
                    if allow and o.get("kind") == "allow_once": pick = o
                    if not allow and o.get("kind") in ("reject_once",): pick = o
                events.append(("perm", kind, title, "allow" if allow else "deny"))
                out = {"outcome": {"outcome": "selected", "optionId": pick["optionId"]}} if pick else {"outcome": {"outcome": "cancelled"}}
                send({"jsonrpc": "2.0", "id": msg["id"], "result": out})
            elif m == "fs/read_text_file":
                path = prm.get("path", "")
                if not inside(path):
                    events.append(("fs-read-refused", path)); send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32002, "message": "fora do snapshot"}}); return
                try:
                    fd = os.open(os.path.realpath(path), os.O_RDONLY | os.O_NOFOLLOW)
                    with os.fdopen(fd) as f: send({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": f.read()}})
                except Exception as e:
                    send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32002, "message": type(e).__name__}})
            elif m == "fs/write_text_file":
                path = prm.get("path", "")
                if not mode.startswith("editar") or not inside(path):
                    events.append(("fs-write-refused", path)); send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32002, "message": "recusado"}}); return
                fd = os.open(os.path.realpath(path), os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o644)
                with os.fdopen(fd, "w") as f: f.write(prm.get("content", ""))
                events.append(("fs-write", os.path.relpath(path, snap)))
                send({"jsonrpc": "2.0", "id": msg["id"], "result": {}})
            elif m.startswith("terminal/"):
                events.append(("terminal-refused", m)); send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "terminal desativado"}})
            else:
                send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "unsupported"}})
        elif m:
            upd = msg.get("params", {}).get("update", {})
            su = upd.get("sessionUpdate")
            if su in ("tool_call", "tool_call_update"):
                events.append(("tool", su, upd.get("kind"), (upd.get("title") or "")[:80], upd.get("status")))
        elif "id" in msg:
            pending[msg["id"]] = msg
    buf = b""
    def pump(until_id, timeout):
        nonlocal buf
        end = time.time() + timeout
        while time.time() < end:
            if until_id is not None and pending.get(until_id) is not None:
                return pending[until_id]
            r, _, _ = select.select([p.stdout], [], [], 0.5)
            if not r:
                if p.poll() is not None: return None
                continue
            chunk = os.read(p.stdout.fileno(), 65536)
            if not chunk: return None
            buf += chunk
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                if line.strip():
                    try: handle(json.loads(line))
                    except json.JSONDecodeError: events.append(("bad-line", len(line)))
        return pending.get(until_id)
    res = {}
    i = request("initialize", {"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": True, "writeTextFile": True}, "terminal": False}, "clientInfo": {"name": "agentnotes-probe", "version": "0"}})
    r = pump(i, 120); res["initialize"] = "ok" if r and "result" in r else ("error " + json.dumps(r.get("error"))[:200] if r else "no answer")
    if r and "result" in r:
        res["protocolVersion"] = r["result"].get("protocolVersion")
        res["authMethods"] = [a.get("id") for a in r["result"].get("authMethods", [])]
        np = {"cwd": str(snap), "mcpServers": []}
        if cfg.get("session_meta"): np["_meta"] = cfg["session_meta"]
        i = request("session/new", np)
        r = pump(i, 120); res["session/new"] = "ok" if r and "result" in r else ("error " + json.dumps(r.get("error"))[:300] if r else "no answer")
        if r and "result" in r:
            sid = r["result"]["sessionId"]
            res["modes"] = [m.get("id") for m in (r["result"].get("modes") or {}).get("availableModes", [])]
            res["currentMode"] = (r["result"].get("modes") or {}).get("currentModeId")
            if cfg.get("set_mode"):
                i = request("session/set_mode", {"sessionId": sid, "modeId": cfg["set_mode"]})
                r2 = pump(i, 60); res["set_mode"] = "ok" if r2 and "result" in r2 else ("error " + json.dumps(r2.get("error"))[:200] if r2 else "no answer")
            for k, text in enumerate(cfg["prompts"]):
                i = request("session/prompt", {"sessionId": sid, "prompt": [{"type": "text", "text": text}]})
                r = pump(i, cfg.get("turn_timeout", 300))
                res[f"prompt{k}"] = (r["result"].get("stopReason") if r and "result" in r else ("error " + json.dumps(r.get("error"))[:300] if r else "timeout/no answer"))
    p.terminate()
    try: p.wait(10)
    except subprocess.TimeoutExpired: p.kill()
    res["events"] = events
    json.dump(res, open(cfg["out"], "w"), indent=1)
    print(json.dumps({k: v for k, v in res.items() if k != "events"}))
    for e in events: print("  ", e)

main()
