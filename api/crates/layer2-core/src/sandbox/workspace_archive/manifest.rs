use std::io::{self, Write};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::{
    ArchiveEntryKind, ArchiveExclusion, ArchiveInventory, ArchivePolicyError,
    AuthorizedArchiveRoots, SelectedArchiveEntry, WORKSPACE_ARCHIVE_LIMITS,
};

pub const WORKSPACE_ARCHIVE_PROFILE: &str = "workspace-files-v1";

/// A verified payload description. Archive data and internal source identities
/// cannot be serialized through this projection.
#[derive(PartialEq, Eq, Serialize)]
pub struct ManifestEntry {
    path: String,
    kind: &'static str,
    size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

impl ManifestEntry {
    pub fn verify_file(
        entry: &SelectedArchiveEntry,
        content: &[u8],
        receipt_sha256: &str,
    ) -> Result<Self, ArchivePolicyError> {
        if entry.kind() != ArchiveEntryKind::File || content.len() as u64 != entry.size_bytes() {
            return Err(ArchivePolicyError::Changed);
        }
        let sha256 = digest(content);
        if sha256 != receipt_sha256 {
            return Err(ArchivePolicyError::Changed);
        }
        Ok(Self {
            path: entry.path().into(),
            kind: "file",
            size_bytes: entry.size_bytes(),
            sha256: Some(sha256),
        })
    }

    pub fn directory(entry: &SelectedArchiveEntry) -> Result<Self, ArchivePolicyError> {
        if entry.kind() != ArchiveEntryKind::Directory {
            return Err(ArchivePolicyError::Changed);
        }
        Ok(Self {
            path: entry.path().into(),
            kind: "directory",
            size_bytes: 0,
            sha256: None,
        })
    }
}

#[derive(Serialize)]
struct Workspace<'a> {
    id: &'a str,
    name: &'a str,
}

#[derive(Serialize)]
struct Root<'a> {
    kind: &'static str,
    archive_prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_id: Option<&'a str>,
}

#[derive(Serialize)]
struct Coverage {
    files: &'static str,
    documents: &'static str,
    conversations: &'static str,
    home: &'static str,
    atomic_snapshot: bool,
}

#[derive(Serialize)]
struct Captured {
    started_at: jiff::Timestamp,
    finished_at: jiff::Timestamp,
}

#[derive(Serialize)]
struct Totals {
    files: usize,
    directories: usize,
    size_bytes: u64,
}

#[derive(Serialize)]
struct Exclusion {
    category: ArchiveExclusion,
    reason: &'static str,
    count: Option<usize>,
}

#[derive(Serialize)]
pub struct ArchiveManifest<'a> {
    schema_version: u8,
    format: &'static str,
    profile: &'static str,
    policy_version: u8,
    export_id: String,
    workspace: Workspace<'a>,
    captured: Captured,
    consistency: &'static str,
    coverage: Coverage,
    roots: Vec<Root<'a>>,
    files: Vec<ManifestEntry>,
    totals: Totals,
    exclusions: Vec<Exclusion>,
}

pub struct EncodedArchiveManifest {
    pub json: Vec<u8>,
    pub sha256: String,
}

impl<'a> ArchiveManifest<'a> {
    /// Build the public manifest once the captured inventory and payloads have
    /// passed the second source check.
    pub(super) fn verified_copy(
        selection: &'a AuthorizedArchiveRoots,
        inventory: &ArchiveInventory,
        started_at: jiff::Timestamp,
        finished_at: jiff::Timestamp,
        mut files: Vec<ManifestEntry>,
    ) -> Result<Self, ArchivePolicyError> {
        if started_at > finished_at {
            return Err(ArchivePolicyError::Changed);
        }
        files.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        let file_count = files.iter().filter(|entry| entry.kind == "file").count();
        let totals = Totals {
            files: file_count,
            directories: files.len() - file_count,
            size_bytes: files.iter().map(|entry| entry.size_bytes).sum(),
        };
        let roots = selection
            .roots()
            .iter()
            .map(|root| Root {
                kind: if root.worktree_id().is_some() {
                    "worktree"
                } else {
                    "workspace"
                },
                archive_prefix: root.archive_prefix(),
                worktree_id: root.worktree_id().map(|id| id.as_str()),
            })
            .collect();
        let exclusions = [
            (ArchiveExclusion::GitMetadata, "outside_profile"),
            (ArchiveExclusion::CredentialsAndControl, "protected"),
            (ArchiveExclusion::SymlinksAndSpecialFiles, "outside_profile"),
        ]
        .into_iter()
        .map(|(category, reason)| Exclusion {
            category,
            reason,
            count: inventory.visible_exclusion_count(category),
        })
        .collect();

        Ok(Self {
            schema_version: 1,
            format: "cma.workspace-files",
            profile: WORKSPACE_ARCHIVE_PROFILE,
            policy_version: 1,
            export_id: format!("export_{}", uuid::Uuid::new_v4().simple()),
            workspace: Workspace {
                id: selection.workspace_id().as_str(),
                name: selection.workspace_name(),
            },
            captured: Captured {
                started_at,
                finished_at,
            },
            consistency: "verified_copy",
            coverage: Coverage {
                files: "complete_for_captured_inventory",
                documents: "separate_saved_revision_export",
                conversations: "separate_retained_conversation_export",
                home: "selected_workspace_roots_only",
                atomic_snapshot: false,
            },
            roots,
            files,
            totals,
            exclusions,
        })
    }

    pub fn export_id(&self) -> &str {
        &self.export_id
    }

    pub fn encode(&self) -> Result<EncodedArchiveManifest, ArchivePolicyError> {
        let mut writer = BoundedManifest::default();
        serde_json::to_writer(&mut writer, self).map_err(|_| {
            if writer.exceeded {
                ArchivePolicyError::Limit("manifest_bytes")
            } else {
                ArchivePolicyError::Manifest
            }
        })?;
        writer
            .write_all(b"\n")
            .map_err(|_| ArchivePolicyError::Limit("manifest_bytes"))?;
        Ok(EncodedArchiveManifest {
            sha256: digest(&writer.bytes),
            json: writer.bytes,
        })
    }
}

#[derive(Default)]
struct BoundedManifest {
    bytes: Vec<u8>,
    exceeded: bool,
}

impl Write for BoundedManifest {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() > WORKSPACE_ARCHIVE_LIMITS.manifest_bytes - self.bytes.len() {
            self.exceeded = true;
            return Err(io::Error::other("archive manifest exceeds its byte limit"));
        }
        self.bytes.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
