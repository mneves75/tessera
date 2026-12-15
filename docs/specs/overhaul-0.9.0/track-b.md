# Track B — historical bugs as property tests, and residual 27

Branch `overhaul/track-b`, from `c6d46704` (v0.8.0).

## 1. Residual 27: one link resolver

### What changed and why

The preview (`load_vault_image` in `crates/agentnotes/src/preview/parse.rs`, through
`clean_image_src`, `percent_decode` and `is_remote_or_uri`) and the snapshot's exclusion marking
(`local_path` and `resolve` in `crates/run_workspace/src/snapshot.rs`) were two resolvers. They
parted on:

| Input | Preview (v0.8.0) | Snapshot (v0.8.0) |
|---|---|---|
| colon before the first slash that is not a URL scheme (`é:x.png`, `1:x.png`) | opened `<folder>/é:x.png` | ignored the link (treated as a URL) |
| a scheme-like prefix (`a:b.png`) | opened `<folder>/a:b.png` | ignored the link |
| NFD spelling (`o%CC%82nibus.png`, or literal NFD) | opened the NFD name | marked the NFC name |
| `%3A`/`%2F` encodings of a scheme (`http%3A//h/a.png`) | refused after decoding (`://`) | marked `<folder>/http:/h/a.png` |
| `://` later in the path (`x/../http://y`) | refused | marked `<folder>/http:/y` |
| spaces kept inside `<…>` | trimmed | kept |

Now `run_workspace::resolve_link(folder, destination)` (new module
`crates/run_workspace/src/link.rs`, re-exported) is the only resolver.
`snapshot::link_targets_in_folder` (now `pub`, re-exported, the snapshot's real call site) calls it
for every Markdown link and image; the preview's new helper `vault_image_candidate` computes the
note folder relative to the canonical vault and calls it, and `load_vault_image` keeps only its
opening policy (no hidden component, no symlink, a regular file, format and size limits).
`clean_image_src`, `percent_decode`, `hex_val` and `is_remote_or_uri` are gone from the preview.
The resolver lives in `run_workspace` because `agentnotes` already depends on it and
`run_workspace` has no Zed/GPUI dependency; `notes_core` is not a dependency of `run_workspace`.

### Behavior chosen where they disagreed (stricter = the snapshot never marks fewer)

- A destination is a URL only when it starts with `//` or with an RFC 3986 scheme
  (`ALPHA *(ALPHA / DIGIT / "+" / "-" / ".") ":"`), checked on the raw (undecoded) text. Every
  such prefix has a colon before its first slash, so every destination v0.8.0's snapshot resolved
  still resolves, to the same path: the new snapshot's marked set is a superset of v0.8.0's.
  A colon after a non-scheme prefix (`é:x.png`, `1:x.png`) is now a file name in both; a
  scheme-like one (`a:b.png`) is a URL in both (the preview stops opening it; the snapshot never
  marked it).
- Percent decoding and NFC as v0.8.0's snapshot did (the preview gains NFC; on macOS APFS already
  opened NFD and NFC spellings as one file, so the visible change is on Linux).
- No trim: the preview opens the name pulldown-cmark gives, spaces inside `<…>` included, as the
  snapshot did.
- `/`- or `\`-led after decoding, an empty path, a bare anchor, and a path that climbs out of the
  vault or names its root resolve to nothing, as before in both.
- A note folder that is not UTF-8 makes the preview open nothing (it opened before); the
  snapshot cannot name such a folder either.

### Strongest rejected alternative

Treat every non-`//` destination as local (no scheme rule at all). It marks the most, but makes
the preview try to open `https:/host/...` and `mailto:` paths from disk and changes the existing
`link_targets` contract for URLs, for no attachment a user could have: a file named `a:b.png` is
not something Finder or the importer creates. The scheme rule already marks a superset of v0.8.0.

### Left out on purpose

Clicking a Markdown *link* (not an image) in the preview goes through `open_vault_target` →
`resolve_wikilink_path`, which resolves from the vault root and by note index, with no percent
decoding. That opens a file in the editor rather than showing it in the preview, and it is the
wikilink resolver too; changing it changes note navigation. Open question below.

## 2. Historical bug classes as properties

Mined from `git log --format='%h %s' v0.7.0..HEAD --grep='^fix'` (14 commits),
`docs/specs/audit-0.7.1/spec.md`, and `docs/formal/bug-ledger.csv` (which stopped before the
post-v0.7.0 fixes). Classes already covered and skipped: HTML import tokenization (`0d1be980`'s
`"1 < 2 "` is in `html_fragment_strategy`, `html_to_markdown_escapes_dollars_and_keeps_unmatched_angles`
asserts no script leak), and the `scope`/exclusion basics (`snapshot_respects_scope_exclusions_trash_symlinks_and_attachments`).

