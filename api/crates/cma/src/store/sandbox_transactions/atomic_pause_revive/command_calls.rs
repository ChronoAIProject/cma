//! The command writes that belong to the transaction of a published Revive.

use cma_core_store::sandbox_transactions::revive_command_settlement::{
    PublishedRevive, RevivedCommandWrites,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::AgentId;
use mongodb::bson::Document;
use mongodb::ClientSession;

use crate::store::agent_commands;
use crate::store::agent_commands::binding::{
    domain_error, CommandReviveOperation, ReviveSettlement, ReviveTriggerOutcome,
};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;

impl RevivedCommandWrites for MongoSandboxStore {
    fn settle_trigger<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        parent: &'a Document,
        published_at: &'a str,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            self.settle_revive_trigger(
                session,
                command_revive(revive),
                parent,
                ReviveTriggerOutcome::Published(published_at),
            )
            .await
            .map_err(command_apply_error)
        })
    }

    fn settle_agent<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        agent: &'a AgentId,
        failure: Option<CommandFailure>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            self.settle_revive(
                session,
                command_revive(revive),
                agent,
                SandboxStatus::Active,
                agent_settlement(failure),
            )
            .await
            .map(|_| ())
            .map_err(command_apply_error)
        })
    }
}

/// An Agent that came back takes its commands again. The failure of any other settles them.
fn agent_settlement(failure: Option<CommandFailure>) -> ReviveSettlement {
    match failure {
        None => ReviveSettlement::Runnable,
        Some(failure) => ReviveSettlement::Failed(failure),
    }
}

pub(super) fn command_revive(revive: PublishedRevive<'_>) -> CommandReviveOperation<'_> {
    CommandReviveOperation {
        sandbox_id: revive.sandbox_id,
        op_id: revive.op_id,
        op_fence: revive.op_fence,
    }
}

/// A driver error stays one, so that the transaction may run again.
pub(super) fn command_apply_error(error: agent_commands::ApplyError) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(error) => ApplyError::Domain(domain_error(error)),
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::agent_io::{CommandFailureCode, CommandLedgerError};
    use layer2_core::sandbox::store::SandboxStoreError;

    #[test]
    fn only_an_agent_without_a_failure_takes_its_commands_again() {
        assert!(matches!(agent_settlement(None), ReviveSettlement::Runnable));
        let failure = CommandFailure {
            code: CommandFailureCode::AgentUnavailable,
            at: "2027-01-01T00:00:00Z".into(),
        };
        assert!(matches!(
            agent_settlement(Some(failure.clone())),
            ReviveSettlement::Failed(settled) if settled == failure
        ));
    }

    #[test]
    fn a_command_error_keeps_its_class() {
        let answer = |error| command_apply_error(agent_commands::ApplyError::Domain(error));
        assert!(matches!(
            answer(CommandLedgerError::Corrupt),
            ApplyError::Domain(SandboxStoreError::Corrupt(_))
        ));
        assert!(matches!(
            answer(CommandLedgerError::Unavailable),
            ApplyError::Domain(SandboxStoreError::Unavailable(_))
        ));
        for refused in [CommandLedgerError::StaleClaim, CommandLedgerError::NotFound] {
            assert!(matches!(
                answer(refused),
                ApplyError::Domain(SandboxStoreError::Conflict)
            ));
        }
        let driver = mongodb::error::Error::custom("connection closed");
        assert!(matches!(
            command_apply_error(agent_commands::ApplyError::Driver(driver)),
            ApplyError::Driver(_)
        ));
    }
}
