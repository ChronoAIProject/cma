//! Bind Usage's global-home admission to the original Sandbox and Launch inputs.

use super::{
    doc, AdmissionError, MongoSandboxStore, SandboxAdmission, SandboxOrigin, SandboxStoreError,
    DOCUMENT_SCHEMA_VERSION,
};
use cma_usage::{
    global_admission_rules::{GlobalReservationKind, HomeAdmissionOrigin},
    global_home::{GlobalHomeAdmission, GlobalHomeError, GlobalHomeReceipts, GlobalHomeStore},
};
use layer2_core::admission::AdmissionCeilings;
use mongodb::ClientSession;

#[path = "global/launches.rs"]
mod launches;

impl MongoSandboxStore {
    /// Zero leaves operator policy as the only retained-home ceiling. Enable a
    /// deployment hard cap only after every writer implements the shared fence.
    // formal: no decision — Assign the caller's deployment limit to the store.
    pub(crate) fn with_global_sandbox_limit(mut self, limit: u16) -> Self {
        self.global_sandbox_limit = limit;
        self
    }
}

struct LaunchReceipts<'a> {
    store: &'a MongoSandboxStore,
    admission: &'a SandboxAdmission,
}

#[async_trait::async_trait]
impl GlobalHomeReceipts for LaunchReceipts<'_> {
    type Error = AdmissionError;
    type Reservation = launches::Reservation;

    // formal: blocked — Use the original MongoDB receipt reader and give global_admission_policy the reservation tag it actually returned. | pending_launch_homes_block_ordinary_creates_and_transfer_once_after_lowering
    async fn read(
        &self,
        session: &mut ClientSession,
    ) -> Result<(GlobalReservationKind, Self::Reservation), Self::Error> {
        let reservation = launches::read(self.store, self.admission, session).await?;
        let kind = match &reservation {
            launches::Reservation::Legacy => GlobalReservationKind::Legacy,
            launches::Reservation::Reserved(_) => GlobalReservationKind::Reserved,
            launches::Reservation::Reused(_) => GlobalReservationKind::Reused,
        };
        Ok((kind, reservation))
    }

    // formal: blocked — Apply the completion selected by global_admission_path using the original MongoDB receipt and Sandbox. | pending_launch_homes_block_ordinary_creates_and_transfer_once_after_lowering
    async fn complete(
        &self,
        reservation: &Self::Reservation,
        session: &mut ClientSession,
    ) -> Result<(), Self::Error> {
        launches::complete(self.store, self.admission, reservation, session).await
    }

    // formal: blocked — Read the original MongoDB pending count selected by global_pending_read. | reused_launch_replacement_obeys_capacity_and_failed_transfer_retains_reservation
    async fn pending(&self, session: &mut ClientSession) -> Result<u64, Self::Error> {
        launches::pending(self.store, session).await
    }
}

// formal: blocked — Project the original admission and translate Usage's result on the same MongoDB session used by global_admission_policy. | different_owners_and_store_handles_cannot_overshoot_global_capacity
pub(super) async fn admit(
    store: &MongoSandboxStore,
    admission: &SandboxAdmission,
    ceilings: &Result<AdmissionCeilings, ()>,
    session: &mut ClientSession,
) -> Result<(), AdmissionError> {
    let origin = match &admission.sandbox.origin {
        SandboxOrigin::Trigger { .. } => HomeAdmissionOrigin::Trigger,
        SandboxOrigin::Lifecycle { .. } => HomeAdmissionOrigin::Lifecycle,
        SandboxOrigin::Manual => HomeAdmissionOrigin::Manual,
    };
    GlobalHomeStore {
        admissions: &store.sandbox_admissions,
        sandboxes: &store.sandboxes,
        room: &crate::store::launch_home_capacity::ApplicationHomeRoom,
        receipts: &LaunchReceipts { store, admission },
        deployment_limit: store.global_sandbox_limit,
        schema_version: DOCUMENT_SCHEMA_VERSION,
    }
    .admit(
        GlobalHomeAdmission {
            owner: &admission.sandbox.owner,
            cause: admission.admission_cause(),
            origin,
            bound: admission.binding.is_some(),
            ceilings,
        },
        session,
    )
    .await
    .map_err(|error| match error {
        GlobalHomeError::Capacity => {
            AdmissionError::Domain(SandboxStoreError::GlobalCapacityReached)
        }
        GlobalHomeError::Driver(error) => AdmissionError::Driver(error),
        GlobalHomeError::Retry(error) => AdmissionError::Retry(error),
        GlobalHomeError::Receipt(error) => error,
    })
}
