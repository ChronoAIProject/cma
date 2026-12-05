use std::collections::BTreeMap;

use serde::Serialize;
use unicase::UniCase;
use unicode_normalization::UnicodeNormalization as _;

use super::{ArchiveRoot, MAX_ARCHIVE_WORKTREES};

#[derive(Clone, Copy, Serialize)]
pub struct ArchiveLimits {
    pub file_bytes: u64,
    pub source_bytes: u64,
    pub zip_bytes: u64,
    pub entries: usize,
    pub worktrees: usize,
    pub depth: usize,
    pub path_bytes: usize,
    pub component_bytes: usize,
    pub manifest_bytes: usize,
    pub preparation_seconds: u64,
    pub delivery_seconds: u64,
    pub request_bytes: usize,
}

pub const WORKSPACE_ARCHIVE_LIMITS: ArchiveLimits = ArchiveLimits {
    file_bytes: 32 * 1024 * 1024,
    source_bytes: 48 * 1024 * 1024,
    zip_bytes: 64 * 1024 * 1024,
    entries: 10_000,
    worktrees: MAX_ARCHIVE_WORKTREES,
    depth: 64,
    path_bytes: 1024,
    component_bytes: 255,
    manifest_bytes: 8 * 1024 * 1024,
    preparation_seconds: 60,
    delivery_seconds: 120,
    request_bytes: 1024,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveEntryKind {
    File,
    Directory,
    Symlink,
    Special,
}

/// Data observed in one bounded source listing. All paths are relative to the
/// selected root and every entry must be a direct child of the directory read.
pub struct InventoryEntry<'a> {
    pub path: &'a str,
    pub kind: ArchiveEntryKind,
    pub size_bytes: u64,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveExclusion {
    GitMetadata,
    CredentialsAndControl,
    SymlinksAndSpecialFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArchivePolicyError {
    #[error("source returned an unsafe archive path")]
    UnsafePath,
    #[error("source returned colliding archive paths")]
    Collision,
    #[error("archive limit exceeded for {0}")]
    Limit(&'static str),
    #[error("source file identity or contents changed")]
    Changed,
    #[error("archive manifest is unavailable")]
    Manifest,
}

/// A path checked against the selected root and archive policy. This can only
/// be constructed by the bounded inventory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedArchiveEntry {
    path: String,
    kind: ArchiveEntryKind,
    size_bytes: u64,
}

impl SelectedArchiveEntry {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn kind(&self) -> ArchiveEntryKind {
        self.kind
    }

    pub fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

#[derive(Default, PartialEq, Eq)]
pub struct ArchiveInventory {
    observed: usize,
    source_bytes: u64,
    entries: BTreeMap<String, SelectedArchiveEntry>,
    git_metadata: usize,
    symlinks_and_special_files: usize,
}

impl ArchiveInventory {
    pub(super) fn remaining_entries(&self) -> usize {
        WORKSPACE_ARCHIVE_LIMITS.entries - self.observed
    }

    pub(super) fn empty_root(
        &mut self,
        root: &ArchiveRoot,
    ) -> Result<SelectedArchiveEntry, ArchivePolicyError> {
        let path = root.archive_prefix().trim_end_matches('/').to_owned();
        self.admit_entry(path, ArchiveEntryKind::Directory, 0)
    }

    pub fn observe(
        &mut self,
        root: &ArchiveRoot,
        directory: &str,
        entry: InventoryEntry<'_>,
    ) -> Result<Option<SelectedArchiveEntry>, ArchivePolicyError> {
        let limits = WORKSPACE_ARCHIVE_LIMITS;
        if self.remaining_entries() == 0 {
            return Err(ArchivePolicyError::Limit("entries"));
        }
        self.observed += 1;
        let parent = entry.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        if parent != directory || !entry.path.split('/').all(portable_component) {
            return Err(ArchivePolicyError::UnsafePath);
        }
        if entry.path.split('/').count() > limits.depth {
            return Err(ArchivePolicyError::Limit("depth"));
        }
        let path = format!("{}{}", root.archive_prefix(), entry.path);
        if path.len() > limits.path_bytes {
            return Err(ArchivePolicyError::Limit("path_bytes"));
        }
        let folded = fold_path(entry.path);
        // Count the container in the traversal budget without exposing its
        // presence or walking any unregistered Worktree.
        if folded.split('/').any(|component| component == ".worktrees") {
            return Ok(None);
        }
        match exclusion(&folded, entry.kind) {
            Some(ArchiveExclusion::GitMetadata) => {
                self.git_metadata += 1;
                return Ok(None);
            }
            Some(ArchiveExclusion::SymlinksAndSpecialFiles) => {
                self.symlinks_and_special_files += 1;
                return Ok(None);
            }
            Some(ArchiveExclusion::CredentialsAndControl) => return Ok(None),
            None => {}
        }
        self.admit_entry(path, entry.kind, entry.size_bytes)
            .map(Some)
    }

    fn admit_entry(
        &mut self,
        path: String,
        kind: ArchiveEntryKind,
        size: u64,
    ) -> Result<SelectedArchiveEntry, ArchivePolicyError> {
        let collision_key = fold_path(&path);
        if self.entries.contains_key(&collision_key) {
            return Err(ArchivePolicyError::Collision);
        }
        let size_bytes = match kind {
            ArchiveEntryKind::File => self.admit_file(size)?,
            ArchiveEntryKind::Directory => 0,
            ArchiveEntryKind::Symlink | ArchiveEntryKind::Special => unreachable!("excluded above"),
        };
        let selected = SelectedArchiveEntry {
            path,
            kind,
            size_bytes,
        };
        self.entries.insert(collision_key, selected.clone());
        Ok(selected)
    }

    fn admit_file(&mut self, size_bytes: u64) -> Result<u64, ArchivePolicyError> {
        let limits = WORKSPACE_ARCHIVE_LIMITS;
        if size_bytes > limits.file_bytes {
            return Err(ArchivePolicyError::Limit("file_bytes"));
        }
        self.source_bytes += size_bytes;
        if self.source_bytes > limits.source_bytes {
            return Err(ArchivePolicyError::Limit("source_bytes"));
        }
        Ok(size_bytes)
    }

    pub(super) fn visible_exclusion_count(&self, category: ArchiveExclusion) -> Option<usize> {
        match category {
            ArchiveExclusion::GitMetadata => Some(self.git_metadata),
            ArchiveExclusion::SymlinksAndSpecialFiles => Some(self.symlinks_and_special_files),
            ArchiveExclusion::CredentialsAndControl => None,
        }
    }
}

fn fold_path(path: &str) -> String {
    let normalized: String = path.nfkc().collect();
    UniCase::new(normalized).to_folded_case().nfc().collect()
}

pub(super) fn portable_component(name: &str) -> bool {
    let normalized = fold_path(name);
    !name.is_empty()
        && name.len() <= WORKSPACE_ARCHIVE_LIMITS.component_bytes
        && !matches!(normalized.as_str(), "." | "..")
        && !normalized.ends_with(['.', ' '])
        && !normalized.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
        && !reserved_windows_name(&normalized)
}

fn reserved_windows_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|number| matches!(number.as_bytes(), [b'0'..=b'9']))
}

fn exclusion(path: &str, kind: ArchiveEntryKind) -> Option<ArchiveExclusion> {
    if path.split('/').any(|name| name == ".git") {
        Some(ArchiveExclusion::GitMetadata)
    } else if path.split('/').any(protected_component) {
        Some(ArchiveExclusion::CredentialsAndControl)
    } else if matches!(kind, ArchiveEntryKind::Symlink | ArchiveEntryKind::Special) {
        Some(ArchiveExclusion::SymlinksAndSpecialFiles)
    } else {
        None
    }
}

fn protected_component(name: &str) -> bool {
    matches!(
        name,
        ".cma"
            | ".codex"
            | ".ssh"
            | ".gnupg"
            | ".aws"
            | ".kube"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
            | ".git-credentials"
            | ".env"
            | "credentials.json"
            | "service-account.json"
    ) || name.starts_with(".env.")
        || [".key", ".pem", ".p12", ".pfx"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separately_bounds_single_file_and_cumulative_source_bytes() {
        let limits = WORKSPACE_ARCHIVE_LIMITS;
        assert_eq!(
            ArchiveInventory::default().admit_file(limits.file_bytes + 1),
            Err(ArchivePolicyError::Limit("file_bytes"))
        );
        let mut inventory = ArchiveInventory::default();
        assert_eq!(
            inventory.admit_file(limits.file_bytes),
            Ok(limits.file_bytes)
        );
        let remaining = limits.source_bytes - limits.file_bytes;
        assert_eq!(inventory.admit_file(remaining), Ok(remaining));
        assert_eq!(inventory.admit_file(0), Ok(0));
        assert_eq!(
            inventory.admit_file(1),
            Err(ArchivePolicyError::Limit("source_bytes"))
        );
    }

    #[test]
    fn portable_components_reject_aliases_and_count_utf8_bytes() {
        assert_eq!(fold_path("Résumé"), fold_path("RE\u{301}SUME\u{301}"));
        assert_eq!(fold_path("Maße"), fold_path("MASSE"));
        assert!(portable_component(&"界".repeat(85)));
        assert!(!portable_component(&"界".repeat(86)));
        for name in ["a\\b", "a\rb", "a:b", "PRN.txt", "file. ", "．", ""] {
            assert!(!portable_component(name), "{name:?}");
        }
    }
}
