//! Select the exact recorded source and origin for a cold Create Workspace publication.
use layer2_core::profiles::{WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::sandbox::{Sandbox, SandboxOrigin, WorkspaceOrigin, WorkspaceSource};

// formal: blocked — Project legacy profile references and source tags; prove snapshot pin and origin qualification | bootstrap::snapshot_publication_rule
pub fn workspace_origin_and_source(
    parent: &Sandbox,
    profile: &WorkspaceProfileSnapshot,
    source_commit: &Option<String>,
) -> Option<(WorkspaceOrigin, WorkspaceSource)> {
    use super::bootstrap_rules::{self, InitialWorkspaceOrigin};
    let profile_origin = bootstrap_rules::workspace_profile_origin(
        parent
            .profile
            .content
            .workspace_profiles
            .first()
            .map(|reference| (reference.id.as_str(), reference.revision)),
        profile.id.as_str(),
        profile.revision,
    );
    let origin = match profile_origin {
        InitialWorkspaceOrigin::Profile => WorkspaceOrigin::SandboxProfile { index: 0 },
        InitialWorkspaceOrigin::Manual => WorkspaceOrigin::Manual,
        InitialWorkspaceOrigin::Refused => return None,
    };
    let source = match (&profile.content.location, source_commit) {
        (WorkspaceLocation::Directory { .. }, None) => WorkspaceSource::Empty,
        (WorkspaceLocation::GitRepository { url, reference }, None) => {
            WorkspaceSource::GitRepository {
                url: url.clone(),
                reference: reference.clone(),
            }
        }
        (
            WorkspaceLocation::RepositorySnapshot {
                url,
                reference,
                connection_id,
            },
            Some(resolved),
        ) if super::bootstrap_rules::snapshot_publication(
            resolved.as_bytes(),
            reference.as_deref().map(str::as_bytes),
            connection_id.is_some(),
        ) =>
        {
            WorkspaceSource::RepositorySnapshot {
                url: url.clone(),
                reference: reference.clone(),
                source_commit: Some(resolved.clone()),
            }
        }
        (
            WorkspaceLocation::PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            },
            Some(resolved),
        ) if super::bootstrap_rules::public_snapshot_publication(
            resolved.as_bytes(),
            commit.as_bytes(),
            profile_origin,
            match &parent.origin {
                SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
                _ => None,
            },
            operation_id,
        ) =>
        {
            WorkspaceSource::PublicRepositorySnapshot {
                url: url.clone(),
                commit: commit.clone(),
                source_commit: Some(resolved.clone()),
            }
        }
        _ => return None,
    };
    Some((origin, source))
}
