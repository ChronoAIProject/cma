//! Limit the cost of proving inactivity from retained Agent logs.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS},
    Agent, InactivityPauseRefusal as Refusal,
};
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    ClientSession, Collection,
};

use crate::sandbox_transactions::ApplyError;

pub mod rules;
use rules::{
    legacy_log_probe, legacy_log_source, legacy_log_totals, record_legacy_head, Probe, Totals,
};
pub use rules::{MAX_LEGACY_BYTES, MAX_LEGACY_ROWS};

/// Refuses an Agent whose log has another format. The future is boxed, so it can move between worker threads.
pub type CheckFormat<C, E> =
    for<'a> fn(&'a C, &'a Agent, &'a mut ClientSession) -> BoxFuture<'a, Result<(), E>>;

// formal: core — Check the live uncaptured Agent formats, then probe the retained rows on the original session. | sandbox_storage::inactivity_log_budget::rules::legacy_log_probe
pub async fn refusal<C, E>(
    context: &C,
    log: &Collection<Document>,
    agents: &[Agent],
    session: &mut ClientSession,
    captured: impl Fn(&Agent) -> bool,
    capture_segmented: CheckFormat<C, E>,
    map_error: impl Fn(ApplyError) -> E,
) -> Result<Option<Refusal>, E> {
    let mut ids = Vec::new();
    let mut expected_rows = 0_u64;
    for agent in agents {
        let live = agent.status.is_live();
        if !legacy_log_source(live, live && captured(agent)) {
            continue;
        }
        // A concurrent adoption must reach the format refusal before the legacy cap.
        capture_segmented(context, agent, session).await?;
        let Some(rows) = record_legacy_head(
            ids.len(),
            MAX_SANDBOX_LIFECYCLE_AGENTS,
            expected_rows,
            agent.conversation.last_seq,
        ) else {
            return Ok(exceeded("legacy_agents", Refusal::LegacyLogAgentCount));
        };
        expected_rows = rows;
        ids.push(agent.id.as_str());
    }
    let (ids, limit, hint) = match legacy_log_probe(&ids, expected_rows) {
        Probe::ExpectedRows => {
            return Ok(exceeded("expected_rows", Refusal::LegacyLogExpectedRows));
        }
        Probe::Empty => return Ok(None),
        Probe::Read { ids, limit, hint } => (ids, limit, hint),
    };
    // A stale head cannot bound the subsequent integrity scan.
    let mut totals = log
        .aggregate([
            doc! { "$match": { "agent_id": { "$in": ids } } },
            doc! { "$limit": limit },
            doc! { "$group": {
                "_id": null,
                "rows": { "$sum": 1_i64 },
                "bytes": { "$sum": { "$toLong": { "$bsonSize": "$$ROOT" } } },
            } },
        ])
        .hint(Hint::Name(hint.into()))
        .session(&mut *session)
        .await
        .map_err(|error| map_error(ApplyError::Driver(error)))?;
    if !totals
        .advance(session)
        .await
        .map_err(|error| map_error(ApplyError::Driver(error)))?
    {
        return Ok(None);
    }
    let row = totals
        .deserialize_current()
        .map_err(|error| map_error(ApplyError::Driver(error)))?;
    let rows = row.get_i64("rows").ok();
    let bytes = row.get_i64("bytes").ok();
    match legacy_log_totals(rows, bytes) {
        Totals::Fits => Ok(None),
        Totals::Invalid => Err(map_error(ApplyError::Domain(
            SandboxStoreError::Unavailable(
                "legacy inactivity log budget returned invalid totals".into(),
            ),
        ))),
        Totals::Rows => Ok(exceeded("retained_rows", Refusal::LegacyLogRetainedRows)),
        Totals::Bytes => Ok(exceeded("bytes", Refusal::LegacyLogBytes)),
    }
}

// formal: no decision — Emit the selected refusal's diagnostic and preserve the refusal.
fn exceeded(reason: &'static str, refusal: Refusal) -> Option<Refusal> {
    metrics::counter!("cma_auto_pause_legacy_log_budget_total", "reason" => reason).increment(1);
    tracing::debug!(parent: None, reason, "legacy Agent log budget prevents inactivity pause");
    Some(refusal)
}
