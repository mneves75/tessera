#ifndef AGENTNOTES_IOS_CORE_H
#define AGENTNOTES_IOS_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Opaque `safe_save::FileBinding` captured on read or save so concurrent disk modifications
/// cannot be silently overwritten.
typedef struct AgentNotesBoundFile AgentNotesBoundFile;

/// Frees any UTF-8 JSON string returned by `agentnotes_ios_*_json`.
void agentnotes_ios_string_free(char *ptr);

/// Frees an opaque `AgentNotesBoundFile` returned by `agentnotes_ios_read_note_json` or
/// `agentnotes_ios_save_note_json`.
void agentnotes_ios_binding_free(AgentNotesBoundFile *binding);

/// Scans a vault at `vault_root` using `notes_core::Vault`, builds `notes_core::Index`,
/// filters by `query` (accent-insensitive) and optional `folder`, and returns JSON:
/// `{ "ok": true, "notes": [...], "folders": [...], "skipped": [...] }`.
char *agentnotes_ios_scan_vault_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *query,
    size_t query_len,
    const uint8_t *folder,
    size_t folder_len
);

/// Reads a single note at vault-relative `rel_path` via `safe_save::read_bound_at_most`,
/// computing wikilinks, backlinks, secret findings (kinds + lines only, never secret text),
/// headings outline, and statistics.
char *agentnotes_ios_read_note_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len,
    AgentNotesBoundFile **out_binding
);

/// Atomically writes `text` to vault-relative `rel_path` via `safe_save`, verifying `*binding_inout`
/// if present and optionally recording a history snapshot into `versions_root` (`versions_root_len == 0`
/// skips versioning). Returns updated secrets, wikilinks, headings, and stats.
char *agentnotes_ios_save_note_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *versions_root,
    size_t versions_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len,
    AgentNotesBoundFile **binding_inout,
    const uint8_t *text,
    size_t text_len
);

/// Creates a new Markdown note inside optional `folder` using `safe_save`, disambiguating
/// filename collisions cleanly. Returns `{ "ok": true, "path": ..., "title": ... }`.
char *agentnotes_ios_create_note_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *folder,
    size_t folder_len,
    const uint8_t *title,
    size_t title_len,
    const uint8_t *initial_text,
    size_t initial_text_len
);

/// Creates a new subfolder inside the vault, validating every segment with `notes_core::check_name`.
char *agentnotes_ios_create_folder_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_folder,
    size_t rel_folder_len
);

/// Renames a note to `new_title` inside the same folder under `VaultLock` (`NoteMove`),
/// keeping pins and agent exclusions intact and optionally rewriting `[[wikilinks]]` across the vault.
char *agentnotes_ios_rename_note_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *old_rel_path,
    size_t old_len,
    const uint8_t *new_title,
    size_t new_title_len,
    bool rewrite_wikilinks
);

/// Moves a note to `<vault_root>/Trash/` without hard-deleting, clearing any pin entry.
char *agentnotes_ios_trash_note_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len
);

/// Pins or unpins `rel_path` in `.agentnotes/pins.json` via `safe_save`.
char *agentnotes_ios_toggle_pin_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len,
    bool pinned
);

/// Marks or unmarks `rel_path` in `.agentnotes/agent-exclude.json` via `safe_save`.
char *agentnotes_ios_toggle_exclude_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len,
    bool excluded
);

/// Lists saved versions for `rel_path` inside `versions_root`, newest first.
char *agentnotes_ios_list_versions_json(
    const uint8_t *versions_root,
    size_t versions_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len
);

/// Reads the UTF-8 contents of a saved version previously returned by `agentnotes_ios_list_versions_json`.
char *agentnotes_ios_read_version_json(
    const uint8_t *versions_root,
    size_t versions_root_len,
    const uint8_t *version_path,
    size_t version_path_len
);

/// Live in-memory inspection (wikilinks resolved against `vault_root`, secrets, headings, stats)
/// for typing feedback without disk mutation.
char *agentnotes_ios_inspect_text_json(
    const uint8_t *vault_root,
    size_t vault_root_len,
    const uint8_t *rel_path,
    size_t rel_path_len,
    const uint8_t *text,
    size_t text_len
);

/// Seeds localized pt-BR welcome notes into an empty vault so first launch is immediately useful.
/// No-op when the vault already contains any notes.
char *agentnotes_ios_seed_welcome_vault_json(
    const uint8_t *vault_root,
    size_t vault_root_len
);

#ifdef __cplusplus
}
#endif

#endif /* AGENTNOTES_IOS_CORE_H */
