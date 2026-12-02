//! Child retirement writes in the transaction that owns the parent seal.
use super::TransactionScope;
use crate::store::{
    agent_commands::{
        records::{CommandCutoff, CommandSettlementTarget, Interrupted},
        ApplyError as CommandError,
    },
    agent_log_segments::conversation::RetirementPublication,
    sandbox_transactions::ApplyError,
    MongoSandboxStore,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, SandboxEventKind};
use mongodb::bson::Document;

impl TransactionScope<'_> {
    pub(in crate::store) async fn publish_legacy_retirement(
        &mut self,
        store: &MongoSandboxStore,
        row: &Document,
        retirement: RetirementPublication<'_>,
    ) -> Result<(u64, u64), ApplyError> {
        crate::store::native_retirement_action::publish_legacy_agent_retirement(
            store,
            self.session,
            row,
            retirement,
        )
        .await
    }

    /// Settle commands and child custody before publishing the Sandbox event.
    pub(in crate::store) async fn settle_retired_agent(
        &mut self,
        store: &MongoSandboxStore,
        target: CommandSettlementTarget<'_>,
        cutoff: CommandCutoff<'_>,
        next: &Agent,
        lease: &Document,
    ) -> Result<(), ApplyError> {
        let agent = target.previous_agent;
        let fence = target.op_fence;
        let at = cutoff.at;
        if next.id != agent.id || next.conversation.last_seq != cutoff.event_cursor {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        store
            .settle_unfinished(self.session, target, cutoff, Interrupted)
            .await
            .map_err(|error| match error {
                CommandError::Driver(error) => ApplyError::Driver(error),
                CommandError::Domain(error) => {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                }
            })?;
        crate::store::native_retirement_action::record_agent_retirement_settlement(
            store,
            self.session,
            next,
            lease,
            fence,
        )
        .await?;
        crate::store::sandbox_events::append_in_transaction(
            store,
            self.session,
            &agent.sandbox_id,
            at.into(),
            SandboxEventKind::AgentDeleted {
                agent_id: agent.id.clone(),
            },
        )
        .await?;
        Ok(())
    }
}
