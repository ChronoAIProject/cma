//! Causal confirmation of a recorded reconciliation park.

use super::super::settlement_readback::rules::readback_plan;
use super::Block;
use crate::CoreStore;
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::Timestamp;

impl CoreStore {
    // formal: core — Confirm the retained park on the original causal client. | MongoDB driver | Advance the saved operation time and query the exact command and park ID. | agent_commands::settlement_readback::rules::readback_plan
    pub async fn confirmed_reconciliation_block(
        &self,
        command: &str,
        block: Block,
        at: Option<Timestamp>,
    ) -> Result<bool, CommandLedgerError> {
        let plan = readback_plan(command, at);
        let mut session = self
            .command_rows()
            .client()
            .start_session()
            .causal_consistency(plan.causal)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        if let Some(at) = plan.operation_time {
            session.advance_operation_time(at);
        }
        self.has_reconciliation_block_in_session(plan.id, block, &mut session)
            .await
    }
}
