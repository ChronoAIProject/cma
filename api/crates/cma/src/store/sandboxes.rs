//! Mongo persistence for sandbox aggregates.

use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{OperationContext, OperationResource},
};
use futures_util::TryStreamExt;
use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{
    MAX_PAGE_SIZE, Page, PageRequest, SandboxAdmissionName, SandboxAdmissionReplay, SandboxStore,
    SandboxStoreError, valid_admission_fingerprint,
};
use layer2_core::sandbox::{Sandbox, SandboxOrigin};
use mongodb::bson::{self, Bson, Document, doc};
use mongodb::options::{IndexOptions, ReadConcern};
use mongodb::{ClientSession, Collection, IndexModel};

use super::sandbox_mongo::{
    MongoSandboxStore, i64_field_matches, is_duplicate_key, nullable, record_bson, signed,
    string_field_matches, wait_for_reconciliation,
};
use super::work_schema::{add_runtime_generation, hydrate_sandbox_operation, runtime_generation_matches};

impl MongoSandboxStore {
    /// A commit can take effect before it becomes majority-visible. Wait for a
    /// majority read at or after the operation time of the uncertain response.
    pub(in crate::store) async fn read_sandbox_operation_commit(
        &self,
        session: &ClientSession,
        predicate: Document,
        error: mongodb::error::Error,
    ) -> Result<Document, SandboxStoreError> {
        let unavailable =
            |error: &mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let at = session
            .operation_time()
            .ok_or_else(|| unavailable(&error))?;
        let collection = self.sandboxes.clone();
        let client = self.client.clone();
        let receipt = wait_for_reconciliation("Sandbox lifecycle commit", async move {
            let mut readback = client.start_session().await?;
            readback.advance_operation_time(at);
            collection
                .find_one(predicate)
                .read_concern(ReadConcern::majority())
                .session(&mut readback)
                .await
        })
        .await
        .map_err(SandboxStoreError::Unavailable)?
        .map_err(|error| unavailable(&error))?;
        receipt.ok_or_else(|| unavailable(&error))
    }

    pub(crate) async fn read_admitted_sandbox_operation(
        &self,
        id: &SandboxId,
        shard_id: u16,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if shard_id != layer2_core::sandbox_shard_id(id.as_str()) {
            return Err(SandboxStoreError::Conflict);
        }
        let Some(row) = self.sandboxes.find_one(doc! {
            "_id": id.as_str(),
            "shard_id": i32::from(shard_id),
            "status": { "$in": ["provisioning", "pausing", "reviving", "rotating", "retiring"] },
            "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
            "$or": [
                { "op_retry_at_ms": null },
                { "$expr": { "$lte": ["$op_retry_at_ms", { "$toLong": "$$NOW" }] } },
            ],
        }).read_concern(ReadConcern::majority()).projection(doc! {
            "status": 1,
            "op_lease": 1,
            "op_attempt": 1,
            "owner_epoch": 1,
            "runtime_generation": 1,
            "op_quiescence_target": 1,
        }).await.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))? else {
            return Ok(None);
        };
        let invalid = || SandboxStoreError::Corrupt("invalid admitted Sandbox operation".into());
        let numeric = |field| match row.get(field) {
            Some(Bson::Int32(value)) => u64::try_from(*value).map_err(|_| invalid()),
            Some(Bson::Int64(value)) => u64::try_from(*value).map_err(|_| invalid()),
            _ => Err(invalid()),
        };
        let read_value = |field| row.get(field).cloned().ok_or_else(invalid);
        let attempt = if row.contains_key("op_attempt") {
            u32::try_from(numeric("op_attempt")?).map_err(|_| invalid())?
        } else {
            0
        };
        let lease = bson::deserialize_from_bson::<layer2_core::sandbox::lifecycle::ActiveOpLease>(
            read_value("op_lease")?,
        )
        .map_err(|_| invalid())?;
        if row.get_str("status").map_err(|_| invalid())?
            != persisted_sandbox_status(lease.op_kind)?.as_str()
        {
            return Err(invalid());
        }
        Ok(Some(OperationContext {
            sandbox_id: id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: numeric("owner_epoch")?,
            runtime_generation: numeric("runtime_generation")?,
            attempt,
            quiescence_target: bson::deserialize_from_bson(read_value("op_quiescence_target")?)
                .map_err(|_| invalid())?,
        }))
    }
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
    let invalid = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let mut filter = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "status": status,
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_kind": bson::serialize_to_bson(&ctx.lease.op_kind).map_err(invalid)?,
        "op_lease.op_fence": fence,
        "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_lease.owner_member": &ctx.lease.owner_member,
        "op_lease.phase": bson::serialize_to_bson(&phase).map_err(invalid)?,
        "owner_epoch": epoch,
        "runtime_generation": generation,
        "op_quiescence_target": bson::serialize_to_bson(&ctx.quiescence_target).map_err(invalid)?,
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

