//! Lightweight MongoDB root-Sandbox projection and reader for personal
//! `GET /api/v1/sandboxes` summary pages.
//!
//! Avoids transferring unprojected heavy blobs (`warm_pool_v2_detached_authority`,
//! `record.lifecycle.home`, `record.profile.content`, `warm_pool_v2_claim_guard`,
//! `op_terminal_result`, `channel_retirement_finalization`) and skips redundant
//! `NativePoolSpec` / `HomeVolumeRequest` SHA-256 hashing on every summary read.
//! Rows that need full `Sandbox::validate()` / `retirement_admissible()` or
//! historical checkpoint normalization retain the full root document and decode
//! via `read_sandbox`.

use layer2_core::ids::{SandboxId, SandboxProfileId, SubjectId};
use layer2_core::profiles::{
    AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    runtime_update_parked, RuntimeBinding, Sandbox, SandboxBackgroundCheckpoint,
    SandboxCheckpointCapture, SandboxCredentialState, SandboxInterruption,
    SandboxLifecycleMetadata, SandboxLimits, SandboxOrigin, SandboxRuntimeUpdateState,
    SandboxStatus, SandboxWorkLease, SandboxWorkState, TypedFailure,
};
use mongodb::bson::{doc, Bson, Document};
use serde::Deserialize;

use crate::store::sandbox_mongo::{i64_field_matches, nullable, signed, string_field_matches};
use crate::store::sandboxes::read_sandbox;
use crate::store::work_schema::{hydrate_sandbox_operation, require as require_work_schema};

const FULL_ROOT_FLAG: &str = "summary_full_root";

/// Minimal projection for the `resource_policies` `$lookup` needed by
/// `validate_inventory_policy` (`records::read_policy`).
pub(super) fn inventory_policy_projection() -> Document {
    doc! {
        "_id": 1,
        "document_schema_version": 1,
        "owner_kind": 1,
        "owner_subject": 1,
        "revision": 1,
        "record": 1,
    }
}

/// Project only the fields read by `OwnerSandboxSummaryView`, `personal_summary`,
/// `SandboxColorService`, and the personal release fence. Rows in `Rotating`,
/// parked image-update rollbacks (where `retirement_admissible` runs full
/// `Sandbox::validate()`), or historical checkpoint captures retain the full
/// root document.
pub(super) fn root_projection_stage() -> Document {
    doc! {
        "$replaceWith": {
            "$cond": [
                needs_full_root(),
                { "$mergeObjects": ["$$ROOT", { (FULL_ROOT_FLAG): true }] },
                projected_root_document(),
            ]
        }
    }
}

fn needs_full_root() -> Document {
    doc! {
        "$or": [
            { "$eq": ["$status", "rotating"] },
            { "$and": [
                { "$eq": ["$op_lease.op_kind", "update_sandbox_image"] },
                { "$eq": ["$op_lease.phase", "fencing_rollback"] },
            ] },
            { "$ne": [{ "$type": "$record.lifecycle.checkpoint_capture.authority" }, "missing"] },
        ]
    }
}

fn project_object(path: &str, fields: Document) -> Document {
    doc! {
        "$cond": [
            { "$eq": [{ "$type": path }, "object"] },
            fields,
            path,
        ]
    }
}

