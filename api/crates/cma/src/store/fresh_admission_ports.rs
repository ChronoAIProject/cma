//! Keep the application settings decoders and capacity lookup paths.

use cma_usage::{
    budget::OperatorAdmissionState,
    fresh_admission::{self, FreshAdmissionError, FreshAdmissionPort},
    fresh_admission_rules::FreshHomeRoom,
};
use layer2_core::{admission::AdmissionCeilings, sandbox::store::SandboxStoreError, SubjectId};
use mongodb::{bson::Document, ClientSession, Collection};

struct ApplicationAdmission;

// formal: blocked — Preserve the error tags from the MongoDB admission reader. | unreadable_ceilings_refuse_a_fresh_binding_home_before_the_binding_is_saved
fn admission_error(error: FreshAdmissionError) -> SandboxStoreError {
    match error {
        FreshAdmissionError::ReadUnavailable => {
            SandboxStoreError::Unavailable("admission control read failed".into())
        }
        FreshAdmissionError::Paused => SandboxStoreError::AdmissionPaused,
        FreshAdmissionError::HomeCapacity => SandboxStoreError::GlobalCapacityReached,
    }
}

#[async_trait::async_trait]
impl FreshAdmissionPort for ApplicationAdmission {
    // formal: blocked — Decode the actual MongoDB operator control and pass its existing status to fresh_control_plan. | unreadable_ceilings_close_only_fresh_home_admission
    fn control(&self, settings: &Document) -> OperatorAdmissionState {
        super::admission_control::from_document(settings)
            .map(|control| OperatorAdmissionState::from(control.operator_stop))
            .unwrap_or(OperatorAdmissionState::Unreadable)
    }

    // formal: blocked — Decode the original MongoDB ceilings for the proved fresh_home_capacity rule. | unreadable_ceilings_refuse_a_fresh_binding_home_before_the_binding_is_saved
    fn ceilings(&self, settings: &Document) -> Result<AdmissionCeilings, ()> {
        super::admission_ceilings::from_document(settings)
            .map(|state| state.ceilings)
            .map_err(|_| ())
    }

    // formal: blocked — Obtain the actual MongoDB activation outcome for fresh_home_after_activation. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    async fn activated(
        &self,
        admissions: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<bool, ()> {
        super::registration_capacity::activation::read(admissions, Some(session))
            .await
            .map_err(|_| ())
    }

    // formal: blocked — The original MongoDB room read uses the limit selected by fresh_home_after_activation. | unreadable_ceilings_close_only_fresh_home_admission
    async fn room(
        &self,
        admissions: &Collection<Document>,
        sandboxes: &Collection<Document>,
        owner: &SubjectId,
        limit: u32,
        reserve: u32,
        session: &mut ClientSession,
    ) -> Result<FreshHomeRoom, ()> {
        super::launch_home_capacity::check_room(
            admissions, sandboxes, limit, reserve, owner, session,
        )
        .await
        .map_err(|_| ())
    }
}

// formal: blocked — Preserve the caller's MongoDB session for fresh_control_plan without a new home. | unreadable_ceilings_refuse_a_fresh_binding_home_before_the_binding_is_saved
pub(super) async fn require_fresh(
    settings: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    require_fresh_home(settings, false, session).await
}

// formal: blocked — Apply fresh_control_plan on the original MongoDB session. | unreadable_ceilings_refuse_a_fresh_binding_home_before_the_binding_is_saved
pub(super) async fn require_fresh_home(
    settings: &Collection<Document>,
    creates_home: bool,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    fresh_admission::require_fresh_home(
        settings,
        creates_home,
        Some(session),
        &ApplicationAdmission,
    )
    .await
    .map_err(admission_error)
}

// formal: blocked — Apply fresh_control_plan on the original sessionless MongoDB read. | unreadable_ceilings_refuse_a_fresh_binding_home_before_the_binding_is_saved
pub(super) async fn require_fresh_home_read(
    settings: &Collection<Document>,
    creates_home: bool,
) -> Result<(), SandboxStoreError> {
    fresh_admission::require_fresh_home(settings, creates_home, None, &ApplicationAdmission)
        .await
        .map_err(admission_error)
}

// formal: blocked — Apply the proved fresh_home_after_activation disposition to the existing MongoDB capacity collections. | unreadable_ceilings_close_only_fresh_home_admission
pub(super) async fn require_fresh_lifecycle(
    settings: &Collection<Document>,
    new_home: Option<(&SubjectId, u16)>,
) -> Result<(), SandboxStoreError> {
    fresh_admission::require_fresh_lifecycle(
        settings,
        new_home,
        super::sandbox_mongo::SANDBOX_ADMISSIONS,
        super::sandbox_mongo::SANDBOXES,
        &ApplicationAdmission,
    )
    .await
    .map_err(admission_error)
}
