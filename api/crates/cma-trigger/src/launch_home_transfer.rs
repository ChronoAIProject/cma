//! Transfer a fresh Launch's durable home reservation into its Sandbox row.

use cma_kit_mongo::require_version;
use layer2_core::sandbox::{store::SandboxStoreError, SandboxOrigin};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};

use crate::launch_home_transfer_rules::{
    classify_launch_home, launch_home_transfer, pending_launch_home_count,
    require_launch_home_write, LaunchHomeReservation,
};

#[derive(Debug)]
pub enum TransferError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

// formal: blocked — Read the Launch receipt in the caller's MongoDB transaction | blocked | classify_launch_home | launch_home_rules_preserve_owner_and_transfer_order
pub async fn read(
    admissions: &Collection<Document>,
    origin: &SandboxOrigin,
    owner: &SubjectId,
    schema_version: i64,
    receipt_key: fn(&str) -> Document,
    session: &mut ClientSession,
) -> Result<LaunchHomeReservation<String>, TransferError> {
    let SandboxOrigin::Trigger { launch_id } = origin else {
        return Ok(LaunchHomeReservation::Legacy);
    };
    let Some(row) = admissions
        .find_one(receipt_key(launch_id))
        .session(session)
        .await
        .map_err(TransferError::Driver)?
    else {
        return Ok(LaunchHomeReservation::Legacy);
    };
    require_version(&row, schema_version).map_err(|_| refused())?;
    // Exact Sandbox replay precedes this lookup. A consumed receipt without
    // that Sandbox is inconsistent and must never authorize a second home.
    classify_launch_home(
        launch_id.clone(),
        owner.as_str(),
        row.get_str("owner").ok(),
        row.get_str("state").ok(),
    )
    .ok_or_else(refused)
}

// formal: blocked — Update the MongoDB counter and receipt in the caller's transaction | blocked | launch_home_transfer and require_launch_home_write | launch_home_rules_preserve_owner_and_transfer_order
pub async fn complete(
    admissions: &Collection<Document>,
    owner: &SubjectId,
    sandbox: &SandboxId,
    reservation: &LaunchHomeReservation<String>,
    schema_version: i64,
    receipt_key: fn(&str) -> Document,
    session: &mut ClientSession,
) -> Result<(), TransferError> {
    let Some(transfer) = launch_home_transfer(reservation) else {
        return Ok(());
    };
    if transfer.decrement {
        let decremented = admissions.update_one(
            doc! {"_id": {"scope": "global_sandbox_capacity"}, "pending_launch_homes": {"$gte": 1_i64}},
            doc! {"$inc": {"pending_launch_homes": -1_i64}},
        ).session(&mut *session).await.map_err(TransferError::Driver)?;
        require_launch_home_write(decremented.matched_count, refused())?;
    }
    let mut filter = receipt_key(transfer.launch);
    filter.insert("owner", owner.as_str());
    filter.insert("state", transfer.state);
    filter.insert("document_schema_version", schema_version);
    let completed = admissions
        .update_one(
            filter,
            doc! {"$set": {"state": "consumed", "sandbox_id": sandbox.as_str()}},
        )
        .session(session)
        .await
        .map_err(TransferError::Driver)?;
    require_launch_home_write(completed.matched_count, refused())
}

// formal: blocked — Read the existing MongoDB capacity row in the same session | blocked | pending_launch_home_count | launch_home_rules_preserve_owner_and_transfer_order
pub async fn pending<E>(
    admissions: &Collection<Document>,
    decode_pending: fn(Option<&Document>) -> Result<u64, E>,
    session: &mut ClientSession,
) -> Result<u64, TransferError> {
    let row = admissions
        .find_one(doc! {"_id": {"scope": "global_sandbox_capacity"}})
        .session(session)
        .await
        .map_err(TransferError::Driver)?;
    pending_launch_home_count(decode_pending(row.as_ref()), refused())
}

// formal: no decision — Construct the existing capacity refusal.
fn refused() -> TransferError {
    TransferError::Domain(SandboxStoreError::GlobalCapacityReached)
}
