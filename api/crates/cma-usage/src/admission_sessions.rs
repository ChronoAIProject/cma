//! Check capacity on the session already holding the shared settings fence.

use crate::admission::{AdmissionCause, AdmissionCeilings};
use crate::admission_count_rules::admission_capacity_count;
use crate::admission_session_rules::{
    session_admission, session_count_plan, SessionAdmission, SessionCount,
};
use cma_sandbox_domain::status::AgentStatus;
use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    ClientSession, Collection,
};
use std::time::Duration;

pub struct SessionRequest<'a> {
    pub owner: &'a SubjectId,
    pub active_turn: bool,
    pub status: AgentStatus,
    pub ceilings: &'a Result<AdmissionCeilings, ()>,
    pub cause: AdmissionCause,
    pub existing_consumer: bool,
}

pub enum SessionAdmissionError {
    Capacity,
    Driver(mongodb::error::Error),
}

#[async_trait::async_trait]
pub trait PublicSessionCohort: Sync {
    async fn is_public(
        &self,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error>;
}

// formal: core — Execute the proved count plan in order on the original MongoDB session. | admission_session_rules::session_count_plan
pub async fn require_sessions(
    agents: &Collection<Document>,
    request: SessionRequest<'_>,
    cohort: &impl PublicSessionCohort,
    session: &mut ClientSession,
) -> Result<(), SessionAdmissionError> {
    let (ceilings, read_public_cohort) = match session_admission(
        request.active_turn,
        request.status,
        request.ceilings,
        request.cause,
        request.existing_consumer,
    ) {
        SessionAdmission::Allow => return Ok(()),
        SessionAdmission::Refuse => return Err(SessionAdmissionError::Capacity),
        SessionAdmission::Check {
            ceilings,
            read_public_cohort,
        } => (ceilings, read_public_cohort),
    };
    let public_cohort = read_public_cohort
        && cohort
            .is_public(request.owner, session)
            .await
            .map_err(SessionAdmissionError::Driver)?;
    for check in session_count_plan(ceilings, request.owner.as_str(), public_cohort) {
        match check {
            SessionCount::Skip => {}
            SessionCount::Refuse => return Err(SessionAdmissionError::Capacity),
            SessionCount::Query {
                owner,
                index,
                limit,
            } => {
                let mut filter = doc! {"status": {"$in": ["working", "waiting_approval"]}};
                if let Some(owner) = owner {
                    filter.insert("owner", owner);
                }
                let observed = agents
                    .count_documents(filter)
                    .hint(Hint::Name(index.into()))
                    .limit(u64::from(limit))
                    .max_time(Duration::from_secs(3))
                    .session(&mut *session)
                    .await
                    .map_err(SessionAdmissionError::Driver)?;
                if admission_capacity_count(observed, limit).saturated {
                    return Err(SessionAdmissionError::Capacity);
                }
            }
        }
    }
    Ok(())
}
