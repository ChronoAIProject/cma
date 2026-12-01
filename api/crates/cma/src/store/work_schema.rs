//! Retained ordinary-work envelope: old version-one readers and CAS writers fail closed.

use super::lifecycle_transaction::{classify_write, guarded_error, ApplyError};
use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandbox_transactions::atomic_update::recovery_quiescence_filter;
use super::sandboxes::sandbox_replacement_fields;
use crate::sandbox::worker::fenced_timeout::{OperationContext, OperationResource};
use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthorityProtocol};
use layer2_core::sandbox::SandboxStatus;
use layer2_core::{released_runtime::ReleasedLane, sandbox::Sandbox};
use mongodb::bson::{doc, Bson, Document};
use serde::de::DeserializeOwned;

mod checkpoint_capture;

pub(super) mod floor;

fn projected_runtime_generation(sandbox: &Sandbox) -> Result<Option<Bson>, SandboxStoreError> {
    let generation = match sandbox.status {
        SandboxStatus::Active => sandbox
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
        SandboxStatus::Paused => Some(sandbox.lifecycle.runtime_generation_high_water),
        _ => return Ok(None),
    };
    generation
        .map(|value| super::sandbox_mongo::signed(value, "runtime_generation").map(Bson::Int64))
        .transpose()
        .map(|value| Some(value.unwrap_or(Bson::Null)))
        .map_err(SandboxStoreError::Corrupt)
}

pub(super) fn add_runtime_generation(
    sandbox: &Sandbox,
    document: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(generation) = projected_runtime_generation(sandbox)? {
        document.insert("runtime_generation", generation);
    }
    Ok(())
}

pub(super) fn runtime_generation_matches(
    sandbox: &Sandbox,
    document: &Document,
) -> Result<bool, SandboxStoreError> {
    Ok(
        match (
            projected_runtime_generation(sandbox)?,
            document.get("runtime_generation"),
        ) {
            // Older records remain readable during backfill. Generation-fenced
            // mutations require the scalar itself.
            (None, _) | (_, None) => true,
            (Some(Bson::Int64(expected)), Some(Bson::Int32(actual))) => {
                expected == i64::from(*actual)
            }
            (Some(expected), Some(actual)) => expected == *actual,
        },
    )
}

pub(super) fn hydrate_sandbox_operation(
    sandbox: &mut Sandbox,
    document: &Document,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox operation metadata".into());
    let lease = match document.get("op_lease") {
        None | Some(Bson::Null) => None,
        Some(value @ Bson::Document(_)) => {
            let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
            if lease.op_id.is_empty()
                || lease.owner_member.is_empty()
                || lease.op_fence == 0
                || lease.originating_fence() == 0
                || lease.originating_fence() > lease.op_fence
            {
                return Err(invalid());
            }
            crate::sandbox::worker::execution::persisted_sandbox_status(lease.op_kind)
                .map_err(|_| invalid())?;
            Some(lease)
        }
        Some(_) => return Err(invalid()),
    };
    let pending = match document.get("pending_followup_update") {
        None | Some(Bson::Null) => None,
        Some(Bson::String(pin)) => Some(pin.clone()),
        Some(_) => return Err(invalid()),
    };
    let owner_slot_released = match document.get("owner_slot_released") {
        None => false,
        Some(Bson::Boolean(released)) => *released,
        Some(_) => return Err(invalid()),
    };
    let rollback_image = match document.get("rollback_image") {
        None | Some(Bson::Null) => None,
        Some(Bson::String(image)) if !image.trim().is_empty() => Some(image.clone()),
        Some(_) => return Err(invalid()),
    };
    sandbox.hydrate_operation_lease(lease);
    sandbox.lifecycle.owner_slot_released = owner_slot_released;
    sandbox.lifecycle.rollback_image = rollback_image;
    sandbox
        .hydrate_pending_followup_update(pending)
        .map_err(|_| invalid())
}

