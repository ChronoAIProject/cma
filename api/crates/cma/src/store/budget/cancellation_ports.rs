//! Preserve command and record codecs at the Usage cancellation boundary.

use cma_usage::budget_cancellation::{self, BudgetCancellationCommand, BudgetCancellationPorts};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use mongodb::ClientSession;

use super::{command_key, decode, domain, save, ApplyError, MongoSandboxStore};

// formal: core — Supply the original command status, dispatch, Agent and session to the Usage reservation release. | cma_usage::budget_cancellation_rules::budget_cancellation_admitted
pub(in crate::store) async fn release_unexecuted(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    budget_cancellation::release_unexecuted(
        &store.model_budget,
        BudgetCancellationCommand {
            status: command.status,
            dispatch: command.work.dispatch.as_ref(),
            command_id: command.receipt.envelope.command_id.as_str(),
            agent: &command.receipt.envelope.agent_id,
        },
        session,
        BudgetCancellationPorts {
            command_key,
            decode_owner: decode,
            decode_turn: decode,
            mirror: async |period_start, period_shard, change, session: &mut ClientSession| {
                super::counter_accounting::mirror(
                    store,
                    period_start,
                    period_shard,
                    change,
                    session,
                )
                .await
            },
            save_owner: async |key: &str, owner: &_, session: &mut ClientSession| {
                save(store, key, owner, session).await
            },
            save_turn: async |key: &str, record: &_, session: &mut ClientSession| {
                save(store, key, record, session).await
            },
            budget_error: domain,
            driver_error: ApplyError::Driver,
        },
    )
    .await
}
