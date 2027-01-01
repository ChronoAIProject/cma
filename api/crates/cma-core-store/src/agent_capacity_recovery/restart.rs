//! A discovered completed carrier is a routing candidate, never an IO grant.
use super::{
    authority::RecoveryStore,
    discovery, receipts,
    records::{self, result_phase},
    restart_route::{recovery_restart_route, RestartRoute},
    transactions,
};
use crate::{
    agent_log_segments::{
        incarnation, read_format, read_observation::ReadPort, transaction_scope::TransactionScope,
        TransactionLogError,
    },
    transaction_terminal::guarded::GuardedTerminal as _,
};
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest},
        store::SandboxStoreError,
    },
    AgentId,
};
use mongodb::bson::{doc, Document};

#[doc(hidden)]
pub mod rules;
use rules::{recovery_publication_matches, retained_step, RetainedStep};

#[doc(hidden)]
pub const CAPACITY_RECOVERY_KEY_PREFIX: &str = "capacity-recovery:";
#[doc(hidden)]
pub const CAPACITY_RECOVERY_KEY_UPPER_BOUND: &str = "capacity-recovery;";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestartDecision {
    /// Positively validated non-recovery Agent at this exact snapshot revision;
    /// the ordinary route still requires revision equality and performs its
    /// own intent, generation, fence and lease checks before scheduling.
    Ordinary {
        expected_revision: u64,
    },
    Completed(RecoveryRequest),
    /// Unsettled recovery work, a surviving capacity-recovery publication, or
    /// an ineligible segmented state does not prove that ordinary reconnection
    /// is safe. Later progress needs positive current evidence.
    Deferred,
}

// formal: no decision — Route in one transaction that never writes and is always aborted.
pub async fn decision<A: Sync, P: ReadPort>(
    store: &RecoveryStore<'_, A, P>,
    id: &AgentId,
) -> Result<RestartDecision, RecoveryError> {
    let mut session = store
        .log
        .client
        .start_session()
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let result = route(store, id, &mut scope).await;
    let _ = scope.release().abort_guarded().await;
    result
}

// formal: core — Reconnect an Agent without recovery evidence, name its completed recovery or wait. | MongoDB driver and BSON | Read the Agent, its carriers and its surviving recovery publications in one snapshot. Read every candidate again with its publication. Also decided by agent_capacity_recovery::restart::rules::retained_step. | agent_capacity_recovery::restart_route::recovery_restart_route
async fn route<A: Sync, P: ReadPort>(
    store: &RecoveryStore<'_, A, P>,
    id: &AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<RestartDecision, RecoveryError> {
    let row = scope
        .find_one(store.lineage.agents, doc! {"_id": id.as_str()})
        .await
        .map_err(driver)?
        .ok_or_else(|| transactions::error(SandboxStoreError::NotFound.into()))?;
    let agent =
        (store.lineage.read_agent)(&row).map_err(|error| transactions::error(error.into()))?;
    let format = read_format(&row).map_err(|error| transactions::error(error.into()))?;
    // Check recovery carriers across all formats and surviving
    // capacity-recovery publications in this exact snapshot.
    let has_recovery_work = scope
        .find_projected(
            &records::collection(store.core),
            doc! {"agent_id": id.as_str()},
            doc! {"_id": 1},
        )
        .await
        .map_err(driver)?
        .is_some();
    let creation = incarnation(&agent);
    let publication = scope
        .find_projected(
            &store.log.segments.publications,
            surviving_publications(id, &creation),
            doc! {"agent_id": 1_i32, "incarnation": 1_i32, "publication_key": 1_i32},
        )
        .await
        .map_err(driver)?;
    let has_recovery_publication = match publication {
        None => false,
        Some(row) => {
            let matching = recovery_publication_matches(
                id.as_str(),
                &creation,
                row.get_str("agent_id").ok(),
                row.get_str("incarnation").ok(),
                row.get_str("publication_key").ok().map(str::as_bytes),
                CAPACITY_RECOVERY_KEY_PREFIX.as_bytes(),
            );
            if !matching {
                return Err(RecoveryError::InvalidEvidence);
            }
            true
        }
    };
    match recovery_restart_route(
        format.is_some(),
        has_recovery_work,
        has_recovery_publication,
        agent.status,
        agent.failure.is_some(),
        agent.revision,
    ) {
        RestartRoute::Ordinary(expected_revision) => {
            return Ok(RestartDecision::Ordinary { expected_revision });
        }
        RestartRoute::Deferred => return Ok(RestartDecision::Deferred),
        RestartRoute::InvalidEvidence => return Err(RecoveryError::InvalidEvidence),
        RestartRoute::ReadRetained => {}
    }
    // Discovery is capped at 32 requests/128KiB. Every candidate is
    // then re-read and bound to its immutable publication in this
    // snapshot while preserving InvalidEvidence vs Unavailable.
    for request in discovery::for_agent(store.core, id).await? {
        let stored = receipts::read(store.log, store.core, &agent, &request, scope)
            .await
            .map_err(transactions::error)?;
        let phase = stored
            .as_ref()
            .map(|stored| result_phase(stored.work.phase));
        match retained_step(stored, phase) {
            RetainedStep::Wait => return Ok(RestartDecision::Deferred),
            RetainedStep::Next => {}
            RetainedStep::Prove(stored) => {
                receipts::require_current_result(store.log, &agent, &stored, scope)
                    .await
                    .map_err(transactions::error)?;
                return Ok(RestartDecision::Completed(request));
            }
        }
    }
    Ok(RestartDecision::Deferred)
}

#[doc(hidden)]
// formal: blocked — Ask for the recovery publications of this creation of the Agent. | BSON document | The returned Agent, incarnation and key prefix are checked by recovery_publication_matches. | recovery_restart::a_restart_asks_for_the_publications_of_this_creation
pub fn surviving_publications(id: &AgentId, incarnation: &str) -> Document {
    doc! {
        "agent_id": id.as_str(),
        "incarnation": incarnation,
        "publication_key": {
            "$gte": CAPACITY_RECOVERY_KEY_PREFIX,
            "$lt": CAPACITY_RECOVERY_KEY_UPPER_BOUND,
        },
    }
}

// formal: no decision — Report a refused read as every other storage error.
fn driver(error: mongodb::error::Error) -> RecoveryError {
    transactions::error(TransactionLogError::Driver(error))
}
