//! Majority observation of terminal command evidence after an uncertain reply.

use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::{
    bson::{doc, Timestamp},
    options::{ReadConcern, ReadPreference},
};

use super::records;
use crate::CoreStore;

#[doc(hidden)]
pub mod rules;

use rules::{matches_settlement, readback_plan, SettlementEvidence};

impl CoreStore {
    /// Observe the original command on the same client as the command collection.
    // formal: core — Read the original command causally within the readback budget. | MongoDB and BSON | Encode the causal read plan; the decoded command is confirmed by its own rule. | agent_commands::settlement_readback::rules::readback_plan
    pub async fn terminal_command_readback(
        &self,
        expected: &AdmittedAgentCommand,
        operation_time: Option<Timestamp>,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let plan = readback_plan(
            expected.receipt.envelope.command_id.as_str(),
            operation_time,
        );
        let rows = self.command_rows();
        let mut session = rows
            .client()
            .start_session()
            .causal_consistency(plan.causal)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        if let Some(at) = plan.operation_time {
            session.advance_operation_time(at);
        }
        let row = rows
            .find_one(doc! { (plan.id_field): plan.id })
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .max_time(std::time::Duration::from_secs(plan.seconds))
            .session(&mut session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let command = row.as_ref().map(records::read).transpose()?;
        Ok(command.filter(|command| confirms_settlement(expected, command)))
    }
}

// formal: core — Confirm only the same terminal command. | Typed record | Compare the original receipt, dispatch and revision with their own equality. | agent_commands::settlement_readback::rules::matches_settlement
fn confirms_settlement(expected: &AdmittedAgentCommand, command: &AdmittedAgentCommand) -> bool {
    matches_settlement(
        command.status,
        &SettlementEvidence {
            revision: command.revision,
            receipt: &command.receipt,
            dispatch: &command.work.dispatch,
        },
        &SettlementEvidence {
            revision: expected.revision,
            receipt: &expected.receipt,
            dispatch: &expected.work.dispatch,
        },
        PartialEq::eq,
        PartialEq::eq,
    )
}
