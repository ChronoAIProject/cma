//! Hydrate inert drafts only for canonical, fenced erasure tombstones.
use super::sandbox_mongo::record_bson;
use layer2_core::{seconds_from_rfc3339, DELETED_ACCOUNT_SUBJECT};
use mongodb::bson::Document;

use cma_platform::profiles::{
    AgentProfileContent, AgentProvider, ModelAccess, PermissionLevel, ProfileStoreError,
    SandboxProfileContent, ThinkingEffort, WorkspaceLocation, WorkspaceProfileContent,
};
use cma_platform::rules::{
    retained_profile_field_matches, retained_profile_kind, retained_profile_record_allowed,
    RetainedProfileKind,
};

// formal: no decision — Construct the fixed diagnostic for a malformed retained profile.
fn corrupt() -> ProfileStoreError {
    ProfileStoreError::Corrupt("invalid retained Profile erasure tombstone".into())
}

// formal: core — Decode BSON and the time string, then apply the verified kind, identity and field checks. | rules::retained_profile_kind
fn validated_kind(
    document: &Document,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<Option<RetainedProfileKind>, ProfileStoreError> {
    if !document.contains_key("account_erasure_retained") {
        return Ok(None);
    }
    require_version(document).map_err(ProfileStoreError::Corrupt)?;
    let kind = retained_profile_kind(
        document.get_bool("account_erasure_retained").ok(),
        document.get_bool("account_erasure_fenced").ok(),
        document.get_datetime("account_erasure_fenced_at").is_ok(),
        document.get_str("kind").ok(),
    )
    .ok_or_else(corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt())?;
    for (field, expected) in [
        ("owner", DELETED_ACCOUNT_SUBJECT),
        ("name", ""),
        ("description", ""),
        ("visibility", "private"),
    ] {
        if !retained_profile_field_matches(
            document.get_str(field).ok(),
            record.get_str(field).ok(),
            expected,
        ) {
            return Err(corrupt());
        }
    }
    let retired_at = document.get_str("retired_at").map_err(|_| corrupt())?;
    if seconds_from_rfc3339(retired_at).is_none()
        || !retained_profile_record_allowed(
            record.contains_key("draft"),
            record.contains_key("forked_from"),
            retired_at,
            record.get_str("retired_at").ok(),
            document.get_str("_id").ok(),
            record.get_str("id").ok(),
        )
    {
        return Err(corrupt());
    }
    Ok(Some(kind))
}

// formal: core — Report presence of a schema-checked tombstone of a verified kind. | rules::retained_profile_kind
pub(super) fn is_retained(
    document: &Document,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<bool, ProfileStoreError> {
    validated_kind(document, require_version).map(|kind| kind.is_some())
}

// formal: core — Encode the inert draft of the verified kind and add it to an in-memory copy. | rules::retained_profile_kind
pub(super) fn hydrate(
    document: &Document,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<Option<Document>, ProfileStoreError> {
    let Some(kind) = validated_kind(document, require_version)? else {
        return Ok(None);
    };
    let draft = match kind {
        RetainedProfileKind::Agent => record_bson(&AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::Minimal,
            permission_level: PermissionLevel::Guarded,
            skills: vec![],
            system_prompt: String::new(),
        }),
        RetainedProfileKind::Workspace => record_bson(&WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "deleted-profile".into(),
            },
            name: "deleted-profile".into(),
            setup_commands: vec![],
            agent_profiles: vec![],
        }),
        RetainedProfileKind::Sandbox => record_bson(&SandboxProfileContent {
            cpu_millis: 0,
            memory_mib: 0,
            runtime_image: None,
            service_scopes: vec![],
            agent_provider: AgentProvider::default(),
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 0,
            max_agents_per_workspace: 0,
            workspace_profiles: vec![],
            software_install_commands: vec![],
            environment_variables: vec![],
        }),
    }
    .map_err(ProfileStoreError::Corrupt)?;
    // This copy exists only for typed readers. No draft is restored in storage.
    let mut hydrated = document.clone();
    hydrated
        .get_document_mut("record")
        .map_err(|_| corrupt())?
        .insert("draft", draft);
    Ok(Some(hydrated))
}

#[cfg(test)]
#[path = "profile_retained_reader_boundary_tests.rs"]
mod boundary_tests;