Each property follows the existing suites: `proptest!` with a fixed case count and
`failure_persistence: None` (no regression files are written, as in `run_workspace` and
`notes_core`). Complexity is `cccc --no-cache --min 0` at this branch unless noted.

| # | Property | File | Guards (cog) | Covers |
|---|---|---|---|---|
| 1 | `the_preview_opens_the_image_the_snapshot_marks` (512 cases) | `crates/agentnotes/src/preview/parse.rs` (tests module; `agentnotes` is a bin crate) | `load_vault_image` (13 at v0.8.0, 8 now), `run_workspace::resolve_link` (6) | residual 27 |
| 2 | `markdown_context_spans_the_whole_note_however_far_apart` (6 cases, ~4.5 MiB notes) | `crates/run_workspace/tests/properties.rs` | `scan_one_included` (16), `analyze_attachments` (41) | `a5052380`, `87cb9a2f`, `85facc9b` |
| 3 | `a_trashed_note_keeps_its_origin_only_through_its_own_inode` (32 cases) | same | `trashed_note_folders` (9), `analyze_attachments` (41) | `a5052380` (N02), `87cb9a2f` |
| 4 | `ancestor_checks_climb_search_only_folders_and_refuse_shared_ones` (48 cases) | same | `safe_save::Folder::verify_unshared_parent` (3; its `check_dir` 6), `run_workspace::dir::check_unshared_fd` (8) | `f7b3058b`, `87cb9a2f`, `21990872`, `85facc9b` (Linux part not run on macOS) |

Property 1 feeds `![](<destination>)` to each side's own Markdown parser (`parse_markdown` with the
preview's options; `link_targets_in_folder` with `Options::empty()`) and asserts the set of files
the preview would open equals the set the snapshot marks, for destinations built from colons
before and after the first slash, `scheme:` forms, percent escapes (invalid UTF-8 and malformed
ones included), NFC and NFD spellings, `./`, `../`, query and fragment, up to 400 segments, and
free text.

Properties 2 and 3 link through a percent escape (`i/long%65.png`, `i/%61.png`). Found while
recording the negative controls: with a plain name the snapshot's prose match (`references`, a
file-name needle) marks the attachment on its own, so the windowed and the asymmetric-folding
code passed. The escape keeps the name out of the prose match, so only link resolution can mark
it. Property 3's kind 5 uses a twin (`Notai.md` against `Notaı.md`): Rust's full case folding
holds dotless `ı` equal to `i`, and APFS keeps them apart (probed on this Mac: `ſ`/`s`, `ﬁ`/`fi`,
`ς`/`σ`, `ß`/`SS` all alias on APFS, `ı`/`i` does not), which is the only way to see the inode
binding on a case-insensitive volume.

### Negative controls (pre-fix code reinstated locally, test run, file restored)

| Property | Reinstated | Result |
|---|---|---|
| 1 | v0.8.0 preview resolution (`clean_image_src` + `percent_decode` + `is_remote_or_uri` + `normalize_lexical`) in `vault_image_candidate`, v0.8.0 colon rule (`before_slash.contains(':')`) in `resolve_link` | FAILED: `depth = 0, destination = "o\u{302}nibus.png"`: preview `{…/o\u{302}nibus.png}`, snapshot `{…/ônibus.png}` |
| 1b | same plus NFC in the old preview, to expose the colon case | FAILED: `destination = ":"`: preview `{…/:}`, snapshot `{}` |
| 2 | `snapshot.rs` from `87cb9a2f` (excluded notes in 1 MiB windows) | FAILED: "reference split from its use", `lead_kib = 3200, gap_kib = 1100, definition_first = false` |
| 2 | `snapshot.rs` from `a5052380` (included notes in windows too) | FAILED: "a fenced link carried a file" (before the escape fix), then "reference split from its use" (after) |
| 3 | `snapshot.rs` from `a5052380` (one origin, no root union) | FAILED: "root reading of the trashed link", `stem = "Nota", kind = 0` |
| 3 | HEAD without `dir_file_node(..) == Some(note.node)` | FAILED: `kind = 5`, origin `Notai.md` borrowed from `Notaı.md` |
| 3 | HEAD with `eq_folded(k, rel)` (the asymmetric fold before `87cb9a2f`) | FAILED: `kind = 1`, `Nota.md` recorded as `NOTA.MD` |
| 4 | `O_RDONLY \| O_DIRECTORY` for `safe_save` `O_ANCESTOR` (macOS) and `run_workspace` `ANCESTOR_OPEN_FLAGS` (macOS) | FAILED: `modes = [0o311]`: `WriteFailed { reason: "Permission denied" }` |

