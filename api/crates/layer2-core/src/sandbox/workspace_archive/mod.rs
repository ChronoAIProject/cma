//! Owner-authorized Workspace archive sources.
mod manifest;
mod policy;
mod prepare;
mod source;

use manifest::{ArchiveManifest, ManifestEntry};
pub use manifest::{EncodedArchiveManifest, WORKSPACE_ARCHIVE_PROFILE};
pub use policy::{ArchiveEntryKind, ArchiveLimits, ArchivePolicyError, WORKSPACE_ARCHIVE_LIMITS};
use policy::{ArchiveExclusion, ArchiveInventory, InventoryEntry, SelectedArchiveEntry};
pub use prepare::{
    prepare_archive, ArchiveAssembler, ArchiveDirectory, ArchiveFile, ArchivePrepareError,
    ArchiveSourceEntry, PreparedArchive, WorkspaceArchiveReadScope,
};
pub use source::{
    ArchiveRoot, ArchiveSourceError, ArchiveSourceSnapshot, AuthorizedArchiveRoots,
    WorkspaceArchiveReadStore, WorkspaceArchiveSources, MAX_ARCHIVE_WORKTREES,
};