fn projected_record_document() -> Document {
    let profile = project_object(
        "$record.profile",
        doc! {
            "id": "$record.profile.id",
            "revision": "$record.profile.revision",
            "always_on": "$record.profile.always_on",
        },
    );
    let runtime = project_object(
        "$record.runtime",
        doc! { "runtime_version": "$record.runtime.runtime_version" },
    );
    let work = project_object(
        "$record.work",
        doc! {
            "ready_at": "$record.work.ready_at",
            "lease": "$record.work.lease",
        },
    );
    let lifecycle = project_object(
        "$record.lifecycle",
        doc! {
            "interruption": "$record.lifecycle.interruption",
            "checkpoint_capture": "$record.lifecycle.checkpoint_capture",
            "background_checkpoint": "$record.lifecycle.background_checkpoint",
            "runtime_update": "$record.lifecycle.runtime_update",
        },
    );
    project_object(
        "$record",
        doc! {
            "id": "$record.id",
            "owner": "$record.owner",
            "name": "$record.name",
            "profile": profile,
            "status": "$record.status",
            "failure": "$record.failure",
            "runtime": runtime,
            "credential": "$record.credential",
            "work": work,
            "limits": "$record.limits",
            "lifecycle": lifecycle,
            "last_activity_at": "$record.last_activity_at",
            "created_at": "$record.created_at",
            "updated_at": "$record.updated_at",
            "retired_at": "$record.retired_at",
            "revision": "$record.revision",
        },
    )
}