For the snapshot.rs swaps, `link_targets_in_folder` was dropped from `lib.rs`'s re-export for the
run (the old file has no such `pub fn`); only `run_workspace --test properties` was built.

### Ledger

`docs/formal/bug-ledger.csv` stopped at `d76453fc`. `tools/bug_ledger.py` gained `PROPERTY`
entries for `85facc9b`, `87cb9a2f`, `a5052380`, `f7b3058b` and `21990872`, and the 10 fix
commits after `d76453fc` were classified by the tool itself (`--history` a bare single-branch
clone of this branch, output in the scratchpad) and their rows copied to the top of the CSV,
unchanged: five `property-test`, `0d1be980`/`52b18424`/`64794572` `regression-test`,
`b2926917`/`4ba57b80` `unmeasured` (the tool's own verdict). The tool's row for `d76453fc`
matched the existing one byte for byte. The tool has no check mode.

## 3. Commands run (all from the worktree, pinned toolchain, `KACHE_DISABLED=1`,
`CARGO_TARGET_DIR=$HOME/Library/Developer/Tessera/wt-b`, machine load 76–120)

- `rustup run 1.98.1 cargo test --locked -p agentnotes -p run_workspace`: ok, agentnotes 123
  passed; run_workspace 82 unit + 10 properties passed.
- `rustup run 1.98.1 cargo fmt --all --check`: ok.
- `rustup run 1.98.1 cargo clippy --locked -p run_workspace -p agentnotes --all-targets -- -D warnings`: ok.
- Negative controls: `cargo test --locked -p agentnotes --bin agentnotes the_preview_opens_the_image_the_snapshot_marks`
  and `cargo test --locked -p run_workspace --test properties <name>`, results above.
- `python3 -I tools/bug_ledger.py --history <bare clone> --out <scratch>/ledger.csv`: 730 rows.
- `safe_save` was not changed and its own suite was not run (property 4 calls it).

## 4. Files outside the owned set

- `crates/agentnotes/Cargo.toml`: `proptest` dev-dependency (already in `Cargo.lock` at
  `=1.12.0` as a workspace dependency; property 1 needs it).
- `Cargo.lock`: one line, `proptest` in `agentnotes`'s dependency list.
- `crates/agentnotes/src/preview/parse.rs`: `load_vault_image`'s path resolution only (the
  decoding below it, Track R's, is untouched), plus the property in its tests module.
- `crates/run_workspace/src/lib.rs`: `mod link`, `pub use link::resolve_link`, and
  `link_targets_in_folder` in the `snapshot` re-export.

## 5. Proposed text

`docs/SECURITY.md`, Known residuals, item 27:

> 27. **Preview and snapshot resolve some links differently:** fixed in 0.9.0: the Agents Notes
> preview and the snapshot's exclusion marking resolve every local link and image with one
> function, `run_workspace::resolve_link` (percent escapes decoded, bytes that are not UTF-8 as
> U+FFFD, NFC, `#`/`?` dropped, `.`/`..` applied); a destination is a URL only when it starts
> with `//` or an RFC 3986 scheme, so a colon after any other prefix is part of a file name in
> both. A property test holds the two equal for every generated link, and the snapshot marks a
> superset of what 0.8.0 marked. Clicking a Markdown link (not an image) still opens through the
> wikilink resolver, from the vault root; see residual 41 if accepted.

If the open question below is accepted as a residual rather than fixed, new item 41:

> 41. **A clicked Markdown link opens from the vault root:** the preview opens a non-URL link
> through the wikilink resolver (from the vault root, by note index, without percent decoding),
> while the snapshot marks the file the link names from the note's folder. A click can show a
> file a run carries though only an excluded note links it; the run itself still leaves out the
> file the link names.

`CHANGELOG.md` (0.9.0, Security): "Agents Notes' preview and the vault snapshot resolve local
links with one resolver, so an image an excluded note shows is always the one a run leaves out
(residual 27)." (Tests): "Property tests for preview/snapshot link agreement, whole-document
Markdown context, Trash origin bound to its inode, and search-only ancestor walks."

## 6. Open questions

1. Markdown link clicks (`open_vault_target` → `resolve_wikilink_path`) resolve from the vault
   root, by note index and with no percent decoding. Route non-wikilink local links through
   `resolve_link` from the note's folder (behavior change for note navigation), or record it as
   residual 41 above?
2. Property 4's Linux half (`O_PATH`, `85facc9b`) runs only on Linux; nothing here ran it.
3. Property 1 builds the whole `agentnotes` test binary (GPUI); a cheaper home would need the
   preview's resolution moved out of the bin crate, which is more churn than this track owns.
