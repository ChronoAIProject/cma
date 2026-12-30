//! Legacy entry point for preparation leases with the existing budgeted gate read.
use super::*;
use crate::store::agent_log_segments::{
    publication::PublicationIdentity, writer_admission::Admission,
};
use cma_core_store::agent_log_storage::rollout_slots::{
    claim_preparation_slot, preparation_gate, PreparationPermit, PreparationPermitError,
};
use mongodb::bson::DateTime;

#[cfg(test)]
pub(super) use cma_core_store::agent_log_storage::rollout_policy::validate_slots as validate;
pub(in crate::store) use cma_core_store::agent_log_storage::rollout_slots::Slot;

pub(in crate::store) async fn claim(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    admission: &Admission,
    now: DateTime,
    session: &mut ClientSession,
) -> Result<Option<Permit>, TransactionLogError> {
    admission.permits(agent, operation, admission.kind)?;
    let Some(name) = preparation_gate(admission.kind) else {
        return Ok(None);
    };
    let gate = read(database, name, session).await?.ok_or_else(invalid)?;
    claim_preparation_slot(database, gate, admission, operation, now, session)
        .await
        .map(|permit| Some(Permit(permit)))
        .map_err(permit_error)
}

#[derive(Debug, Clone)]
pub(in crate::store) struct Permit(PreparationPermit);

impl Permit {
    pub(in crate::store) fn validate_admission(
        &self,
        admission: &Admission,
    ) -> Result<(), SandboxStoreError> {
        self.0.validate_admission(admission)
    }

    pub fn fence(&self) -> i64 {
        self.0.fence()
    }

    pub async fn renew(
        &self,
        database: &Database,
        now: DateTime,
        session: &mut ClientSession,
    ) -> Result<Self, TransactionLogError> {
        self.0
            .renew(database, now, session)
            .await
            .map(Self)
            .map_err(permit_error)
    }

    pub async fn consume(
        &self,
        database: &Database,
        admission: &Admission,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        self.0
            .consume(database, admission, session)
            .await
            .map_err(permit_error)
    }
}

fn permit_error(error: PreparationPermitError) -> TransactionLogError {
    match error {
        PreparationPermitError::Domain(error) => TransactionLogError::Domain(error),
        PreparationPermitError::Driver(error) => TransactionLogError::Driver(error),
    }
}