fn projected_root_document() -> Document {
    doc! {
        "_id": "$_id",
        "document_schema_version": "$document_schema_version",
        "retained_sandbox_quarantine": "$retained_sandbox_quarantine",
        "owner": "$owner",
        "name": "$name",
        "status": "$status",
        "runtime_version": "$runtime_version",
        "updated_at": "$updated_at",
        "retired_at": "$retired_at",
        "revision": "$revision",
        "work_pending": "$work_pending",
        "work_ready_at": "$work_ready_at",
        "work_lease_expires_at": "$work_lease_expires_at",
        "op_lease": "$op_lease",
        "owner_slot_released": "$owner_slot_released",
        "pending_followup_update": "$pending_followup_update",
        "rollback_image": "$rollback_image",
        "inventory_policy": "$inventory_policy",
        "record": projected_record_document(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectedProfile {
    id: SandboxProfileId,
    revision: u32,
    #[serde(default)]
    always_on: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectedRuntime {
    runtime_version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectedWork {
    ready_at: String,
    #[serde(default)]
    lease: Option<SandboxWorkLease>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ProjectedLifecycle {
    #[serde(default)]
    interruption: Option<SandboxInterruption>,
    #[serde(default)]
    checkpoint_capture: Option<SandboxCheckpointCapture>,
    #[serde(default)]
    background_checkpoint: Option<Box<SandboxBackgroundCheckpoint>>,
    #[serde(default)]
    runtime_update: Option<SandboxRuntimeUpdateState>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectedSandboxRecord {
    id: SandboxId,
    owner: SubjectId,
    name: String,
    profile: ProjectedProfile,
    status: SandboxStatus,
    #[serde(default)]
    failure: Option<TypedFailure>,
    #[serde(default)]
    runtime: Option<ProjectedRuntime>,
    credential: SandboxCredentialState,
    work: ProjectedWork,
    limits: SandboxLimits,
    #[serde(default)]
    lifecycle: ProjectedLifecycle,
    last_activity_at: String,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    retired_at: Option<String>,
    revision: u64,
}

pub(super) fn read_summary_sandbox(row: &mut Document) -> Result<Sandbox, SandboxStoreError> {
    if row.remove(FULL_ROOT_FLAG) == Some(Bson::Boolean(true)) {
        return read_sandbox(row);
    }
    read_projected_sandbox(row)
}

fn read_projected_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
    if crate::store::sandbox_quarantine::contains(document) {
        return Err(SandboxStoreError::Corrupt(
            "retained Sandbox is quarantined".into(),
        ));
    }
    require_work_schema(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt())?;
    let projected: ProjectedSandboxRecord =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt())?;
    let mut sandbox = Sandbox {
        id: projected.id,
        owner: projected.owner,
        name: projected.name,
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: projected.profile.id,
            revision: projected.profile.revision,
            digest: String::new(),
            always_on: projected.profile.always_on,
            content: SandboxProfileContent {
                cpu_millis: 0,
                memory_mib: 0,
                runtime_image: None,
                service_scopes: Vec::new(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: projected.limits.max_workspaces,
                max_agents_per_workspace: projected.limits.max_agents_per_workspace,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: projected.status,
        failure: projected.failure,
        runtime: projected.runtime.map(|runtime| RuntimeBinding {
            boot_id: None,
            runtime_id: String::new(),
            runtime_version: runtime.runtime_version,
            provision_generation: None,
            bound_at: String::new(),
        }),
        credential: projected.credential,
        work: SandboxWorkState {
            authority_protocol: None,
            execution: None,
            prepared_installation_digest: None,
            retirement_credential_recovery: None,
            ready_at: projected.work.ready_at,
            next_fence: 1,
            attempts: 0,
            lease: projected.work.lease,
        },
        limits: projected.limits,
        lifecycle: SandboxLifecycleMetadata {
            interruption: projected.lifecycle.interruption,
            checkpoint_capture: projected.lifecycle.checkpoint_capture,
            background_checkpoint: projected.lifecycle.background_checkpoint,
            runtime_update: projected.lifecycle.runtime_update,
            ..SandboxLifecycleMetadata::default()
        },
        last_activity_at: projected.last_activity_at,
        created_at: projected.created_at,
        updated_at: projected.updated_at,
        retired_at: projected.retired_at,
        purge_after: None,
        revision: projected.revision,
    };
    hydrate_sandbox_operation(&mut sandbox, document)?;

    let revision =
        signed(sandbox.revision, "sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let runtime_version = nullable(
        sandbox
            .runtime
            .as_ref()
            .map(|runtime| &runtime.runtime_version),
    );
    if sandbox.revision == 0
        || sandbox.name.trim().is_empty()
        || sandbox.name.len() > 64
        || !(1..=16).contains(&sandbox.limits.max_workspaces)
        || !(1..=16).contains(&sandbox.limits.max_agents_per_workspace)
        || (sandbox.status == SandboxStatus::Failed) != sandbox.failure.is_some()
        || (sandbox.status == SandboxStatus::Paused && sandbox.runtime.is_some())
        || (sandbox.status == SandboxStatus::Retired) != sandbox.retired_at.is_some()
        || !sandbox.credential.validate()
        || layer2_core::seconds_from_rfc3339(&sandbox.created_at).is_none()
        || sandbox.status == SandboxStatus::Rotating
        || runtime_update_parked(&sandbox)
        || !string_field_matches(document, "_id", sandbox.id.as_str())
        || !string_field_matches(document, "owner", sandbox.owner.as_str())
        || !string_field_matches(document, "name", &sandbox.name)
        || !string_field_matches(document, "status", sandbox.status.name())
        || document.get("runtime_version") != Some(&runtime_version)
        || !string_field_matches(document, "updated_at", &sandbox.updated_at)
        || !i64_field_matches(document, "revision", revision)
        || document.get("retired_at") != Some(&nullable(sandbox.retired_at.as_ref()))
        || !document
            .get_bool("work_pending")
            .is_ok_and(|pending| pending || sandbox.work.lease.is_none())
        || !string_field_matches(document, "work_ready_at", &sandbox.work.ready_at)
        || document.get("work_lease_expires_at")
            != Some(&nullable(
                sandbox.work.lease.as_ref().map(|lease| &lease.expires_at),
            ))
    {
        return Err(corrupt());
    }
    Ok(sandbox)
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid projected Sandbox summary row".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_projected_row() -> Document {
        doc! {
            "_id": "sbx_proj_1",
            "document_schema_version": 3_i64,
            "owner": "owner-a",
            "name": "research-box",
            "status": "active",
            "runtime_version": "ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "updated_at": "2026-12-07T18:00:00Z",
            "retired_at": Bson::Null,
            "revision": 4_i64,
            "work_pending": false,
            "work_ready_at": "2026-12-07T18:00:00Z",
            "work_lease_expires_at": Bson::Null,
            "owner_slot_released": false,
            "record": {
                "id": "sbx_proj_1",
                "owner": "owner-a",
                "name": "research-box",
                "profile": {
                    "id": "sbp_1",
                    "revision": 2_i32,
                    "always_on": true,
                },
                "status": "active",
                "runtime": {
                    "runtime_version": "ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                },
                "credential": {
                    "reaches": ["chrono-llm-public"],
                    "key_generation": 1_i64,
                    "delivered": false,
                    "revoke_debt": [],
                    "sign_in": "not_required",
                },
                "work": {
                    "ready_at": "2026-12-07T18:00:00Z",
                },
                "limits": {
                    "max_workspaces": 4_i32,
                    "max_agents_per_workspace": 4_i32,
                },
                "lifecycle": {},
                "last_activity_at": "2026-12-07T18:00:00Z",
                "created_at": "2026-12-07T17:00:00Z",
                "updated_at": "2026-12-07T18:00:00Z",
                "revision": 4_i64,
            },
        }
    }

    #[test]
    fn projected_summary_decodes_required_fields_without_heavy_payloads() {
        let mut row = valid_projected_row();
        let sandbox = read_summary_sandbox(&mut row).expect("projected summary row");
        assert_eq!(sandbox.id.as_str(), "sbx_proj_1");
        assert_eq!(sandbox.owner.as_str(), "owner-a");
        assert_eq!(sandbox.name, "research-box");
        assert_eq!(sandbox.status, SandboxStatus::Active);
        assert_eq!(sandbox.profile.id.as_str(), "sbp_1");
        assert_eq!(sandbox.profile.revision, 2);
        assert_eq!(sandbox.profile.always_on, Some(true));
        assert_eq!(
            sandbox
                .runtime
                .as_ref()
                .map(|runtime| runtime.runtime_version.as_str()),
            Some("ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(sandbox.limits.max_workspaces, 4);
        assert_eq!(sandbox.limits.max_agents_per_workspace, 4);
        assert_eq!(sandbox.revision, 4);
    }

    #[test]
    fn projected_summary_fails_closed_on_mismatched_or_quarantined_rows() {
        let mut quarantined = valid_projected_row();
        quarantined.insert("retained_sandbox_quarantine", doc! { "reason": "bad" });
        assert!(matches!(
            read_summary_sandbox(&mut quarantined),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut unknown_schema = valid_projected_row();
        unknown_schema.insert("document_schema_version", 999_i64);
        assert!(matches!(
            read_summary_sandbox(&mut unknown_schema),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut status_mismatch = valid_projected_row();
        status_mismatch.insert("status", "paused");
        assert!(matches!(
            read_summary_sandbox(&mut status_mismatch),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut owner_mismatch = valid_projected_row();
        owner_mismatch.insert("owner", "owner-b");
        assert!(matches!(
            read_summary_sandbox(&mut owner_mismatch),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut paused_with_runtime = valid_projected_row();
        paused_with_runtime.insert("status", "paused");
        paused_with_runtime
            .get_document_mut("record")
            .unwrap()
            .insert("status", "paused");
        assert!(matches!(
            read_summary_sandbox(&mut paused_with_runtime),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }

    #[test]
    fn root_projection_omits_heavy_fields_and_preserves_full_root_fallback_for_rotation() {
        let projected = projected_root_document();
        for omitted in [
            "warm_pool_v2_detached_authority",
            "warm_pool_v2_claim_guard",
            "op_terminal_result",
            "channel_retirement_finalization",
        ] {
            assert!(!projected.contains_key(omitted), "must omit {omitted}");
        }
        let stage = root_projection_stage().to_string();
        assert!(stage.contains("\"rotating\""));
        assert!(stage.contains("\"update_sandbox_image\""));
        assert!(stage.contains("\"fencing_rollback\""));
        assert!(!stage.contains("record.profile.content"));
        assert!(!stage.contains("record.lifecycle.home"));
    }
}
