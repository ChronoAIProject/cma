//! Transfer a recovered operation back to ordinary exact-claim effect recovery.
use super::*;
use cma_core_store::agent_inspection_park::{
    settlement::{settle_confirmation, ConfirmTransaction},
    InspectionConfirmation,
};
use layer2_core::agent_ownership::execution_owner;

pub(in crate::store) async fn confirm(
    store: &MongoSandboxStore,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
) -> Result<(), SandboxStoreError> {
    if !store.agent_inspection_parking || store.agent_ownership.is_none() {
        return Ok(());
    }
    let Some(confirmation) = store
        .core()
        .inspection_confirmation(claimed, execution_owner().as_ref(), lease, binding)
        .await?
    else {
        return Ok(());
    };
    let mut driver = MongoConfirmDriver {
        store,
        claimed,
        confirmation,
    };
    bounded(settle_confirmation(&mut driver))
        .await
        .map_err(unavailable)
}

struct MongoConfirmDriver<'a> {
    store: &'a MongoSandboxStore,
    claimed: &'a Agent,
    confirmation: InspectionConfirmation,
}

impl ConfirmTransaction for MongoConfirmDriver<'_> {
    type Session = (
        crate::store::transaction_terminal::GuardedSession,
        Option<crate::store::transaction_terminal::AdmittedTransaction>,
    );

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let member = self.store.admitted_owner_member(&self.claimed.id);
        let (mut session, admission) = self
            .store
            .open_admitted_session(member.as_deref(), store_deadline(), "inspection_confirm")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => {
                    mongodb::error::Error::custom("member write admission deadline exceeded")
                }
                AdmittedOpenError::Driver(error) => error,
            })?;
        let started = match &admission {
            Some(admitted) => admitted.scope(start_transaction(&mut session)).await,
            None => start_transaction(&mut session).await,
        };
        if let Err(error) = started {
            if let Some(admitted) = admission {
                admitted.disarm();
            }
            return Err(error);
        }
        Ok((session, admission))
    }

    async fn apply(&mut self, session: &mut Self::Session) -> Result<bool, ApplyError> {
        let (session, admission) = session;
        let run = async {
            self.store
                .fence_agent_effect_transaction(&self.claimed.id, session)
                .await
                .map_err(|error| match error {
                    FenceError::Domain(error) => ApplyError::Domain(error),
                    FenceError::Driver(error) => ApplyError::Driver(error),
                })?;
            self.store
                .core()
                .confirm_inspected_work(&self.confirmation, session)
                .await
        };
        match admission {
            Some(admitted) => admitted.scope(run).await,
            None => run.await,
        }
    }

    async fn abort(&mut self, session: &mut Self::Session) -> Result<(), mongodb::error::Error> {
        let (session, admission) = session;
        let result = match admission.as_ref() {
            Some(admitted) => admitted.scope(session.abort_guarded()).await,
            None => session.abort_guarded().await,
        };
        if let Some(admitted) = admission.take() {
            admitted.disarm();
        }
        result
    }

    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        let (session, admission) = session;
        let outcome = match admission.as_ref() {
            Some(admitted) => admitted.scope(commit_transaction(session)).await,
            None => commit_transaction(session).await,
        };
        if let Some(admitted) = admission.take() {
            admitted.disarm();
        }
        outcome
    }

    async fn confirmed(&mut self) -> Result<bool, SandboxStoreError> {
        self.store
            .core()
            .inspection_confirmed(&self.confirmation)
            .await
    }
}
