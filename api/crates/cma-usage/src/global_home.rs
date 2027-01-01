//! Authoritative retained-home capacity on the Sandbox admission session.

use std::time::Duration;

use cma_kit_mongo::transactions::is_duplicate_key;
use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    options::Hint,
    ClientSession, Collection,
};

use crate::admission::{AdmissionCause, AdmissionCeilings};
use crate::fresh_admission_rules::{fresh_home_capacity, fresh_room_available};
use crate::global_admission_rules::{
    global_activation, global_activation_read, global_admission_path, global_admission_policy,
    global_legacy_limit, global_pending_read, global_public_cohort_read, GlobalActivation,
    GlobalAdmissionPath, GlobalAdmissionPolicy, GlobalFenceOrder, GlobalReservationKind,
    HomeAdmissionOrigin,
};
use crate::home_room::HomeRoomPort;
use crate::home_room_rules::{
    home_precheck_bound, home_room_count, home_room_fence, home_room_read, HomeRoomFence,
    HomeRoomRead,
};
use crate::launch_home::{self, LaunchHomeError};
use crate::rules::retained_home_limit;

pub enum GlobalHomeError<E> {
    Capacity,
    Driver(Error),
    Retry(Error),
    Receipt(E),
}

#[async_trait::async_trait]
pub trait GlobalHomeReceipts: Sync {
    type Error: Send;
    type Reservation: Send + Sync;

    async fn read(
        &self,
        session: &mut ClientSession,
    ) -> Result<(GlobalReservationKind, Self::Reservation), Self::Error>;

    async fn complete(
        &self,
        reservation: &Self::Reservation,
        session: &mut ClientSession,
    ) -> Result<(), Self::Error>;

    async fn pending(&self, session: &mut ClientSession) -> Result<u64, Self::Error>;
}

pub struct GlobalHomeAdmission<'a> {
    pub owner: &'a SubjectId,
    pub cause: AdmissionCause,
    pub origin: HomeAdmissionOrigin,
    pub bound: bool,
    pub ceilings: &'a Result<AdmissionCeilings, ()>,
}

pub struct GlobalHomeStore<'a, P, R> {
    pub admissions: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub room: &'a P,
    pub receipts: &'a R,
    pub deployment_limit: u16,
    pub schema_version: i64,
}