pub(super) fn sandbox_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "owner": 1, "name": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_name_live".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "retired_at": Bson::Null })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "origin_launch_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_trigger_launch".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "trigger" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "record.owner": 1, "record.origin.launch_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_record_owner_trigger_launch".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "record.origin.type": "trigger" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "work_pending": 1, "work_ready_at": 1, "work_lease_expires_at": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_due_work".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "status": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_status_updated".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {
                "owner": 1,
                "status": 1,
                "runtime_version": 1,
                "_id": 1,
            })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_operator_inventory".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_page".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "status": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_status_page".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "status": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_maintenance_page".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "origin_operation_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_lifecycle_operation".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "lifecycle" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "record.owner": 1, "record.origin.operation_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_record_owner_lifecycle_operation".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "record.origin.type": "lifecycle" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "retired_at": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_global_live".to_string())
                    .build(),
            )
            .build(),
    ]
}

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    collection
        .create_indexes(sandbox_indexes())
        .await
        .map(|_| ())
        .map_err(|error| layer2_core::StoreError::Unavailable(format!("sandbox indexes: {error}")))
}

pub(super) fn sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
) -> Result<Document, SandboxStoreError> {
    if sandbox.origin.replay_key().is_some() {
        return Err(SandboxStoreError::InvalidTransaction(
            "origin-bound sandboxes require atomic admission",
        ));
    }
    raw_sandbox_document(sandbox, last_seq, Bson::Null, Bson::Null)
}

pub(super) fn admitted_sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    admission_name: &SandboxAdmissionName,
    admission_fingerprint: &str,
) -> Result<Document, SandboxStoreError> {
    if !valid_admission_fingerprint(admission_fingerprint) {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox admission fingerprint is invalid",
        ));
    }
    let (name, fingerprint) = match &sandbox.origin {
        SandboxOrigin::Manual => (Bson::Null, Bson::Null),
        SandboxOrigin::Trigger { .. } | SandboxOrigin::Lifecycle { .. } => {
            SandboxAdmissionReplay::new(
                sandbox.clone(),
                admission_name.clone(),
                admission_fingerprint.to_string(),
            )?;
            (
                record_bson(admission_name).map_err(SandboxStoreError::Corrupt)?,
                Bson::String(admission_fingerprint.to_string()),
            )
        }
    };
    raw_sandbox_document(sandbox, last_seq, name, fingerprint)
}

fn raw_sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    admission_name: Bson,
    admission_fingerprint: Bson,
) -> Result<Document, SandboxStoreError> {
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("sandbox aggregate is invalid: {error}"))
    })?;
    let (origin_type, origin_launch_id, origin_operation_id) = sandbox_origin_fields(sandbox)?;
    let lease_expires_at = sandbox.work.lease.as_ref().map(|lease| &lease.expires_at);
    let mut document = doc! {
        "_id": sandbox.id.as_str(),
        "document_schema_version": super::work_schema::sandbox_version(sandbox),
        "owner": sandbox.owner.as_str(),
        "name": &sandbox.name,
        "origin_type": origin_type,
        "origin_launch_id": origin_launch_id,
        "origin_operation_id": origin_operation_id,
        "admission_name": admission_name,
        "admission_fingerprint": admission_fingerprint,
        "status": record_bson(&sandbox.status).map_err(SandboxStoreError::Corrupt)?,
        "runtime_version": nullable(
            sandbox.runtime.as_ref().map(|runtime| &runtime.runtime_version)
        ),
        "updated_at": &sandbox.updated_at,
        "retired_at": nullable(sandbox.retired_at.as_ref()),
        "purge_after": nullable(sandbox.purge_after.as_ref()),
        "work_pending": sandbox.work.step.is_pending(),
        "work_ready_at": &sandbox.work.ready_at,
        "work_lease_expires_at": nullable(lease_expires_at),
        "revision": signed(sandbox.revision, "sandbox revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "last_seq": signed(last_seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(sandbox).map_err(SandboxStoreError::Corrupt)?,
    };
    add_runtime_generation(sandbox, &mut document)?;
    Ok(document)
}

