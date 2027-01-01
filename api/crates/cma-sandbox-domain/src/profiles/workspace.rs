use cma_types::WorkspaceProfileId;
use serde::{Deserialize, Serialize};

use super::common::{AgentProfileRef, ProfileError};
use super::validation::validate_workspace_name;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const AFTER_CREDENTIALS: &str = "# cma:after-credentials\n";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum WorkspaceLocation {
    RepositorySnapshot {
        url: String,
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        reference: Option<String>,
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        connection_id: Option<String>,
    },
    PublicRepositorySnapshot {
        url: String,
        commit: String,
        operation_id: String,
    },
    GitRepository {
        url: String,
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        reference: Option<String>,
    },
    Directory {
        name: String,
    },
}

impl PartialEq for WorkspaceLocation {
    // formal: core — Compare the exact stored destinations through same_workspace_location.
    fn eq(&self, other: &Self) -> bool {
        same_workspace_location(self, other)
    }
}

/// A retained location's variant and every field contribute to its equality.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures workspace_location_equality_rule(left, right, equal)))]
pub fn same_workspace_location(left: &WorkspaceLocation, right: &WorkspaceLocation) -> bool {
    use WorkspaceLocation::*;

    match (left, right) {
        (
            RepositorySnapshot {
                url,
                reference,
                connection_id,
            },
            RepositorySnapshot {
                url: other_url,
                reference: other_ref,
                connection_id: other_conn,
            },
        ) => {
            url.as_str() == other_url.as_str()
                && same_location_text(reference, other_ref)
                && same_location_text(connection_id, other_conn)
        }
        (
            PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            },
            PublicRepositorySnapshot {
                url: other_url,
                commit: other_commit,
                operation_id: other_op,
            },
        ) => {
            url.as_str() == other_url.as_str()
                && commit.as_str() == other_commit.as_str()
                && operation_id.as_str() == other_op.as_str()
        }
        (
            GitRepository { url, reference },
            GitRepository {
                url: other_url,
                reference: other_ref,
            },
        ) => url.as_str() == other_url.as_str() && same_location_text(reference, other_ref),
        (Directory { name }, Directory { name: other_name }) => {
            name.as_str() == other_name.as_str()
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures location_text_equality_rule(left, right, equal)))]
pub fn same_location_text(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        _ => false,
    }
}

impl WorkspaceLocation {
    // formal: core — Check the real location and use its parsed repository fields with the original reference. | profiles::workspace_repository::workspace_repository_url_refusal
    pub fn validate(&self) -> Result<(), ProfileError> {
        use super::workspace_repository::{
            workspace_repository_url_refusal, WorkspaceRepositoryRefusal, WorkspaceRepositoryUrl,
        };
        match self {
            Self::Directory { name } => validate_workspace_name(name),
            Self::PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            } => {
                match public_snapshot_refusal(operation_id, commit) {
                    Some(PublicSnapshotRefusal::OperationId) => {
                        return Err(ProfileError::new(
                            "invalid_repository_operation",
                            "location.operation_id",
                        ));
                    }
                    Some(PublicSnapshotRefusal::Commit) => {
                        return Err(ProfileError::new(
                            "invalid_repository_reference",
                            "location.reference",
                        ));
                    }
                    None => {}
                }
                Self::RepositorySnapshot {
                    url: url.clone(),
                    reference: Some(commit.clone()),
                    connection_id: None,
                }
                .validate()
            }
            Self::GitRepository { url, reference }
            | Self::RepositorySnapshot { url, reference, .. } => {
                let parsed = url::Url::parse(url).ok();
                let fields = parsed.as_ref().map(|parsed| WorkspaceRepositoryUrl {
                    scheme: parsed.scheme(),
                    host: parsed.host_str(),
                    username: parsed.username(),
                    password: parsed.password(),
                    port: parsed.port(),
                    query: parsed.query(),
                    fragment: parsed.fragment(),
                    path: parsed.path(),
                    has_segments: parsed.path_segments().is_some(),
                });
                match workspace_repository_url_refusal(url, fields, reference.as_deref()) {
                    Some(WorkspaceRepositoryRefusal::Url) => {
                        Err(ProfileError::new("invalid_repository", "location.url"))
                    }
                    Some(WorkspaceRepositoryRefusal::Reference) => Err(ProfileError::new(
                        "invalid_repository_reference", "location.reference",
                    )),
                    None => Ok(()),
                }
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceProfileContent {
    pub location: WorkspaceLocation,
    pub name: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub setup_commands: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub agent_profiles: Vec<AgentProfileRef>,
}

impl PartialEq for WorkspaceProfileContent {
    // formal: core — Compare the exact stored Workspace profiles through same_workspace_profile.
    fn eq(&self, other: &Self) -> bool {
        same_workspace_profile(self, other)
    }
}

/// Compare the stored location and name and both ordered profile lists.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures workspace_profile_equality_rule(left, right, equal)))]
pub fn same_workspace_profile(
    left: &WorkspaceProfileContent,
    right: &WorkspaceProfileContent,
) -> bool {
    if left.name.as_str() != right.name.as_str()
        || !same_workspace_location(&left.location, &right.location)
        || left.setup_commands.len() != right.setup_commands.len()
        || left.agent_profiles.len() != right.agent_profiles.len()
    {
        return false;
    }

    let mut command_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant command_index <= left.setup_commands.len(),
            left.setup_commands.len() == right.setup_commands.len(),
            workspace_base_matches(left, right),
            forall|i: int| 0 <= i < command_index
                ==> #[trigger] left.setup_commands@[i]@ == right.setup_commands@[i]@,
        decreases left.setup_commands.len() - command_index,
    ))]
    while command_index < left.setup_commands.len() {
        if left.setup_commands[command_index].as_str()
            != right.setup_commands[command_index].as_str()
        {
            return false;
        }
        command_index += 1;
    }