pub(super) fn sandbox_phase_filter(
    status: &str,
    ctx: &OperationContext,
    phase: OpExecPhase,
    require_lease: bool,
) -> Result<Document, SandboxStoreError> {
    if !matches!(&ctx.resource, OperationResource::Sandbox) {
        return Err(SandboxStoreError::InvalidTransaction(
            "expected a Sandbox operation",
        ));
    }
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let epoch = signed(ctx.owner_epoch, "owner_epoch").map_err(SandboxStoreError::Corrupt)?;
    let generation =
        signed(ctx.runtime_generation, "runtime_generation").map_err(SandboxStoreError::Corrupt)?;
    let invalid =
        |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let mut filter = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "status": status,
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&ctx.lease.op_kind).map_err(invalid)?,
        "op_lease.op_fence": fence,
        "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_lease.owner_member": &ctx.lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).map_err(invalid)?,
        "owner_epoch": epoch,
        "runtime_generation": generation,
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).map_err(invalid)?,
        "op_attempt": if ctx.attempt == 0 {
            doc! { "$in": [0_i64, null] }
        } else {
            doc! { "$eq": i64::from(ctx.attempt) }
        },
    };
    let mut scalar_guards = vec![
        doc! { "$eq": [{ "$type": "$status" }, "string"] },
        doc! { "$in": [{ "$type": "$shard_id" }, ["int", "long"]] },
        doc! { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
    ];
    if require_lease {
        scalar_guards.push(doc! {
            "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }]
        });
    }
    filter.insert("$expr", doc! { "$and": scalar_guards });
    Ok(filter)
}

pub(super) mod admitted;
pub(crate) mod credential_maintenance;

pub(super) const RENEWED_VERSION: i64 = 3;
/// Version four is the first envelope that may contain the strict warm
/// installation proof. Older renewed readers must refuse it before decoding.
pub(super) const PREPARED_VERSION: i64 = 4;
/// Custom image and scoped migration authority require compatible readers.
pub(super) const RUNTIME_MIGRATION_VERSION: i64 = 5;
/// The Sandbox record contains authoritative image-selection provenance.
pub(super) const RUNTIME_IMAGE_ORIGIN_VERSION: i64 = 6;
/// An explicitly selected image can carry managed Machine release authority.
pub(super) const MANAGED_MACHINE_ORIGIN_VERSION: i64 = 7;

pub(super) fn version(protocol: Option<WorkAuthorityProtocol>, prepared_installation: bool) -> i64 {
    if prepared_installation {
        PREPARED_VERSION
    } else if protocol.is_some() {
        RENEWED_VERSION
    } else {
        1
    }
}

pub(super) fn sandbox_version(sandbox: &Sandbox) -> i64 {
    if sandbox.managed_runtime_lane() == Some(ReleasedLane::Machine) {
        MANAGED_MACHINE_ORIGIN_VERSION
    } else if sandbox.lifecycle.runtime_image_origin.is_some() {
        RUNTIME_IMAGE_ORIGIN_VERSION
    } else if sandbox.lifecycle.custom_runtime.is_some()
        || sandbox.lifecycle.runtime_migration_admission.is_some()
    {
        RUNTIME_MIGRATION_VERSION
    } else {
        version(
            sandbox.work.authority_protocol,
            sandbox.work.prepared_installation_digest.is_some(),
        )
    }
}

pub(super) const SANDBOX_VERSIONS: [i64; 6] = [
    1,
    RENEWED_VERSION,
    PREPARED_VERSION,
    RUNTIME_MIGRATION_VERSION,
    RUNTIME_IMAGE_ORIGIN_VERSION,
    MANAGED_MACHINE_ORIGIN_VERSION,
];

pub(super) fn versions() -> Document {
    doc! {"$in": SANDBOX_VERSIONS.to_vec()}
}

pub(super) fn require(document: &Document) -> Result<(), String> {
    let version = match document.get("document_schema_version") {
        Some(Bson::Int64(version)) => Some(*version),
        Some(Bson::Int32(version)) => Some(i64::from(*version)),
        _ => None,
    };
    if version.is_some_and(|version| SANDBOX_VERSIONS.contains(&version)) {
        Ok(())
    } else {
        Err("unsupported ordinary-work envelope".into())
    }
}

