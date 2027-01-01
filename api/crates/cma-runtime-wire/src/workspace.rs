mod archive;
mod construction;
mod encoding;
#[cfg(verus_keep_ghost)]
include!("workspace_proofs_spec.rs");
use serde::{Deserialize, Serialize};

use sha2::{Digest, Sha256};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::CommandReceipt;

/// How a workspace root is created.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum WorkspaceSource {
    RepositorySnapshot {
        url: String,
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        reference: Option<String>,
    },
    PublicRepositorySnapshot {
        url: String,
        commit: String,
    },
    Clone {
        url: String,
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        reference: Option<String>,
    },
    Init,
}

/// Build the credential-free archive URL for an exact public GitHub commit.
/// Only canonical repository locators and lowercase commit IDs are accepted.
// formal: core — Validate the entire locator and commit in the proved byte rule, then build the fixed URL through the Url library. | workspace::archive::archive_separator
pub fn public_repository_archive_url(repository: &str, commit: &str) -> Option<url::Url> {
    let separator = archive::archive_separator(repository.as_bytes(), commit.as_bytes())?;
    let owner = repository.get(archive::GITHUB_PREFIX.len()..separator)?;
    let name = repository.get(separator + 1..)?;
    let mut url = url::Url::parse("https://codeload.github.com").ok()?;
    url.path_segments_mut()
        .ok()?
        .extend([owner, name, "zip", commit]);
    Some(url)
}

/// Prepare one named directory directly below the sandbox home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
    pub name: String,
    pub source: WorkspaceSource,
    pub clone_depth: u32,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub repository_connection_id: Option<String>,
}

impl WorkspaceRequest {
    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::workspace_fields
    pub fn new(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        source: WorkspaceSource,
    ) -> Self {
        let request = construction::workspace_fields(
            operation_id.into(),
            workspace_id.into(),
            name.into(),
            source,
            None,
        );
        let digest = request.computed_sha256();
        construction::seal_workspace(request, digest)
    }

    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::workspace_fields
    pub fn with_clone_depth(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        source: WorkspaceSource,
        clone_depth: u32,
    ) -> Self {
        let request = construction::workspace_fields(
            operation_id.into(),
            workspace_id.into(),
            name.into(),
            source,
            Some(clone_depth),
        );
        let digest = request.computed_sha256();
        construction::seal_workspace(request, digest)
    }

    // formal: core — Change only the repository connection before recomputing the digest. | workspace::construction::bind_connection
    pub fn with_repository_connection(self, connection_id: Option<String>) -> Self {
        let request = construction::bind_connection(self, connection_id);
        let digest = request.computed_sha256();
        construction::seal_workspace(request, digest)
    }

    // formal: core — Stream the proved prepare frame to sha2, then encode its 32 output bytes. | workspace::encoding::encode_prepare
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        encoding::encode_prepare(self, &mut digest);
        let bytes: [u8; 32] = digest.finalize().into();
        crate::byte_sink::digest_hex(&bytes)
    }

    // formal: core — Compute the current digest through SHA-256 and compare its exact stored text. | workspace::construction::matches_workspace
    pub fn has_valid_sha256(&self) -> bool {
        construction::matches_workspace(self, &self.computed_sha256())
    }
}

/// The canonical workspace facts resolved by the runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
    pub name: String,
    pub path: String,
    pub resolved_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_commit: Option<String>,
}

/// Run workspace-profile setup commands in its main checkout.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceSetupRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
    pub name: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub commands: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "timeout_s"))]
    pub timeout_seconds: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "total_timeout_s"))]
    pub total_timeout_seconds: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "output_limit"))]
    pub output_limit_bytes: u32,
}

impl WorkspaceSetupRequest {
    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::setup_fields
    pub fn new(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        commands: Vec<String>,
    ) -> Self {
        let request = construction::setup_fields(
            operation_id.into(),
            workspace_id.into(),
            name.into(),
            commands,
            construction::SetupLimits::Default,
        );
        let digest = request.computed_sha256();
        construction::seal_setup(request, digest)
    }

    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::setup_fields
    pub fn bounded(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        commands: Vec<String>,
        timeout_seconds: u64,
        output_limit_bytes: u32,
    ) -> Self {
        let request = construction::setup_fields(
            operation_id.into(),
            workspace_id.into(),
            name.into(),
            commands,
            construction::SetupLimits::Bounded(timeout_seconds, output_limit_bytes),
        );
        let digest = request.computed_sha256();
        construction::seal_setup(request, digest)
    }

    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::setup_fields
    pub fn with_timeouts(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        commands: Vec<String>,
        timeout_seconds: u64,
        total_timeout_seconds: u64,
        output_limit_bytes: u32,
    ) -> Self {
        let request = construction::setup_fields(
            operation_id.into(),
            workspace_id.into(),
            name.into(),
            commands,
            construction::SetupLimits::Configured(
                timeout_seconds,
                total_timeout_seconds,
                output_limit_bytes,
            ),
        );
        let digest = request.computed_sha256();
        construction::seal_setup(request, digest)
    }

