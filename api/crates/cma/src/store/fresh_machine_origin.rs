//! Record the provenance of a newly admitted Machine at its first activation.

use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxOrigin, SandboxRuntimeImageOrigin, SandboxStatus,
    SandboxStoreError, SandboxWorkStep,
};
use mongodb::{bson::doc, ClientSession, Database};
use serde::{Deserialize, Serialize};

use super::agent_lifecycle_operations::{LifecycleRecord, COLLECTION};
use super::sandbox_events::TransactionEventError::{self, Domain, Driver};
use super::sandbox_mongo::MongoSandboxStore;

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
) -> mongodb::error::Result<()> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(());
    };
    database
        .collection::<LifecycleRecord>(COLLECTION)
        .update_one(
            doc! {
                "_id": operation_id, "owner": sandbox.owner.as_str(),
                "status": "running", "lease_token": lease, "sandbox_id": null,
                "fresh_machine_origin.state": "admitted",
            },
            doc! {"$set": {"fresh_machine_origin": {
                "state": "bound", "sandbox_id": sandbox.id.as_str(),
            }}},
        )
        .session(&mut *session)
        .await?;
    Ok(())
}

pub(super) async fn activate(
    store: &MongoSandboxStore,
    current: &Sandbox,
    next: &Sandbox,
    event: &SandboxEventKind,
    at: &str,
    session: &mut ClientSession,
) -> Result<Option<Sandbox>, TransactionEventError> {
    if !store.fresh_machine_image_origin_enabled
        || !matches!(
            event,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            }
        )
        || current.status != SandboxStatus::Provisioning
        || current.work.step != SandboxWorkStep::Activate
    {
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
    if !first_activation(current, next, at) {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    super::managed_machine_origin::verify_creation(next, &row).map_err(Domain)?;
    super::native_prepared::verify_machine_origin(store, next, operation_id, session).await?;
    let mut qualified = next.clone();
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
    super::work_schema::floor::retain_managed_machine_origin(store, session)
        .await
        .map_err(Driver)?;
    let consumed = operations
        .update_one(filter, doc! {"$unset": {"fresh_machine_origin": ""}})
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    if consumed.matched_count != 1 {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    Ok(Some(qualified))
}

fn first_activation(current: &Sandbox, next: &Sandbox, at: &str) -> bool {
    if current.lifecycle.operation.is_some()
        || current.lifecycle.runtime_image_origin.is_some()
        || !current.credential.delivered
        || next.work.step
            != if current.credential.source.is_managed() {
                SandboxWorkStep::WaitForCredentialRotation
            } else {
                SandboxWorkStep::None
            }
    {
        return false;
    }
    let Some(lease) = current.work.lease.as_ref() else {
        return false;
    };
    if at >= lease.expires_at.as_str() {
        return false;
    }
    let mut expected = current.clone();
    expected
        .work
        .advance(
            &lease.holder,
            lease.fence,
            next.work.step,
            next.work.ready_at.clone(),
        )
        .is_ok()
        && expected
            .transition(SandboxStatus::Active, at.into(), None)
            .is_ok()
        && expected == *next
}
