# Domain docs

Single-context repository. Before exploring, read:

- `docs/spec/00-overview.md` and the spec chapter that owns the behavior (`docs/spec/*.md`). The
  chapters are the domain model: each Notepad++ behavior has an id (`ENC-SAVE-1`, `VIEW-EXT-1`,
  `MAC-CHROME-3`…) and cites Notepad++'s source at tag `v8.9.9`.
- `docs/adr/`: the ADRs that touch the area. ADR 0011 (Rust on Zed) supersedes the Swift-era
  engine and build ADRs; each superseded ADR says so at its top.
- `GLOSSARY.md` at the root, if it exists (none yet; `/domain-modeling` creates it when a term is
  settled).

Use the spec's vocabulary: a Notepad++ command is named by its `IDM_*` id, a document's encoding
and line ending by the names in `05-encodings.md`, the two editor groups as "main view" and "sub
view". If an output contradicts an ADR, say so explicitly instead of overriding it.
