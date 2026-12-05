use std::time::Duration;

use tokio::time::{timeout_at, Instant};

use super::{
    ArchiveEntryKind, ArchiveInventory, ArchiveManifest, ArchivePolicyError, ArchiveRoot,
    ArchiveSourceError, AuthorizedArchiveRoots, EncodedArchiveManifest, InventoryEntry,
    ManifestEntry, SelectedArchiveEntry, WORKSPACE_ARCHIVE_LIMITS,
};

pub struct ArchiveSourceEntry {
    pub path: String,
    pub kind: ArchiveEntryKind,
    pub size_bytes: u64,
}

pub struct ArchiveDirectory {
    pub path: String,
    pub entries: Vec<ArchiveSourceEntry>,
}

pub struct ArchiveFile {
    pub path: String,
    pub content: Vec<u8>,
    pub sha256: String,
}

/// Holds the authorized reader and current session/resource checks for one
/// request. Both observation and file I/O use its original source identity.
#[async_trait::async_trait]
pub trait WorkspaceArchiveReadScope: Send + Sync {
    async fn check_current(&self) -> Result<(), ArchiveSourceError>;
    async fn list(
        &self,
        root: &ArchiveRoot,
        path: &str,
        max_entries: usize,
    ) -> Result<ArchiveDirectory, ArchiveSourceError>;
    async fn read(
        &self,
        root: &ArchiveRoot,
        path: &str,
        max_bytes: u64,
    ) -> Result<ArchiveFile, ArchiveSourceError>;
}

#[derive(Debug, thiserror::Error)]
pub enum ArchivePrepareError {
    #[error(transparent)]
    Source(#[from] ArchiveSourceError),
    #[error(transparent)]
    Policy(#[from] ArchivePolicyError),
    #[error("archive storage is unavailable")]
    Storage,
    #[error("archive preparation exceeded its deadline")]
    Deadline,
}

/// Owns the private artifact throughout preparation. Implementations enforce
/// the ZIP byte limit on physical writes and discard partial output on drop.
#[async_trait::async_trait]
pub trait ArchiveAssembler: Send {
    type Artifact: Send;

    async fn append(
        &mut self,
        path: &str,
        kind: ArchiveEntryKind,
        bytes: &[u8],
    ) -> Result<(), ArchivePrepareError>;
    async fn finish(
        self,
        manifest: EncodedArchiveManifest,
    ) -> Result<Self::Artifact, ArchivePrepareError>;
}

pub struct PreparedArchive<Artifact> {
    pub export_id: String,
    pub artifact: Artifact,
}

struct Payload {
    root: usize,
    relative_path: String,
    entry: SelectedArchiveEntry,
}

pub async fn prepare_archive<A: ArchiveAssembler>(
    selection: &AuthorizedArchiveRoots,
    source: &dyn WorkspaceArchiveReadScope,
    assembler: A,
    authorization_deadline: Instant,
) -> Result<PreparedArchive<A::Artifact>, ArchivePrepareError> {
    let deadline = authorization_deadline
        .min(Instant::now() + Duration::from_secs(WORKSPACE_ARCHIVE_LIMITS.preparation_seconds));
    if deadline <= Instant::now() {
        return Err(ArchivePrepareError::Deadline);
    }
    timeout_at(deadline, prepare(selection, source, assembler))
        .await
        .map_err(|_| ArchivePrepareError::Deadline)?
}

async fn prepare<A: ArchiveAssembler>(
    selection: &AuthorizedArchiveRoots,
    source: &dyn WorkspaceArchiveReadScope,
    mut assembler: A,
) -> Result<PreparedArchive<A::Artifact>, ArchivePrepareError> {
    let started_at = jiff::Timestamp::now();
    let (captured, payload) = inventory(selection, source).await?;
    let mut manifest_entries = Vec::with_capacity(payload.len());
    for payload in &payload {
        let (entry, bytes) = read(selection, source, payload).await?;
        assembler
            .append(payload.entry.path(), payload.entry.kind(), &bytes)
            .await?;
        manifest_entries.push(entry);
    }
    let (observed, observed_payload) =
        inventory(selection, source)
            .await
            .map_err(|error| match error {
                ArchivePrepareError::Policy(_) => ArchiveSourceError::Changed.into(),
                error => error,
            })?;
    if observed != captured {
        return Err(ArchiveSourceError::Changed.into());
    }
    for (payload, expected) in observed_payload.iter().zip(&manifest_entries) {
        let (entry, _) = read(selection, source, payload).await?;
        if &entry != expected {
            return Err(ArchiveSourceError::Changed.into());
        }
    }
    let manifest = ArchiveManifest::verified_copy(
        selection,
        &captured,
        started_at,
        jiff::Timestamp::now(),
        manifest_entries,
    )?;
    let export_id = manifest.export_id().to_owned();
    let artifact = assembler.finish(manifest.encode()?).await?;
    source.check_current().await?;
    Ok(PreparedArchive {
        export_id,
        artifact,
    })
}

async fn inventory(
    selection: &AuthorizedArchiveRoots,
    source: &dyn WorkspaceArchiveReadScope,
) -> Result<(ArchiveInventory, Vec<Payload>), ArchivePrepareError> {
    let mut inventory = ArchiveInventory::default();
    let mut payload = Vec::new();
    for (index, root) in selection.roots().iter().enumerate() {
        let mut pending = vec![String::new()];
        let start = payload.len();
        while let Some(directory) = pending.pop() {
            source.check_current().await?;
            let budget = inventory.remaining_entries();
            let receipt = source.list(root, &directory, budget).await?;
            source.check_current().await?;
            if receipt.path != directory {
                return Err(ArchivePolicyError::UnsafePath.into());
            }
            if receipt.entries.len() > budget {
                return Err(ArchivePolicyError::Limit("entries").into());
            }
            for entry in receipt.entries {
                let selected = inventory.observe(
                    root,
                    &directory,
                    InventoryEntry {
                        path: &entry.path,
                        kind: entry.kind,
                        size_bytes: entry.size_bytes,
                    },
                )?;
                if let Some(selected) = selected {
                    if selected.kind() == ArchiveEntryKind::Directory {
                        pending.push(entry.path.clone());
                    }
                    payload.push(Payload {
                        root: index,
                        relative_path: entry.path,
                        entry: selected,
                    });
                }
            }
        }
        if payload.len() == start {
            payload.push(Payload {
                root: index,
                relative_path: String::new(),
                entry: inventory.empty_root(root)?,
            });
        }
    }
    payload.sort_unstable_by(|left, right| left.entry.path().cmp(right.entry.path()));
    Ok((inventory, payload))
}

async fn read(
    selection: &AuthorizedArchiveRoots,
    source: &dyn WorkspaceArchiveReadScope,
    payload: &Payload,
) -> Result<(ManifestEntry, Vec<u8>), ArchivePrepareError> {
    let entry = &payload.entry;
    if entry.kind() == ArchiveEntryKind::Directory {
        return Ok((ManifestEntry::directory(entry)?, Vec::new()));
    }
    source.check_current().await?;
    let file = source
        .read(
            &selection.roots()[payload.root],
            &payload.relative_path,
            entry.size_bytes().max(1),
        )
        .await?;
    source.check_current().await?;
    if file.path != payload.relative_path {
        return Err(ArchiveSourceError::Changed.into());
    }
    let observed = ManifestEntry::verify_file(entry, &file.content, &file.sha256)?;
    Ok((observed, file.content))
}

#[cfg(test)]
mod tests;
