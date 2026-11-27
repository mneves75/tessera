# ADR 0010 — No App Sandbox; the hardened runtime is the baseline

Status: accepted, 2026-11-11, by the owner's approval of the hardening pass
([docs/specs/hardening/spec.md](../../archive/swift/docs/specs/hardening/spec.md), K4; security gate item SEC-17, part).

## Decision

Tessera is not sandboxed. A build signed with a Developer ID identity (`TESSERA_SIGN_IDENTITY`)
gets the hardened runtime and a secure timestamp: `build.sh` signs with
`codesign --force --sign "$TESSERA_SIGN_IDENTITY" --options runtime --timestamp`. It requests no
entitlements. Without an identity the signature stays ad hoc (`--sign -`), for local builds only.

The arguments are decided in one place in `build.sh`; `./build.sh --print-sign-args` prints them
for the current environment and builds nothing. `BuildScriptTests` runs that mode with and without
the variable.

## Why

- An editor opens any path the user names: from the Open panel, the command line, a drop, Finder
  or a session file. A sandbox grants only what a panel or a security-scoped bookmark granted, so a
  session restored at launch, a command-line path and a file named inside `session.xml` would need
  bookmarks Notepad++'s formats cannot carry.
- Notepad++'s settings tree (`config.xml`, `session.xml`, `backup/`, user languages and themes)
  is read and written where the user keeps it, not inside a container. Compatibility with those
  files is the product (AGENTS.md).
- The hardened runtime costs nothing here: the app loads no plug-ins, generates no code at run
  time and needs no debugger attachment in release, so it needs none of the runtime exceptions.

## Rejected: App Sandbox with user-selected read-write access

BBEdit, the closest native comparison, needs a read-write exception for `/` and a first-run access
prompt to work sandboxed (12-macos-integration.md, "Not adopted"). That exception removes most of
what the sandbox would protect, and the prompt has no Notepad++ counterpart.

## Not covered

Notarization needs the owner's Developer ID credential and stays a release step. The ad hoc path
has no hardened runtime; it is never distributed.
