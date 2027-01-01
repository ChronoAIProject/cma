//! Check fresh operation admission against the original settings and capacity reads.

use crate::admission::AdmissionCeilings;
use crate::budget::OperatorAdmissionState;
use crate::fresh_admission_rules::{
    fresh_control_plan, fresh_home_after_activation, fresh_home_capacity,
    fresh_home_needs_activation, fresh_room_available, FreshControlPlan, FreshHomePlan,
    FreshHomeRoom,
};
use cma_kit_mongo::majority_collection;
use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub enum FreshAdmissionError {
    ReadUnavailable,
    Paused,
    HomeCapacity,
}

#[async_trait::async_trait]
pub trait FreshAdmissionPort: Sync {
    fn control(&self, settings: &Document) -> OperatorAdmissionState;
    fn ceilings(&self, settings: &Document) -> Result<AdmissionCeilings, ()>;

    async fn activated(
        &self,
        admissions: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<bool, ()>;

    async fn room(
        &self,
        admissions: &Collection<Document>,
        sandboxes: &Collection<Document>,
        owner: &SubjectId,
        limit: u32,
        reserve: u32,
        session: &mut ClientSession,
    ) -> Result<FreshHomeRoom, ()>;
}

// formal: core — Read settings on the supplied MongoDB session and apply the proved operator and home policy sequence. | fresh_admission_rules::fresh_control_plan
pub async fn require_fresh_home(
    settings: &Collection<Document>,
    creates_home: bool,
    session: Option<&mut ClientSession>,
    port: &impl FreshAdmissionPort,
) -> Result<(), FreshAdmissionError> {
    let read = settings.find_one(doc! {"_id": "platform"});
    let document = match session {
        Some(session) => read.session(session).await,
        None => read.await,
    }
    .map_err(|_| FreshAdmissionError::ReadUnavailable)?;
    let control = document
        .as_ref()
        .map(|document| port.control(document).is_open());
    match fresh_control_plan(control, creates_home) {
        FreshControlPlan::Allow => Ok(()),
        FreshControlPlan::Paused => Err(FreshAdmissionError::Paused),
        FreshControlPlan::ReadCeilings => {
            if let Some(document) = document.as_ref() {
                port.ceilings(document)
                    .map_err(|_| FreshAdmissionError::HomeCapacity)?;
            }
            Ok(())
        }
    }
}

// formal: core — Apply the proved activation result before the original same-session room read. | fresh_admission_rules::fresh_home_after_activation
pub async fn require_fresh_lifecycle(
    settings: &Collection<Document>,
    new_home: Option<(&SubjectId, u16)>,
    admissions_collection: &str,
    sandboxes_collection: &str,
    port: &impl FreshAdmissionPort,
) -> Result<(), FreshAdmissionError> {
    let document = settings
        .find_one(doc! {"_id": "platform"})
        .await
        .map_err(|_| FreshAdmissionError::ReadUnavailable)?;
    let control = document
        .as_ref()
        .map(|document| port.control(document).is_open());
    if matches!(fresh_control_plan(control, false), FreshControlPlan::Paused) {
        return Err(FreshAdmissionError::Paused);
    }
    let Some((owner, deployment_limit)) = new_home else {
        return Ok(());
    };
    let ceilings = document.as_ref().map_or_else(
        || Ok(AdmissionCeilings::default()),
        |document| port.ceilings(document),
    );
    let capacity = fresh_home_capacity(&ceilings, deployment_limit);
    if !fresh_home_needs_activation(capacity) {
        return Ok(());
    }

    let database = settings.client().database(&settings.namespace().db);
    let admissions = majority_collection(&database, admissions_collection);
    let mut session = settings
        .client()
        .start_session()
        .await
        .map_err(|_| FreshAdmissionError::HomeCapacity)?;
    let active = port
        .activated(&admissions, &mut session)
        .await
        .map_err(|_| FreshAdmissionError::HomeCapacity)?;
    match fresh_home_after_activation(capacity, active) {
        FreshHomePlan::Allow => Ok(()),
        FreshHomePlan::Refuse => Err(FreshAdmissionError::HomeCapacity),
        FreshHomePlan::CheckRoom { limit, reserve } => {
            let sandboxes = majority_collection(&database, sandboxes_collection);
            let room = port
                .room(&admissions, &sandboxes, owner, limit, reserve, &mut session)
                .await
                .map_err(|_| FreshAdmissionError::HomeCapacity)?;
            if fresh_room_available(room) {
                Ok(())
            } else {
                Err(FreshAdmissionError::HomeCapacity)
            }
        }
    }
}