pub(super) fn read<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    require(document)?;
    let record = document
        .get_document("record")
        .map_err(|_| "missing work record")?;
    let protocol = record
        .get_document("work")
        .map_err(|_| "missing work state")?
        .get("authority_protocol");
    let version = document.get("document_schema_version");
    let renewed = matches!(
        protocol,
        Some(Bson::String(value)) if value == "renewed_v1"
    );
    let proof = record
        .get_document("work")
        .ok()
        .is_some_and(|work| work.contains_key("prepared_installation_digest"));
    let migration = record
        .get_document("lifecycle")
        .ok()
        .is_some_and(|lifecycle| {
            lifecycle.contains_key("custom_runtime")
                || lifecycle.contains_key("runtime_migration_admission")
        });
    let origin = record
        .get_document("lifecycle")
        .ok()
        .and_then(|lifecycle| lifecycle.get("runtime_image_origin"));
    let valid_origin = match version {
        Some(Bson::Int64(RUNTIME_IMAGE_ORIGIN_VERSION) | Bson::Int32(6)) => {
            matches!(origin, Some(Bson::String(value)) if matches!(value.as_str(), "managed_desktop" | "user_selected"))
        }
        Some(Bson::Int64(MANAGED_MACHINE_ORIGIN_VERSION) | Bson::Int32(7)) => {
            matches!(origin, Some(Bson::String(value)) if value == "managed_machine") && !migration
        }
        _ => origin.is_none(),
    };
    if !valid_origin {
        return Err("runtime image origin disagrees with ordinary-work envelope".into());
    }
    let valid_version = match version {
        Some(Bson::Int64(1) | Bson::Int32(1)) => !renewed && !proof && !migration,
        Some(Bson::Int64(RENEWED_VERSION) | Bson::Int32(3)) => renewed && !proof && !migration,
        Some(Bson::Int64(PREPARED_VERSION) | Bson::Int32(4)) => proof && !migration,
        Some(Bson::Int64(RUNTIME_MIGRATION_VERSION) | Bson::Int32(5)) => migration,
        Some(
            Bson::Int64(RUNTIME_IMAGE_ORIGIN_VERSION | MANAGED_MACHINE_ORIGIN_VERSION)
            | Bson::Int32(6 | 7),
        ) => true,
        _ => false,
    };
    if !valid_version || (protocol.is_some() && !renewed) {
        return Err("ordinary-work writer floor disagrees with envelope".into());
    }
    let mut record = record.clone();
    checkpoint_capture::normalize_checkpoint_capture(&mut record)?;
    mongodb::bson::deserialize_from_document(record).map_err(|error| error.to_string())
}

/// Only Sandbox/Workspace queries call this helper. Other aggregate schemas,
/// especially Agent's independently versioned envelope, keep their own contract.
/// Preserve unknown versions in a predicate so unsupported inputs still refuse.
pub(super) fn query(mut filter: Document) -> Document {
    if matches!(
        filter.get("document_schema_version"),
        Some(Bson::Int64(1) | Bson::Int32(1))
    ) {
        filter.insert("document_schema_version", versions());
    }
    for key in ["$and", "$or", "$nor"] {
        if let Some(Bson::Array(children)) = filter.get_mut(key) {
            for child in children {
                if let Bson::Document(document) = child {
                    *document = query(std::mem::take(document));
                }
            }
        }
    }
    filter
}

impl super::sandbox_mongo::MongoSandboxStore {
    pub(crate) fn with_renewable_work(mut self, enabled: bool) -> Self {
        self.renewable_work = enabled;
        self
    }

    pub(crate) fn with_workspace_authority_retry(mut self, enabled: bool) -> Self {
        self.workspace_authority_retry = enabled;
        self
    }
}