    let mut profile_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant profile_index <= left.agent_profiles.len(),
            workspace_base_matches(left, right),
            workspace_commands_match(left, right),
            forall|i: int| 0 <= i < profile_index
                ==> #[trigger] agent_profile_reference(&left.agent_profiles@[i])
                    == agent_profile_reference(&right.agent_profiles@[i]),
        decreases left.agent_profiles.len() - profile_index,
    ))]
    while profile_index < left.agent_profiles.len() {
        let prior = &left.agent_profiles[profile_index];
        let next = &right.agent_profiles[profile_index];
        if prior.id.as_str() != next.id.as_str() || prior.revision != next.revision {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(agent_profile_reference(&left.agent_profiles@[profile_index as int])
                    != agent_profile_reference(&right.agent_profiles@[profile_index as int]));
            }
            return false;
        }
        profile_index += 1;
    }
    true
}

impl WorkspaceProfileContent {
    /// Credential-dependent hooks are explicitly marked by the profile author.
    /// All ordinary setup work can finish before a warm environment is assigned.
    // formal: core — Select the original commands without the initial credential marker. | profiles::workspace::workspace_commands_for_phase
    pub fn preparation_commands(&self) -> Vec<String> {
        workspace_commands_for_phase(&self.setup_commands, false)
    }

    // formal: core — Select the original commands with the initial credential marker. | profiles::workspace::workspace_commands_for_phase
    pub fn credential_commands(&self) -> Vec<String> {
        workspace_commands_for_phase(&self.setup_commands, true)
    }

    // formal: core — Validate the location before checking the name, setup commands and Agent Profile references. | profiles::workspace_checks::workspace_profile_refusal
    pub fn validate(&self) -> Result<(), ProfileError> {
        use super::heredoc::contains_complete_heredoc;
        use super::rules::require_raw_profile_command;
        use super::workspace_checks::{workspace_profile_refusal, workspace_setup_payload, WorkspaceProfileRefusal};

        self.location.validate()?;
        match workspace_profile_refusal(
            self.name.as_bytes(),
            matches!(self.location, WorkspaceLocation::GitRepository { .. }),
            &self.setup_commands,
            &self.agent_profiles,
            |command| {
                workspace_setup_payload(command).is_some_and(|payload| {
                    require_raw_profile_command(payload, || contains_complete_heredoc(payload), ()).is_ok()
                })
            },
        ) {
            Some(WorkspaceProfileRefusal::Name) => {
                Err(ProfileError::new("invalid_workspace_name", "name"))
            }
            Some(WorkspaceProfileRefusal::SetupCount) => {
                Err(ProfileError::new("too_many_commands", "commands"))
            }
            Some(WorkspaceProfileRefusal::SetupCommand) => {
                Err(ProfileError::new("invalid_command", "commands"))
            }
            Some(WorkspaceProfileRefusal::AgentProfileCount) => {
                Err(ProfileError::new("too_many_agent_profiles", "agent_profiles"))
            }
            Some(WorkspaceProfileRefusal::AgentProfileReference) => {
                Err(ProfileError::new("invalid_agent_profile_reference", "agent_profiles"))
            }
            None => Ok(()),
        }
    }

    /// Resolve the canonical directory component from the profile snapshot.
    // formal: core — Prefer the explicit directory name, or validate the stem of the last repository path segment. | profiles::workspace_checks::workspace_profile_name
    pub fn workspace_name(&self) -> Result<String, ProfileError> {
        use super::workspace_checks::{
            workspace_profile_name, workspace_repository_segment, WorkspaceNameRefusal,
        };

        let repository = match &self.location {
            WorkspaceLocation::GitRepository { url, .. } => Some(url.as_str()),
            _ => None,
        };
        let (mut name, end) = workspace_profile_name(&self.name, repository.is_some(), || {
            let parsed = url::Url::parse(repository?).ok()?;
            let segment = workspace_repository_segment(parsed.path().as_bytes())?;
            std::str::from_utf8(segment).ok().map(str::to_owned)
        })
        .map_err(|refusal| match refusal {
            WorkspaceNameRefusal::Name => ProfileError::new("invalid_workspace_name", "name"),
            WorkspaceNameRefusal::Repository => ProfileError::new("invalid_repository", "location.url"),
        })?;
        name.truncate(end);
        Ok(name)
    }
}