impl<P: HomeRoomPort, R: GlobalHomeReceipts> GlobalHomeStore<'_, P, R> {
    // formal: core — Apply the proved policy to the actual activation, source, and Launch receipt on the caller's MongoDB session. | global_admission_rules::global_admission_policy
    pub async fn admit(
        &self,
        source: GlobalHomeAdmission<'_>,
        session: &mut ClientSession,
    ) -> Result<(), GlobalHomeError<R::Error>> {
        let capacity = fresh_home_capacity(source.ceilings, self.deployment_limit);
        if !global_activation_read(source.origin, capacity) {
            return Ok(());
        }
        match global_activation(self.room.activation(self.admissions, session).await) {
            GlobalActivation::Legacy => return self.legacy_admit(session).await,
            GlobalActivation::Enforce => {}
            GlobalActivation::Refuse => return Err(GlobalHomeError::Capacity),
            GlobalActivation::Driver(error) => return Err(GlobalHomeError::Driver(error)),
        }

        let (kind, reservation) = self
            .receipts
            .read(session)
            .await
            .map_err(GlobalHomeError::Receipt)?;
        let policy = global_admission_policy(
            source.cause,
            source.origin,
            source.bound,
            kind,
            source.ceilings,
        );
        let bound = match policy {
            GlobalAdmissionPolicy::Operator(ceilings) => home_precheck_bound(fresh_home_capacity(
                &Ok(ceilings.clone()),
                self.deployment_limit,
            )),
            GlobalAdmissionPolicy::Deployment => {
                retained_home_limit(None, self.deployment_limit).map(|limit| (limit, 0))
            }
            GlobalAdmissionPolicy::Refuse => return Err(GlobalHomeError::Capacity),
        };
        let (limit, reserve, fence) = match global_admission_path(bound, kind) {
            GlobalAdmissionPath::Skip => return Ok(()),
            GlobalAdmissionPath::CompleteWithoutCount => {
                self.fence(session).await?;
                return self
                    .receipts
                    .complete(&reservation, session)
                    .await
                    .map_err(GlobalHomeError::Receipt);
            }
            GlobalAdmissionPath::Count {
                limit,
                reserve,
                fence,
            } => (limit, reserve, fence),
        };
        let public = global_public_cohort_read(reserve, source.bound)
            && self
                .room
                .is_public(self.admissions, source.owner, session)
                .await
                .map_err(GlobalHomeError::Driver)?;
        let HomeRoomFence::Read(limit) = home_room_fence(limit, reserve, public) else {
            return Err(GlobalHomeError::Capacity);
        };
        if matches!(fence, GlobalFenceOrder::CompleteBeforeCount) {
            self.fence(session).await?;
            self.receipts
                .complete(&reservation, session)
                .await
                .map_err(GlobalHomeError::Receipt)?;
        }
        let pending = if global_pending_read(source.cause, source.origin, source.bound, kind) {
            self.receipts
                .pending(session)
                .await
                .map_err(GlobalHomeError::Receipt)?
        } else {
            0
        };
        let HomeRoomRead::Count(available) = home_room_read(limit, Ok(pending)) else {
            return Err(GlobalHomeError::Capacity);
        };
        self.require_room(available, session).await?;
        match fence {
            GlobalFenceOrder::CompleteBeforeCount => {}
            GlobalFenceOrder::AfterCount => self.fence(session).await?,
            GlobalFenceOrder::CompleteAfterCount => {
                self.fence(session).await?;
                self.receipts
                    .complete(&reservation, session)
                    .await
                    .map_err(GlobalHomeError::Receipt)?;
            }
        }
        Ok(())
    }

    // formal: core — Apply the original deployment-only bound before taking the MongoDB fence and issuing the legacy count. | global_admission_rules::global_legacy_limit
    async fn legacy_admit(
        &self,
        session: &mut ClientSession,
    ) -> Result<(), GlobalHomeError<R::Error>> {
        let Some(limit) = global_legacy_limit(self.deployment_limit) else {
            return Ok(());
        };
        self.fence(session).await?;
        self.require_room(limit, session).await
    }

    // formal: core — Apply the proved exact full-room comparison to the actual bounded MongoDB count. | home_room_rules::home_room_count
    async fn require_room(
        &self,
        available: u64,
        session: &mut ClientSession,
    ) -> Result<(), GlobalHomeError<R::Error>> {
        let live = self
            .sandboxes
            .count_documents(doc! { "retired_at": Bson::Null })
            .hint(Hint::Name("sandboxes_global_live".into()))
            .limit(available)
            .max_time(Duration::from_secs(3))
            .session(session)
            .await
            .map_err(GlobalHomeError::Driver)?;
        if !fresh_room_available(home_room_count(live, available)) {
            tracing::info!(
                outcome = "global_capacity_refused",
                "sandbox admission refused"
            );
            return Err(GlobalHomeError::Capacity);
        }
        Ok(())
    }

    // formal: blocked — Write the original MongoDB fence for the order selected by global_admission_path. | shared_fence_update_keeps_the_existing_bson
    async fn fence(&self, session: &mut ClientSession) -> Result<(), GlobalHomeError<R::Error>> {
        launch_home::fence(self.admissions, self.schema_version, session)
            .await
            .map_err(fence_error)
    }
}

// formal: blocked — Preserve the actual MongoDB error and retry only when the proved duplicate_key rule accepts its source and code. | only_a_duplicate_key_retries_the_global_fence
fn fence_error<E>(error: LaunchHomeError) -> GlobalHomeError<E> {
    match error {
        LaunchHomeError::Driver(error) if is_duplicate_key(&error) => GlobalHomeError::Retry(error),
        LaunchHomeError::Driver(error) => GlobalHomeError::Driver(error),
        LaunchHomeError::Capacity => GlobalHomeError::Capacity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson;
    use mongodb::error::{ErrorKind, WriteFailure};

    #[test]
    fn only_a_duplicate_key_retries_the_global_fence() {
        let rejected = |code| doc! {"code": code, "codeName": "Synthetic", "errmsg": "fixture"};
        let duplicate = bson::deserialize_from_document(rejected(11_000)).unwrap();
        let write = bson::deserialize_from_document(rejected(11_000)).unwrap();
        let other = bson::deserialize_from_document(rejected(11_001)).unwrap();
        let concern = bson::deserialize_from_document(rejected(11_000)).unwrap();
        for (kind, retry) in [
            (ErrorKind::Command(duplicate), true),
            (ErrorKind::Write(WriteFailure::WriteError(write)), true),
            (ErrorKind::Command(other), false),
            (
                ErrorKind::Write(WriteFailure::WriteConcernError(concern)),
                false,
            ),
        ] {
            assert_eq!(
                matches!(
                    fence_error::<()>(LaunchHomeError::Driver(kind.into())),
                    GlobalHomeError::Retry(_)
                ),
                retry
            );
        }
    }
}