    // formal: core — Stream the proved setup frame to sha2, then encode its 32 output bytes. | workspace::encoding::encode_setup
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        encoding::encode_setup(self, &mut digest);
        let bytes: [u8; 32] = digest.finalize().into();
        crate::byte_sink::digest_hex(&bytes)
    }

    // formal: core — Compute the current digest through SHA-256 and compare its exact stored text. | workspace::construction::matches_setup
    pub fn has_valid_sha256(&self) -> bool {
        construction::matches_setup(self, &self.computed_sha256())
    }
}

/// Proof that every setup command completed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SetupReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub commands: Vec<CommandReceipt>,
}

/// Remove one workspace using an aggregate-specific replay identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceRemoveRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
    pub name: String,
}

impl WorkspaceRemoveRequest {
    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::remove_fields
    pub fn new(
        operation_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        let request =
            construction::remove_fields(operation_id.into(), workspace_id.into(), name.into());
        let digest = request.computed_sha256();
        construction::seal_remove(request, digest)
    }

    // formal: core — Stream the proved remove frame to sha2, then encode its 32 output bytes. | workspace::encoding::encode_remove
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        encoding::encode_remove(self, &mut digest);
        let bytes: [u8; 32] = digest.finalize().into();
        crate::byte_sink::digest_hex(&bytes)
    }

    // formal: core — Compute the current digest through SHA-256 and compare its exact stored text. | workspace::construction::matches_remove
    pub fn has_valid_sha256(&self) -> bool {
        construction::matches_remove(self, &self.computed_sha256())
    }
}

/// Correlated proof that workspace removal completed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRemoveReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace_id: String,
}

/// Add one independently writable Git worktree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorktreeRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace: String,
    pub name: String,
    pub base: String,
}

impl WorktreeRequest {
    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::add_worktree_fields
    pub fn new(
        operation_id: impl Into<String>,
        workspace: impl Into<String>,
        name: impl Into<String>,
        base: impl Into<String>,
    ) -> Self {
        let request = construction::add_worktree_fields(
            operation_id.into(),
            workspace.into(),
            name.into(),
            base.into(),
        );
        let digest = request.computed_sha256();
        construction::seal_add_worktree(request, digest)
    }

    // formal: core — Stream the proved add_worktree frame to sha2, then encode its 32 output bytes. | workspace::encoding::encode_add_worktree
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        encoding::encode_add_worktree(self, &mut digest);
        let bytes: [u8; 32] = digest.finalize().into();
        crate::byte_sink::digest_hex(&bytes)
    }

    // formal: core — Compute the current digest through SHA-256 and compare its exact stored text. | workspace::construction::matches_add_worktree
    pub fn has_valid_sha256(&self) -> bool {
        construction::matches_add_worktree(self, &self.computed_sha256())
    }
}

/// Stable reference used to remove a worktree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorktreeRef {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace: String,
    pub name: String,
}

impl WorktreeRef {
    // formal: core — Convert supplied values, construct exact fields and install the SHA-256 of those fields. | workspace::construction::remove_worktree_fields
    pub fn new(
        operation_id: impl Into<String>,
        workspace: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        let request = construction::remove_worktree_fields(
            operation_id.into(),
            workspace.into(),
            name.into(),
        );
        let digest = request.computed_sha256();
        construction::seal_remove_worktree(request, digest)
    }

    // formal: core — Stream the proved remove_worktree frame to sha2, then encode its 32 output bytes. | workspace::encoding::encode_remove_worktree
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        encoding::encode_remove_worktree(self, &mut digest);
        let bytes: [u8; 32] = digest.finalize().into();
        crate::byte_sink::digest_hex(&bytes)
    }

    // formal: core — Compute the current digest through SHA-256 and compare its exact stored text. | workspace::construction::matches_remove_worktree
    pub fn has_valid_sha256(&self) -> bool {
        construction::matches_remove_worktree(self, &self.computed_sha256())
    }
}

/// Paths and branch resolved by the runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace: String,
    pub name: String,
    pub path: String,
    pub branch: String,
    pub base_commit: String,
}

/// Correlated proof that one worktree and its private branch were removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeRemoveReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub workspace: String,
    pub name: String,
}

#[cfg(test)]
#[path = "workspace_digest_tests.rs"]
mod digest_tests;
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceSource { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceSource { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceSetupRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceSetupRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SetupReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SetupReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceRemoveRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceRemoveRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorktreeRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorktreeRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorktreeRef { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorktreeRef { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
