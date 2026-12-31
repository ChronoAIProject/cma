//! Application callers for persisted command reconciliation dispositions.

pub(crate) mod recovery;
#[cfg(test)]
pub(in crate::store) use recovery::{
    assert_stale_predecessor_park_is_fenced, publish_fixture_review_park,
};

pub(in crate::store) use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;
pub(super) use cma_core_store::agent_commands::reconciliation_filter::blocks_discovery;
pub(crate) use cma_core_store::agent_commands::reconciliation_filter::Reason;
#[cfg(test)]
use cma_core_store::agent_commands::reconciliation_park::requires_review;
pub(crate) use cma_core_store::agent_commands::reconciliation_park::Block;
#[cfg(test)]
use cma_core_store::agent_commands::reconciliation_park::requires_review;
use cma_core_store::agent_commands::reconciliation_park::MalformedDisposition;
pub(super) use cma_core_store::agent_commands::reconciliation_park::{
    blocked, parked, stop_response_recheck, unchecked_predecessor_park,
};
use layer2_core::{sandbox::agent_io::CommandLedgerError, AgentId};
use mongodb::{bson::Document, ClientSession};

use super::{ApplyError, MongoSandboxStore};

const SOURCE: &str = match option_env!("CHRONO_BUILD_SHA") {
    Some(source) => source,
    None => "development",
};

pub(super) async fn confirm_stop_response_checked(
    store: &MongoSandboxStore,
    row: &Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .confirm_stop_response_checked(row, session)
        .await
}

pub(super) async fn fence_legacy_evidence(
    store: &MongoSandboxStore,
    agent: &AgentId,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .fence_legacy_reconciliation_evidence_in_session(agent, sequence, session)
        .await
}

pub(super) async fn block(
    store: &MongoSandboxStore,
    command: &Document,
    reason: Reason,
    agent: Option<&Document>,
    lane: Option<&Document>,
    session: &mut ClientSession,
) -> Result<Block, ApplyError> {
    store
        .core()
        .record_reconciliation_block_in_session(command, reason, agent, lane, SOURCE, session)
        .await
}

pub(super) async fn malformed(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<(), CommandLedgerError> {
    use crate::telemetry::command_reconcile::Outcome;

    match store
        .core()
        .record_malformed_reconciliation(row, SOURCE)
        .await?
    {
        MalformedDisposition::UnsupportedSchema => Outcome::UnsupportedEnvelope.record(),
        MalformedDisposition::Unchanged => {}
        MalformedDisposition::Recorded(block) => {
            Outcome::Blocked(block).record();
            block.log(row.get_str("_id").unwrap_or_default(), None);
        }
    }
    Ok(())
}

pub(super) async fn confirmed(
    store: &MongoSandboxStore,
    command: &str,
    block: Block,
    at: Option<mongodb::bson::Timestamp>,
) -> Result<bool, CommandLedgerError> {
    let mut session = store
        .client
        .start_session()
        .causal_consistency(true)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    if let Some(at) = at {
        session.advance_operation_time(at);
    }
    store
        .core()
        .has_reconciliation_block_in_session(command, block, &mut session)
        .await
}
