//! Reserve and release retained Launch homes under the shared transaction fence.

use crate::admission::AdmissionCeilings;
use crate::fresh_admission_rules::{
    fresh_home_capacity, fresh_home_needs_activation, fresh_room_available,
};
use crate::home_room::{HomeRoomPort, HomeRoomReads};
use crate::launch_home_rules::{
    launch_home_can_decrement, launch_home_read_receipt, launch_home_release,
    launch_home_reservation, pending_home_field, LaunchHomeRelease, LaunchHomeReservation,
    PendingHomeError, PendingHomeField,
};
use crate::usage_store_rules::usage_replace_applied;
use cma_kit_mongo::require_version;
use cma_types::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

pub enum LaunchHomeError {
    Capacity,
    Driver(mongodb::error::Error),
}

pub struct LaunchHomeSource<'a> {
    pub key: &'a str,
    pub owner: &'a SubjectId,
    pub reused: bool,
}

// formal: blocked — Construct the original MongoDB receipt key consumed by launch_home_release. | launch_home::reservation_keys_keep_the_existing_bson
pub fn receipt_key(launch: &str) -> Document {
    doc! {"_id": {"scope": "launch_home_capacity", "launch": launch}}
}

// formal: blocked — Construct the original BSON shared capacity fence used by the proved home_room_fence read plan. | launch_home::reservation_keys_keep_the_existing_bson
pub fn fence_key() -> Document {
    doc! {"_id": {"scope": "global_sandbox_capacity"}}
}

// formal: core — Apply pending_home_field to the original BSON counter and preserve the schema error. | launch_home_rules::pending_home_field
pub fn pending_homes(document: Option<&Document>, schema_version: i64) -> Result<u64, StoreError> {
    let field = match document {
        None => PendingHomeField::Missing,
        Some(document) => {
            require_version(document, schema_version).map_err(StoreError::Malformed)?;
            match document.get("pending_launch_homes") {
                None => PendingHomeField::Missing,
                Some(Bson::Int32(count)) => PendingHomeField::Integer(i64::from(*count)),
                Some(Bson::Int64(count)) => PendingHomeField::Integer(*count),
                Some(_) => PendingHomeField::InvalidType,
            }
        }
    };
    pending_home_field(field).map_err(|reason| match reason {
        PendingHomeError::InvalidType => StoreError::Malformed("invalid pending home count".into()),
        PendingHomeError::Negative => StoreError::Malformed("negative pending home count".into()),
    })
}

// formal: core — Apply launch_home_reservation to the original MongoDB activation and retain reserve, fence, and receipt order. | launch_home_rules::launch_home_reservation
pub async fn reserve(
    reads: &HomeRoomReads<'_, impl HomeRoomPort>,
    deployment_limit: u16,
    ceilings: &Result<AdmissionCeilings, ()>,
    launch: LaunchHomeSource<'_>,
    schema_version: i64,
    session: &mut ClientSession,
) -> Result<bool, LaunchHomeError> {
    let capacity = fresh_home_capacity(ceilings, deployment_limit);
    if !fresh_home_needs_activation(capacity) {
        return Ok(false);
    }
    let activation = reads.port.activation(reads.admissions, session).await;
    let receipt_state = match launch_home_reservation(capacity, activation, launch.reused) {
        LaunchHomeReservation::Skip => return Ok(false),
        LaunchHomeReservation::Refused => return Err(LaunchHomeError::Capacity),
        LaunchHomeReservation::Driver(error) => return Err(LaunchHomeError::Driver(error)),
        LaunchHomeReservation::ReusedReceipt { state } => state,
        LaunchHomeReservation::NewReceipt {
            limit,
            reserve,
            state,
        } => {
            let room = reads
                .check(limit, reserve, launch.owner, session)
                .await
                .map_err(LaunchHomeError::Driver)?;
            if !fresh_room_available(room) {
                return Err(LaunchHomeError::Capacity);
            }
            fence(reads.admissions, schema_version, session).await?;
            reads
                .admissions
                .update_one(fence_key(), doc! {"$inc": {"pending_launch_homes": 1_i64}})
                .session(&mut *session)
                .await
                .map_err(LaunchHomeError::Driver)?;
            state
        }
    };
    let mut receipt = receipt_key(launch.key);
    receipt.insert("document_schema_version", schema_version);
    receipt.insert("owner", launch.owner.as_str());
    receipt.insert("state", receipt_state);
    reads
        .admissions
        .insert_one(receipt)
        .session(session)
        .await
        .map_err(LaunchHomeError::Driver)?;
    Ok(true)
}

