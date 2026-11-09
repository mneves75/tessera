# 16 — Tracking Notepad++ releases

1. Clone the new tag into `.scratch/upstream/npp-<tag>`; record its commit.
2. Diff it against the pinned tag for: vendored trees (`scintilla/`, `lexilla/`, `boostregex/`),
   every file in `portability-ledger.csv`, `menuCmdID.h`, `Parameters.cpp` (formats and defaults),
   `langs.model.xml`, `stylers.model.xml`, shipped themes, UDLs, functionList and API files.
3. Update the vendored copies and `upstream.lock` in one change; re-check every compat shim and
   extracted file; update the spec rows whose sources moved.
4. Re-run the oracle on the new reference build; keep the old goldens, add the new ones beside them.
5. Bump the baseline in `00-overview.md` only when all of the above pass.
