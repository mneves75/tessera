# Issue tracker: local Markdown

Specs and tickets for this repository are tracked files under `docs/specs/` (not `.scratch/`,
which is git-ignored here and holds the upstream reference clones). GitHub issues are not used.

## Conventions

- One feature per directory: `docs/specs/<feature-slug>/`.
- The spec is `docs/specs/<feature-slug>/spec.md`. Normative behavior stays in `docs/spec/`; a
  feature spec points at the chapters it changes.
- Tickets are one file each at `docs/specs/<feature-slug>/issues/<NN>-<slug>.md`, numbered from
  `01`, never one combined file.
- Each ticket has `Status:` (`open`, `claimed`, `resolved`), `Type:` and `Owner:` lines near the
  top. Conversation appends under a `## Comments` heading.
- The finishing commit of a feature deletes its ticket files and keeps the spec.

## When a skill says "publish to the issue tracker"

Create the file under `docs/specs/<feature-slug>/` (creating the directory if needed).

## When a skill says "fetch the relevant ticket"

Read the file at the referenced path.

## Wayfinding operations

- **Map**: `docs/specs/<effort>/map.md`.
- **Child ticket**: `docs/specs/<effort>/issues/NN-<slug>.md`, with `Type:` and `Status:` lines.
- **Blocking**: a `Blocked by: NN, NN` line; a ticket is unblocked when every listed file is
  `resolved`.
- **Claim**: set `Status: claimed` before any work. **Resolve**: append `## Answer`, set
  `Status: resolved`, and add a pointer to the map's Decisions-so-far.
