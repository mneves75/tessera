//! The vault model of Agents Notes (KTD11 in docs/specs/agentnotes/plan.md): scan, index, search,
//! wikilinks, pins and the secret scanner, with no Zed or GPUI dependency.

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

pub use index::{Index, Refresh};
pub use meta::{MetaError, PathList};
pub use search::fold;
pub use secrets::{SecretFinding, SecretKind, scan_secrets};
pub use vault::{
    MAX_NAME_BYTES, NOTE_READ_LIMIT, Note, SkipReason, Skipped, Vault, VaultError, check_name,
};
pub use wikilinks::{WikiLink, parse_wikilinks, rewrite_links};
pub use versions::{DEFAULT_CAP, INTERVAL, Version, VersionError, Versions};