pub(super) fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
    if super::sandbox_quarantine::contains(document) {
        return Err(SandboxStoreError::Corrupt(
            "retained Sandbox is quarantined".into(),
        ));
    }
    let mut sandbox: Sandbox =
        super::work_schema::read(document).map_err(SandboxStoreError::Corrupt)?;
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("stored sandbox is invalid: {error}"))
    })?;
    let revision =
        signed(sandbox.revision, "sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let status = record_bson(&sandbox.status).map_err(SandboxStoreError::Corrupt)?;
    let runtime_version = nullable(
        sandbox
            .runtime
            .as_ref()
            .map(|runtime| &runtime.runtime_version),
    );
    let (origin_type, origin_launch_id, origin_operation_id) = sandbox_origin_fields(&sandbox)?;
    if !string_field_matches(document, "_id", sandbox.id.as_str())
        || !string_field_matches(document, "owner", sandbox.owner.as_str())
        || !string_field_matches(document, "name", &sandbox.name)
        || !string_field_matches(document, "origin_type", origin_type)
        || document.get("origin_launch_id") != Some(&origin_launch_id)
        || document.get("origin_operation_id").unwrap_or(&Bson::Null) != &origin_operation_id
        || document.get("status") != Some(&status)
        || document.get("runtime_version") != Some(&runtime_version)
        || !runtime_generation_matches(&sandbox, document)?
        || !string_field_matches(document, "updated_at", &sandbox.updated_at)
        || !i64_field_matches(document, "revision", revision)
        || document.get("retired_at") != Some(&nullable(sandbox.retired_at.as_ref()))
        || document.get("purge_after") != Some(&nullable(sandbox.purge_after.as_ref()))
        || document.get_bool("work_pending").ok() != Some(sandbox.work.step.is_pending())
        || !string_field_matches(document, "work_ready_at", &sandbox.work.ready_at)
        || document.get("work_lease_expires_at")
            != Some(&nullable(
                sandbox.work.lease.as_ref().map(|lease| &lease.expires_at),
            ))
    {
        return Err(SandboxStoreError::Corrupt(
            "sandbox query fields disagree with its aggregate".into(),
        ));
    }
    read_admission_replay_metadata(document, &sandbox)?;
    crate::store::legacy_finalization::validate_document(document, &sandbox).map_err(|_| {
        SandboxStoreError::Corrupt("Channel retirement finalization is inconsistent".into())
    })?;
    hydrate_sandbox_operation(&mut sandbox, document)?;
    Ok(sandbox)
}

pub(super) fn read_sandbox_admission_replay(
    document: &Document,
) -> Result<SandboxAdmissionReplay, SandboxStoreError> {
    let sandbox = read_sandbox(document)?;
    read_admission_replay_metadata(document, &sandbox)?.ok_or_else(|| {
        SandboxStoreError::Corrupt("manual sandbox cannot be an origin replay".into())
    })
}

pub(super) fn sandbox_origin_fields(
    sandbox: &Sandbox,
) -> Result<(&'static str, Bson, Bson), SandboxStoreError> {
    match &sandbox.origin {
        SandboxOrigin::Manual => Ok(("manual", Bson::Null, Bson::Null)),
        SandboxOrigin::Trigger { launch_id }
            if !launch_id.trim().is_empty()
                && launch_id.len() <= 128
                && !launch_id.chars().any(char::is_control) =>
        {
            Ok(("trigger", Bson::String(launch_id.clone()), Bson::Null))
        }
        SandboxOrigin::Lifecycle { operation_id }
            if !operation_id.trim().is_empty()
                && operation_id.len() <= 128
                && !operation_id.chars().any(char::is_control) =>
        {
            Ok(("lifecycle", Bson::Null, Bson::String(operation_id.clone())))
        }
        SandboxOrigin::Trigger { .. } | SandboxOrigin::Lifecycle { .. } => Err(
            SandboxStoreError::Corrupt("stored sandbox admission origin is invalid".into()),
        ),
    }
}

fn read_admission_replay_metadata(
    document: &Document,
    sandbox: &Sandbox,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    match (
        &sandbox.origin,
        document.get("admission_name"),
        document.get("admission_fingerprint"),
    ) {
        (SandboxOrigin::Manual, Some(Bson::Null), Some(Bson::Null)) => Ok(None),
        (
            SandboxOrigin::Trigger { .. } | SandboxOrigin::Lifecycle { .. },
            Some(name),
            Some(Bson::String(fingerprint)),
        ) => {
            let decoded =
                mongodb::bson::deserialize_from_bson::<SandboxAdmissionName>(name.clone());
            let name = decoded.map_err(|error| {
                SandboxStoreError::Corrupt(format!("sandbox admission name is invalid: {error}"))
            })?;
            SandboxAdmissionReplay::from_retained(sandbox.clone(), name, fingerprint.clone())
                .map(Some)
        }
        _ => Err(SandboxStoreError::Corrupt(
            "sandbox admission metadata disagrees with its origin".into(),
        )),
    }
}

pub(super) fn sandbox_replacement_fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    if sandbox.retirement_archive_pending() {
        return Err(SandboxStoreError::Conflict);
    }
    let mut fields = raw_sandbox_document(sandbox, 0, Bson::Null, Bson::Null)?;
    fields.remove("_id");
    fields.remove("last_seq");
    fields.remove("admission_name");
    fields.remove("admission_fingerprint");
    Ok(fields)
}

pub(super) mod capacity;
mod failed_admission;
mod implementation;
