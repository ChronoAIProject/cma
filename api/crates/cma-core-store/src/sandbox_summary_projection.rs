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

use crate::sandbox_storage::signed;
use crate::snapshot_agent_projection::rules::{
    projection_revision_matches, projection_text_matches,
};

pub mod rules;
use rules::{
    summary_nullable_matches, summary_pending_matches, summary_shape_allowed,
    summary_uses_full_root, SummaryMirror, SummaryShape,
};

const FULL_ROOT_FLAG: &str = "summary_full_root";

/// Minimal projection for the `resource_policies` `$lookup` needed by
/// `validate_inventory_policy` (`records::read_policy`).
// formal: no decision — Return the literal resource-policy inventory projection.
pub fn inventory_policy_projection() -> Document {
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
// formal: no decision — Encode the literal MongoDB projection and full-root fallback.
pub fn root_projection_stage() -> Document {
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

// formal: no decision — Return the literal server expression for the original full-root conditions.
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

// formal: no decision — Render the declared BSON projection and retain other types.
fn project_object(path: &str, fields: Document) -> Document {
    doc! {
        "$cond": [
            { "$eq": [{ "$type": path }, "object"] },
            fields,
            path,
        ]
    }
}

// formal: no decision — Return the original summary field projections.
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

// formal: no decision — Return the original bounded root document.
pub fn projected_root_document() -> Document {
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

// formal: core — Select the original full or projected reader. | BSON flag and caller decoder | Consume the exact BSON boolean marker before dispatch. | sandbox_summary_projection::rules::summary_uses_full_root
pub fn read_summary_sandbox(
    row: &mut Document,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    quarantined: fn(&Document) -> bool,
    require_work_schema: fn(&Document) -> Result<(), String>,
    hydrate_sandbox_operation: fn(&mut Sandbox, &Document) -> Result<(), SandboxStoreError>,
) -> Result<Sandbox, SandboxStoreError> {
    if summary_uses_full_root(row.remove(FULL_ROOT_FLAG).as_ref().and_then(Bson::as_bool)) {
        return read_sandbox(row);
    }
    read_projected_sandbox(
        row,
        quarantined,
        require_work_schema,
        hydrate_sandbox_operation,
    )
}

// formal: core — Keep the projected Sandbox fields and their indexed mirrors exact. | BSON, Work Schema, credential and runtime metadata | Preserve quarantine, schema and operation hydration refusals, then check shape and each mirror. Also decided by sandbox_summary_projection::rules::summary_shape_allowed, sandbox_summary_projection::rules::summary_nullable_matches, snapshot_agent_projection::rules::projection_text_matches, snapshot_agent_projection::rules::projection_revision_matches. | sandbox_summary_projection::rules::summary_pending_matches
fn read_projected_sandbox(
    document: &Document,
    quarantined: fn(&Document) -> bool,
    require_work_schema: fn(&Document) -> Result<(), String>,
    hydrate_sandbox_operation: fn(&mut Sandbox, &Document) -> Result<(), SandboxStoreError>,
) -> Result<Sandbox, SandboxStoreError> {
    if quarantined(document) {
        return Err(SandboxStoreError::Corrupt(
            "retained Sandbox is quarantined".into(),
        ));
    }
    require_work_schema(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt())?;
    let projected: ProjectedSandboxRecord =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt())?;
    let unset = SandboxLifecycleMetadata::default();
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
            ..unset
        },
        last_activity_at: projected.last_activity_at,
        created_at: projected.created_at,
        updated_at: projected.updated_at,
        retired_at: projected.retired_at,
        purge_after: None,
        revision: projected.revision,
    };
    hydrate_sandbox_operation(&mut sandbox, document)?;

    signed(sandbox.revision, "sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let runtime_version = sandbox
        .runtime
        .as_ref()
        .map(|runtime| runtime.runtime_version.as_str());
    let lease_expiry = sandbox
        .work
        .lease
        .as_ref()
        .map(|lease| lease.expires_at.as_str());
    if !summary_shape_allowed(SummaryShape {
        revision: sandbox.revision,
        name_bytes: sandbox.name.len(),
        has_name: !sandbox.name.trim().is_empty(),
        max_workspaces: sandbox.limits.max_workspaces,
        max_agents: sandbox.limits.max_agents_per_workspace,
        status: sandbox.status,
        has_failure: sandbox.failure.is_some(),
        has_runtime: sandbox.runtime.is_some(),
        has_retired_at: sandbox.retired_at.is_some(),
    }) || !sandbox.credential.validate()
        || layer2_core::seconds_from_rfc3339(&sandbox.created_at).is_none()
        || sandbox.status == SandboxStatus::Rotating
        || runtime_update_parked(&sandbox)
        || !projection_text_matches(
            [
                sandbox.id.as_str(),
                sandbox.owner.as_str(),
                sandbox.name.as_str(),
                sandbox.status.name(),
                sandbox.updated_at.as_str(),
                sandbox.work.ready_at.as_str(),
            ],
            [
                document.get_str("_id").ok(),
                document.get_str("owner").ok(),
                document.get_str("name").ok(),
                document.get_str("status").ok(),
                document.get_str("updated_at").ok(),
                document.get_str("work_ready_at").ok(),
            ],
        )
        || !mirror_agrees(document.get("runtime_version"), runtime_version)
        || !projection_revision_matches(sandbox.revision, document.get_i64("revision").ok())
        || !mirror_agrees(document.get("retired_at"), sandbox.retired_at.as_deref())
        || !summary_pending_matches(
            document.get_bool("work_pending").ok(),
            lease_expiry.is_some(),
        )
        || !mirror_agrees(document.get("work_lease_expires_at"), lease_expiry)
    {
        return Err(corrupt());
    }
    Ok(sandbox)
}

// formal: no decision — Render the existing projected Sandbox corruption.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid projected Sandbox summary row".into())
}

// formal: core — Compare a stored text or null with the decoded value. | BSON value | A missing field and every other type never agree. | sandbox_summary_projection::rules::summary_nullable_matches
fn mirror_agrees(raw: Option<&Bson>, expected: Option<&str>) -> bool {
    let stored = match raw {
        Some(Bson::Null) => SummaryMirror::Null,
        Some(Bson::String(value)) => SummaryMirror::Text(value),
        _ => SummaryMirror::Unusable,
    };
    summary_nullable_matches(stored, expected)
}
