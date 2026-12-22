//! The vault model of Agents Notes (KTD11 in docs/specs/agentnotes/plan.md): scan, index, search,
//! wikilinks, pins and the secret scanner, with no Zed or GPUI dependency.

pub mod import;
mod index;
mod meta;
mod pins;
mod search;
mod secrets;
mod vault;
mod versions;
mod wikilinks;

#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
#[cfg(test)]
mod tests;

pub use import::{
    ConvertedNote, ExtractedImage, ImportError, ImportMapEntry, ImportOptions, ImportReport,
    RawAppleNote, SkipCounts, fetch_apple_notes, html_to_markdown, import_apple_notes,
    import_notes,
};
pub use index::{Index, Refresh};
#[cfg(any(test, feature = "test-support"))]
pub use meta::on_vault_lock_wait;
pub use meta::{Coverage, MetaError, NoteMove, PathList, VaultLock};
pub use search::fold;
pub use secrets::{SecretFinding, SecretKind, scan_secrets};
pub use vault::{
    MAX_NAME_BYTES, NOTE_READ_LIMIT, Note, SkipReason, Skipped, Vault, VaultError, check_name,
    is_asset_folder, is_trash_folder,
};
pub use versions::{DEFAULT_CAP, INTERVAL, Version, VersionError, Versions};
pub use wikilinks::{WikiLink, parse_wikilinks, rewrite_links};
