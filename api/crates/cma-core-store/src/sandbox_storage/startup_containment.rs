//! Hold damaged reservations and legacy warm rows while a server starts.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};
use mongodb::Collection;

pub mod rules;
use rules::{legacy_warm_states, reservation_held, ReservationFailure};

/// A malformed reservation is held during startup containment, never reclaimed.
// formal: core — Hold and report a malformed reservation only while containment is on. | sandbox_storage::startup_containment::rules::reservation_held
pub fn hold_corrupt_reservation(
    containment: bool,
    error: &SandboxStoreError,
    report: impl FnOnce(),
) -> bool {
    let held = reservation_held(
        containment,
        match error {
            SandboxStoreError::Corrupt(message) => ReservationFailure::Corrupt(message),
            SandboxStoreError::Unavailable(message) => ReservationFailure::Unavailable(message),
            other => ReservationFailure::Other(other),
        },
    );
    if held {
        report();
    }
    held
}

/// The Warm Pool v2 migration converges every non-terminal legacy warm
/// Sandbox row and refuses one that still owns a runtime or home. Until it
/// has, such a row keeps holding its id so reconciliation never reclaims it.
// formal: core — Check for the original Sandbox ID in either legacy warm state field. | MongoDB driver and BSON query | Render the same checked live-state list in both fields, then report whether the driver found a row. | sandbox_storage::startup_containment::rules::legacy_warm_states
pub async fn legacy_warm_residue(
    warm_sandboxes: &Collection<Document>,
    id: &layer2_core::SandboxId,
) -> Result<bool, SandboxStoreError> {
    let states = legacy_warm_states();
    warm_sandboxes
        .find_one(doc! {
            "_id": id.as_str(),
            "$or": [{"state": {"$in": states}}, {"record.state": {"$in": states}}],
        })
        .projection(doc! {"_id": 1})
        .await
        .map(|row| row.is_some())
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}