/// The marker must begin the command and end with a literal line feed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_credential_marker_rule(command@, result)))]
pub fn workspace_credential_marker(command: &str) -> bool {
    let bytes = command.as_bytes();
    let prefix = AFTER_CREDENTIALS.as_bytes();
    if bytes.len() < prefix.len() {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= bytes.len(),
            prefix@ == workspace_credential_marker_bytes(),
            bytes@ == vstd::utf8::encode_utf8(command@),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Select each command for the requested phase without removing its marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_command_phase_rule(commands@, after_credentials, result@)))]
pub fn workspace_commands_for_phase(commands: &[String], after_credentials: bool) -> Vec<String> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(Seq::filter);
        assert(commands@.take(0) =~= Seq::<String>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= commands.len(),
            selected@ == workspace_phase_commands(commands@.take(index as int), after_credentials),
        decreases commands.len() - index,
    ))]
    while index < commands.len() {
        let command = &commands[index];
        if workspace_credential_marker(command.as_str()) == after_credentials {
            selected.push(command.clone());
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal(Seq::filter);
            let next = commands@.take(index as int + 1);
            assert(next.drop_last() =~= commands@.take(index as int));
            assert(next.last() == commands@[index as int]);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(commands@.take(index as int) =~= commands@); }
    selected
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceProfileRevision {
    pub profile_id: WorkspaceProfileId,
    pub revision: u32,
    pub content: WorkspaceProfileContent,
    pub digest: String,
    pub published_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceProfileSnapshot {
    pub id: WorkspaceProfileId,
    pub revision: u32,
    pub digest: String,
    pub content: WorkspaceProfileContent,
}

impl PartialEq for WorkspaceProfileSnapshot {
    // formal: core — Compare the exact retained Workspace profile snapshot. | profiles::workspace::same_workspace_profile_snapshot
    fn eq(&self, other: &Self) -> bool {
        same_workspace_profile_snapshot(self, other)
    }
}

/// Compare the pinned identity, digest and complete immutable Workspace profile.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures workspace_profile_snapshot_equality_rule(left, right, equal)))]
pub fn same_workspace_profile_snapshot(
    left: &WorkspaceProfileSnapshot,
    right: &WorkspaceProfileSnapshot,
) -> bool {
    left.id.0.as_str() == right.id.0.as_str()
        && left.revision == right.revision
        && left.digest.as_str() == right.digest.as_str()
        && same_workspace_profile(&left.content, &right.content)
}

impl From<&WorkspaceProfileRevision> for WorkspaceProfileSnapshot {
    // formal: no decision — Copy the identity, the revision, the digest and the content.
    fn from(revision: &WorkspaceProfileRevision) -> Self {
        Self {
            id: revision.profile_id.clone(),
            revision: revision.revision,
            digest: revision.digest.clone(),
            content: revision.content.clone(),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicSnapshotRefusal {
    OperationId,
    Commit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures public_snapshot_fields_rule(operation_id@, commit@, result)
))]
pub fn public_snapshot_refusal(operation_id: &str, commit: &str) -> Option<PublicSnapshotRefusal> {
    let operation = operation_id.as_bytes();
    if operation.is_empty()
        || operation.len() > 128
        || !operation.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == public_snapshot_operation_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
        )
    {
        return Some(PublicSnapshotRefusal::OperationId);
    }

    let commit = commit.as_bytes();
    if commit.len() != 40
        || !commit.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == public_snapshot_commit_byte(*byte)))]
            |byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f'),
        )
    {
        Some(PublicSnapshotRefusal::Commit)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures workspace_repository_reference_rule(reference, result)
))]
pub fn workspace_repository_reference_allowed(reference: Option<&str>) -> bool {
    let Some(reference) = reference else {
        return true;
    };
    let bytes = reference.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 255
        && bytes[0] != b'-'
        && reference.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == workspace_reference_scalar(scalar)))]
            |scalar| {
                let code = scalar as u32;
                !scalar.is_whitespace() && code > 31 && code != 127
            },
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures workspace_github_authority_rule(url@, result)
))]
pub fn workspace_github_authority_matches(url: &str) -> bool {
    let bytes = url.as_bytes();
    let authority = "https://github.com".as_bytes();
    if bytes.len() < authority.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= authority.len(), authority.len() <= bytes.len(),
            authority@ == github_workspace_authority(),
            bytes@ == vstd::utf8::encode_utf8(url@),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == authority@[i],
        decreases authority.len() - index,
    ))]
    while index < authority.len() {
        if bytes[index] != authority[index] {
            return false;
        }
        index += 1;
    }
    index == bytes.len() || matches!(bytes[index], b'/' | b'?' | b'#')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_repository_path_rule(path@, result)))]
pub fn workspace_repository_path_is_pair(path: &str) -> bool {
    let bytes = path.as_bytes();
    let mut count = 0usize;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), count <= index,
            bytes@ == vstd::utf8::encode_utf8(path@),
            count == workspace_repository_segment_count(bytes@, index as nat),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] != b'/' && (index == 0 || bytes[index - 1] == b'/') {
            count += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(workspace_repository_segment_count, 2); }
        index += 1;
    }
    count == 2
}
