//! Bind home room checks to the existing application codecs and session.

use cma_usage::{
    home_room::{HomeRoomPort, HomeRoomReads},
    home_room_rules::HomeActivation,
};
use layer2_core::{
    admission::{AdmissionCeilings, CapacityKind},
    SubjectId,
};
use mongodb::{bson::Document, error::Error, ClientSession, Collection};

pub(in crate::store) use cma_usage::fresh_admission_rules::FreshHomeRoom as Room;

pub(in crate::store) struct ApplicationHomeRoom;

#[async_trait::async_trait]
impl HomeRoomPort for ApplicationHomeRoom {
    // formal: blocked — Supply the original BSON capacity fence key to the proved home_room_fence read. | deployment_home_cap_wins_and_admitted_launch_keeps_its_original_rule
    fn fence_key(&self) -> Document {
        super::fence_key()
    }

    // formal: blocked — Decode the original BSON fence before applying home_room_read. | missing_placement_does_not_consume_the_last_home
    fn pending_homes(&self, fence: Option<&Document>) -> Result<u64, ()> {
        super::pending_homes(fence).map_err(|_| ())
    }

    // formal: blocked — Supply the result of the original BSON settings decoder to home_precheck_settings. | unreadable_ceilings_close_only_fresh_home_admission
    fn settings_readable(&self, settings: &Document) -> bool {
        crate::store::settings::read_settings(settings.clone()).is_ok()
    }

    // formal: blocked — Decode the actual BSON ceilings for the proved fresh_home_capacity rule. | unreadable_ceilings_close_only_fresh_home_admission
    fn ceilings(&self, settings: &Document) -> Result<AdmissionCeilings, ()> {
        crate::store::admission_ceilings::from_document(settings)
            .map(|state| state.ceilings)
            .map_err(|_| ())
    }

    // formal: blocked — Use the existing MongoDB cohort read selected by home_cohort_read. | public_home_refusal_preserves_existing_reserve_and_lowering_keeps_rows
    async fn is_public(
        &self,
        admissions: &Collection<Document>,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, Error> {
        crate::store::registration_capacity::is_public(admissions, owner, Some(session)).await
    }

    // formal: blocked — Preserve the MongoDB activation tags and driver error for home_precheck_activation. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    async fn activation(
        &self,
        admissions: &Collection<Document>,
        session: &mut ClientSession,
    ) -> HomeActivation<Error> {
        use crate::store::registration_capacity::activation::{read, Error};
        match read(admissions, Some(session)).await {
            Ok(active) => HomeActivation::Readable(active),
            Err(Error::Unreadable(_)) => HomeActivation::Unreadable,
            Err(Error::Driver(error)) => HomeActivation::Driver(error),
        }
    }
}

// formal: blocked — Apply home_room_fence and its room check on the original MongoDB session and collections. | public_home_refusal_preserves_existing_reserve_and_lowering_keeps_rows
pub(in crate::store) async fn check(
    admissions: &Collection<Document>,
    sandboxes: &Collection<Document>,
    limit: u32,
    reserve: u32,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<Room, Error> {
    HomeRoomReads {
        admissions,
        sandboxes,
        port: &ApplicationHomeRoom,
    }
    .check(limit, reserve, owner, session)
    .await
}

// formal: blocked — Run home_precheck_activation and the early room check on the caller's MongoDB session. | unreadable_ceilings_close_only_fresh_home_admission
pub(in crate::store) async fn precheck_fresh_home(
    settings: &Collection<Document>,
    admissions: &Collection<Document>,
    sandboxes: &Collection<Document>,
    deployment_limit: u16,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<Option<CapacityKind>, Error> {
    HomeRoomReads {
        admissions,
        sandboxes,
        port: &ApplicationHomeRoom,
    }
    .precheck_fresh_home(settings, deployment_limit, owner, session)
    .await
}