/// Generic lineage helpers can share a collection parameter without widening
/// the schema accepted for Agents, worktrees, or other persisted records.
pub(super) fn for_collection(rows: &mongodb::Collection<Document>, filter: Document) -> Document {
    if matches!(rows.name(), "sandboxes" | "workspaces") {
        query(filter)
    } else {
        filter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: i64, protocol: Option<&str>, proof: bool) -> Document {
        let mut work = doc! {};
        if let Some(protocol) = protocol {
            work.insert("authority_protocol", protocol);
        }
        if proof {
            work.insert("prepared_installation_digest", "a".repeat(64));
        }
        doc! {"document_schema_version": version, "record": {"work": work}}
    }

    #[test]
    fn proof_schema_roundtrips_with_authority_off_or_on() {
        for (version, protocol, proof) in [
            (1, None, false),
            (RENEWED_VERSION, Some("renewed_v1"), false),
            (PREPARED_VERSION, None, true),
            (PREPARED_VERSION, Some("renewed_v1"), true),
        ] {
            assert!(read::<Document>(&record(version, protocol, proof)).is_ok());
        }
    }

    #[test]
    fn image_origin_requires_its_envelope_and_a_known_marker() {
        let mut document = record(RUNTIME_IMAGE_ORIGIN_VERSION, Some("renewed_v1"), false);
        assert!(read::<Document>(&document).is_err());
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_desktop"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RENEWED_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        document
            .get_document_mut("record")
            .unwrap()
            .insert("lifecycle", doc! {"runtime_image_origin": Bson::Null});
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn machine_origin_has_its_own_rollback_envelope() {
        let mut document = record(MANAGED_MACHINE_ORIGIN_VERSION, Some("renewed_v1"), false);
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", MANAGED_MACHINE_ORIGIN_VERSION);
        document.get_document_mut("record").unwrap().insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine", "custom_runtime": {}},
        );
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn proof_schema_rejects_mismatched_or_unknown_envelopes() {
        for document in [
            record(RENEWED_VERSION, Some("renewed_v1"), true),
            record(PREPARED_VERSION, None, false),
            record(1, Some("renewed_v1"), false),
            record(PREPARED_VERSION, Some("other"), true),
        ] {
            assert!(read::<Document>(&document).is_err());
        }
    }
}

pub(super) async fn advance_sandbox(
    store: &MongoSandboxStore,
    current: &Sandbox,
    mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
    recovery: Option<&OperationContext>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let next = &mutation.sandbox;
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "revision": signed(current.revision, "sandbox lifecycle revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    let has_recovery_receipt = mutation.events.iter().any(|event| {
        matches!(
            event,
            layer2_core::sandbox::SandboxEventKind::RuntimeRecoveryQuiesced { .. }
        )
    });
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    if has_recovery_receipt != recovery.is_some() {
        return Err(conflict());
    }
    if let Some(ctx) = recovery {
        let predicate =
            recovery_quiescence_filter(ctx, current, filter).map_err(|error| match error {
                SandboxStoreError::Conflict => {
                    ApplyError::RecoveryRefused(TransitionOutcome::Superseded)
                }
                error => ApplyError::Domain(error),
            })?;
        let fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
        let outcome = transition_with_fence_where(
            &store.sandboxes,
            session,
            current.id.as_str(),
            ctx.lease.op_fence,
            "rotating",
            publication_filter(current, predicate)?,
            doc! {"$set": fields},
        )
        .await
        .map_err(guarded_error)?;
        if outcome != TransitionOutcome::Applied {
            return Err(ApplyError::RecoveryRefused(outcome));
        }
        crate::store::sandbox_usage::save::record_saved(store, session, next, current.revision)
            .await?;
        return Ok(());
    }

    if current.admitted_retained_runtime_transition().is_some() {
        // A retained transition must hold its original, unexpired claim even
        // when renewable work is disabled on this worker.
        let claim = crate::store::work_claim_authority::sandbox_claim(current)
            .map_err(ApplyError::Domain)?;
        filter = doc! {"$and":[filter, claim]};
    }
    let advanced = store
        .sandboxes
        .update_one(
            publication_filter(current, filter)?,
            crate::store::work_lease_update::replacement(
                sandbox_replacement_fields(next).map_err(ApplyError::Domain)?,
            ),
        )
        .session(&mut *session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count == 1 {
        crate::store::sandbox_usage::save::record_saved(store, session, next, current.revision)
            .await?;
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

fn publication_filter(
    current: &Sandbox,
    predicate: mongodb::bson::Document,
) -> Result<mongodb::bson::Document, ApplyError> {
    crate::store::work_publication::sandbox(predicate, current.id.as_str())
        .map(crate::store::work_schema::query)
        .map_err(ApplyError::Domain)
}