// formal: core — Apply the proved receipt owner and state decision before any MongoDB decrement or update. | launch_home_rules::launch_home_release
pub async fn release(
    admissions: &Collection<Document>,
    launch: LaunchHomeSource<'_>,
    terminal: bool,
    schema_version: i64,
    session: &mut ClientSession,
) -> Result<(), LaunchHomeError> {
    if !launch_home_read_receipt(terminal, launch.reused) {
        return Ok(());
    }
    let row = admissions
        .find_one(receipt_key(launch.key))
        .session(&mut *session)
        .await
        .map_err(LaunchHomeError::Driver)?
        .ok_or(LaunchHomeError::Capacity)?;
    require_version(&row, schema_version).map_err(|_| LaunchHomeError::Capacity)?;
    let (state, next, decrement_pending) = match launch_home_release(
        launch.owner.as_str(),
        row.get_str("owner").ok(),
        row.get_str("state").ok(),
        terminal,
    ) {
        LaunchHomeRelease::Skip => return Ok(()),
        LaunchHomeRelease::Refused => return Err(LaunchHomeError::Capacity),
        LaunchHomeRelease::Update {
            state,
            next,
            decrement_pending,
        } => (state, next, decrement_pending),
    };
    fence(admissions, schema_version, session).await?;
    if decrement_pending {
        let counter = admissions
            .find_one(fence_key())
            .session(&mut *session)
            .await
            .map_err(LaunchHomeError::Driver)?;
        let pending = pending_homes(counter.as_ref(), schema_version)
            .map_err(|_| LaunchHomeError::Capacity)?;
        if !launch_home_can_decrement(pending) {
            return Err(LaunchHomeError::Capacity);
        }
        let mut filter = fence_key();
        filter.insert("pending_launch_homes", doc! {"$gte": 1_i64});
        let result = admissions
            .update_one(filter, doc! {"$inc": {"pending_launch_homes": -1_i64}})
            .session(&mut *session)
            .await
            .map_err(LaunchHomeError::Driver)?;
        if !usage_replace_applied(result.matched_count) {
            return Err(LaunchHomeError::Capacity);
        }
    }
    let mut filter = receipt_key(launch.key);
    filter.insert("state", state);
    let result = admissions
        .update_one(filter, doc! {"$set": {"state": next}})
        .session(session)
        .await
        .map_err(LaunchHomeError::Driver)?;
    if !usage_replace_applied(result.matched_count) {
        return Err(LaunchHomeError::Capacity);
    }
    Ok(())
}

// formal: blocked — Update the original shared MongoDB fence on the session selected by launch_home_release or launch_home_reservation. | shared_fence_update_keeps_the_existing_bson
pub async fn fence(
    admissions: &Collection<Document>,
    schema_version: i64,
    session: &mut ClientSession,
) -> Result<(), LaunchHomeError> {
    admissions
        .update_one(fence_key(), fence_update(schema_version))
        .upsert(true)
        .session(session)
        .await
        .map_err(LaunchHomeError::Driver)?;
    Ok(())
}

// formal: blocked — Encode the MongoDB shared-fence update used after launch_home_release or launch_home_reservation. | shared_fence_update_keeps_the_existing_bson
fn fence_update(schema_version: i64) -> Document {
    doc! {
        "$inc": {"fence": 1_i64},
        "$setOnInsert": {"document_schema_version": schema_version},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_fence_update_keeps_the_existing_bson() {
        assert_eq!(
            fence_key(),
            doc! {"_id": {"scope": "global_sandbox_capacity"}},
        );
        assert_eq!(
            fence_update(7),
            doc! {
                "$inc": {"fence": 1_i64},
                "$setOnInsert": {"document_schema_version": 7_i64},
            },
        );
    }
}
