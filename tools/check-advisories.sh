#!/bin/zsh
# Checks Cargo.lock against the RustSec advisory database with cargo-audit.
#
#   tools/check-advisories.sh              fetches the database first, then audits
#   tools/check-advisories.sh --no-fetch   audits against the database already cached
#
# Any other argument is passed to `cargo audit`. A developer check, never run by the app.
# Without --no-fetch, cargo-audit downloads the RustSec database from GitHub into
# ~/.cargo/advisory-db; it sends nothing about this repository. ./init.sh --advisories runs it
# with --no-fetch. The ids in .cargo/audit.toml are ignored; each has its verdict in
# docs/security/dependency-advisories.md.
#
# Exit status: 0 when no advisory is left unignored, 1 when one is, 2 when cargo-audit is not
# installed or the run itself failed.
set -u

repo="${0:A:h:h}"
if ! cargo audit --version >/dev/null 2>&1; then
	print -u2 "check-advisories.sh: cargo-audit is not installed (cargo install cargo-audit --locked)"
	exit 2
fi
# From the repository root, so cargo-audit reads .cargo/audit.toml.
cd "$repo" || exit 2
python3 -I -c '
import pathlib, re, sys, tomllib

audit = tomllib.loads(pathlib.Path(".cargo/audit.toml").read_text(encoding="utf-8"))
ignored = audit.get("advisories", {}).get("ignore", [])
doc_text = pathlib.Path("docs/security/dependency-advisories.md").read_text(encoding="utf-8")
documented = set()
for line in doc_text.splitlines():
    year = None
    for m in re.finditer(r"RUSTSEC-(\d{4})-(\d{4})|(?<=, )-(\d{4})\b", line):
        if m.group(1):
            year = m.group(1)
            documented.add(f"RUSTSEC-{year}-{m.group(2)}")
        elif year:
            documented.add(f"RUSTSEC-{year}-{m.group(3)}")
missing = [aid for aid in ignored if aid not in documented]
if missing:
    sys.exit(f"check-advisories: .cargo/audit.toml ids missing from docs/security/dependency-advisories.md: {missing}")
' || exit 1
cargo audit --file "$repo/Cargo.lock" "$@"
result=$?
(( result > 1 )) && exit 2
exit $result
