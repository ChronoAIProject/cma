//! Record the provenance of a newly admitted Machine at its first activation.

use cma_core_store::{
    agent_lifecycle_operations::claims::owned_claim,
    guarded::{
        side_write_with_generation_where, GuardedWriteError, RuntimeGenerationField,
        TransitionOutcome,
    },
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Sandbox, SandboxOrigin, SandboxRuntimeImageOrigin, SandboxStatus, SandboxStoreError,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::{ClientSession, Database};
use serde::{Deserialize, Serialize};

use super::agent_lifecycle_operations::{LifecycleRecord, COLLECTION};
use super::sandbox_events::TransactionEventError::{self, Domain, Driver};
use super::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(super) enum Admission {
    Admitted,
    Bound { sandbox_id: String },
}

pub(super) async fn bind(
    database: &Database,
    sandbox: &Sandbox,
    lease: &str,
    session: &mut ClientSession,
) -> Result<(), TransactionEventError> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(());
    };
    let operations = database.collection::<Document>(COLLECTION);
    let mut claim = owned_claim(
        super::creation_outcomes::publication::live_claim(operation_id, lease),
        sandbox.owner.as_str(),
    );
    let row = operations
        .find_one(claim.clone())
        .projection(doc! { "fresh_machine_origin": 1 })
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .ok_or(Domain(SandboxStoreError::Conflict))?;
    let Some(marker) = row.get("fresh_machine_origin") else {
        return Ok(());
    };
    let marker: Admission = mongodb::bson::deserialize_from_bson(marker.clone())
        .map_err(|error| corrupt(error.to_string()))?;
    match marker {
        Admission::Bound { sandbox_id } if sandbox_id == sandbox.id.as_str() => return Ok(()),
        Admission::Bound { .. } => return Err(Domain(SandboxStoreError::Conflict)),
        Admission::Admitted => {}
    }
    claim.extend(doc! { "sandbox_id": Bson::Null, "fresh_machine_origin.state": "admitted" });
    let result = operations
        .update_one(
            claim,
            doc! {"$set": {"fresh_machine_origin": {
                "state": "bound", "sandbox_id": sandbox.id.as_str(),
            }}},
        )
        .session(session)
        .await
        .map_err(Driver)?;
    if result.matched_count == 1 {
        Ok(())
    } else {
        Err(Domain(SandboxStoreError::Conflict))
    }
}

/// Attach original Machine evidence after the same transaction stages the
/// numbered create's Active successor. The caller owns commit reconciliation.
/// `current` carries the custody from before the runtime effect and `lease`
/// the custody at Phase C entry. Renewal may extend either expiry.
pub(in crate::store) async fn activate(
    store: &MongoSandboxStore,
    current: &Sandbox,
    activated: &Sandbox,
    lease: &ActiveOpLease,
    session: &mut ClientSession,
) -> Result<Option<Sandbox>, TransactionEventError> {
    if !store.fresh_machine_image_origin_enabled {
        return Ok(None);
    }
    let SandboxOrigin::Lifecycle { operation_id } = &current.origin else {
        return Ok(None);
    };
    let operations = store
        .sandboxes
        .client()
        .database(&store.sandboxes.namespace().db)
        .collection::<LifecycleRecord>(COLLECTION);
    let filter = doc! {
        "_id": operation_id, "owner": current.owner.as_str(),
        "fresh_machine_origin.state": "bound",
        "fresh_machine_origin.sandbox_id": current.id.as_str(),
    };
    let Some(row) = operations
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(Driver)?
    else {
        return Ok(None);
    };
    if current.status != SandboxStatus::Provisioning
        || activated.status != SandboxStatus::Active
        || !current
            .operation_lease()
            .is_some_and(|earlier| lease.renews(earlier))
        || current.revision.checked_add(1) != Some(activated.revision)
        || current.id != activated.id
        || current.owner != activated.owner
        || current.origin != activated.origin
        || current.profile != activated.profile
        || current.lifecycle.runtime_image_origin.is_some()
        || activated.lifecycle.runtime_image_origin.is_some()
        || !activated.credential.delivered
        || !matches!(
            lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        || lease.phase != OpExecPhase::Executing
    {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    super::managed_machine_origin::verify_creation(activated, &row).map_err(Domain)?;
    if lease.op_kind == MajorOpKind::ClaimPreparedSandbox
        && store
            .native_prepared
            .find_one(doc! { "_id": activated.id.as_str() })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .is_none()
    {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    super::native_prepared::verify_machine_origin(store, activated, operation_id, session).await?;
    let mut qualified = activated.clone();
    qualified.hydrate_operation_lease(Some(lease.clone()));
    qualified.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    qualified
        .validate()
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if !qualified.supports_retained_runtime_update()
        || !qualified.managed_desktop_runtime_confirmed()
    {
        return Err(Domain(SandboxStoreError::InvalidTransaction(
            "first Machine activation lacks retained runtime evidence",
        )));
    }
    let generation = activated
        .runtime
        .as_ref()
        .and_then(|binding| binding.provision_generation)
        .filter(|generation| *generation > 0)
        .ok_or(Domain(SandboxStoreError::Conflict))?;
    let revision = signed(activated.revision, "Machine activation revision").map_err(corrupt)?;
    let origin = record_bson(&SandboxRuntimeImageOrigin::ManagedMachine).map_err(corrupt)?;
    let mut predicate = doc! {
        "status": "active", "record.status": "active",
        "owner": activated.owner.as_str(), "record.owner": activated.owner.as_str(),
        "revision": revision, "record.revision": revision,
        "record.lifecycle.runtime_image_origin": Bson::Null,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": {"$and": [
            {"$lt":[{"$toLong":"$$NOW"},"$op_lease.lease_until_ms"]},
            {"$lt":[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]},
        ]},
    };
    predicate.extend(custody_lineage(lease).map_err(corrupt)?);
    let outcome = side_write_with_generation_where(
        &store.sandboxes,
        session,
        activated.id.as_str(),
        RuntimeGenerationField::SandboxProvision,
        generation,
        predicate,
        doc! { "$set": {
            "document_schema_version": super::work_schema::MANAGED_MACHINE_ORIGIN_VERSION,
            "record.lifecycle.runtime_image_origin": origin,
        } },
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => Driver(error),
        GuardedWriteError::Invalid(reason) => corrupt(reason),
    })?;
    if outcome != TransitionOutcome::Applied {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    super::work_schema::floor::retain_managed_machine_origin(store, session)
        .await
        .map_err(Driver)?;
    let consumed = operations
        .update_one(
            doc! { "$and": [filter, row.claim_snapshot_filter()] },
            doc! {"$unset": {"fresh_machine_origin": ""}},
        )
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    if consumed.matched_count != 1 {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    Ok(Some(qualified))
}

/// Pin every custody field except the expiry, which must not move backward.
/// Renewal can extend the stored expiry after the caller read it, and never
/// changes who can publish.
fn custody_lineage(lease: &ActiveOpLease) -> Result<Document, String> {
    let Bson::Document(fields) = record_bson(lease)? else {
        return Err("operation lease is not a document".into());
    };
    let mut lineage = doc! {
        "op_lease.admitted_fence": {"$exists": false},
        "op_lease.lease_until_ms": {"$gte": lease.lease_until_ms},
    };
    for (field, value) in fields {
        if field != "lease_until_ms" {
            lineage.insert(format!("op_lease.{field}"), value);
        }
    }
    Ok(lineage)
}

fn corrupt(reason: String) -> TransactionEventError {
    Domain(SandboxStoreError::Corrupt(reason))
}
