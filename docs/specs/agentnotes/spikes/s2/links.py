"""Resolves the top-level links of an agent's config folder (one often links into another).
Default: prints a sandbox-exec read clause. --list: prints one resolved target per line (for bwrap)."""
import os, sys
args = [a for a in sys.argv[1:] if a != "--list"]; listing = "--list" in sys.argv
d = args[0]; targets = []
for n in sorted(os.listdir(d)):
    p = os.path.join(d, n)
    if os.path.islink(p):
        t = os.path.realpath(p)
        home = os.path.realpath(os.path.expanduser("~"))
        bad = any(c in t for c in '"\\\n\r\t ') or not any(t.startswith(r.rstrip("/") + "/") for r in [home] + os.environ.get("LINKS_ALLOW", "").split()) \
            or any(t == home + "/" + x or t.startswith(home + "/" + x + "/") for x in (".ssh", ".gnupg", ".aws", ".config", "Library"))
        if bad:
            sys.exit(f"links.py: refusing link target {t!r}")
        if os.path.exists(t) and t not in targets:
            targets.append(t)
if listing:
    print("\n".join(targets))
elif targets:
    print("(allow file-read* " + " ".join(f'(subpath "{t}")' if os.path.isdir(t) else f'(literal "{t}")' for t in targets) + ")")
