//! Agent command ledger and Agent reconciliation reads.

#[doc(hidden)]
pub mod batch_settlement;
pub mod claim_query_rules;
mod claim_reads;
pub mod command_review;
pub mod command_review_bounds;
pub mod command_row_rules;
pub mod command_worker;
pub mod ended_interrupt;
pub mod interrupting_message;
#[doc(hidden)]
pub mod lane_counter_rules;
pub mod lane_records;
#[doc(hidden)]
pub mod lane_settlement_rules;
mod ledger;
pub mod legacy_evidence;
#[doc(hidden)]
pub mod ledger_rules;
pub mod member_transactions;
pub mod pickup;
pub mod pickup_page;
pub mod published_response;
pub mod queued_cancellation;
mod queued_input;
pub mod queued_interrupt;
pub mod queued_resource_fences;
pub mod queued_withdrawal;
pub mod reconcile_head_lookup;
mod reconcile_heads;
pub mod reconcile_telemetry;
pub mod reconciliation;
pub mod reconciliation_filter;
pub mod reconciliation_park;
pub mod reconciliation_reason;
pub mod records;
mod settlement_observation;
pub mod settlement_readback;
pub mod startup;
pub mod targeted_control;
pub mod targeted_control_fences;
pub mod turn_cancel;
pub mod turn_cancel_publication;
pub mod turn_cancel_settlement;
pub mod unclaimed;
pub mod unfinished_settlement;
pub mod worker_writes;

use layer2_core::sandbox::agent_io::CommandLedgerError;

/// Shared deadline for the majority readback and the caller's diagnostic wait.
pub const READBACK_BUDGET: std::time::Duration =
    std::time::Duration::from_secs(settlement_readback::rules::READBACK_SECONDS);

#[derive(Debug)]
pub enum ApplyError {
    Domain(CommandLedgerError),
    Driver(mongodb::error::Error),
}

impl From<CommandLedgerError> for ApplyError {
    // formal: no decision — Wrap the command ledger's own error without changing it.
    fn from(value: CommandLedgerError) -> Self {
        Self::Domain(value)
    }
}

impl From<mongodb::error::Error> for ApplyError {
    // formal: no decision — Wrap the driver's own error without changing it.
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}
