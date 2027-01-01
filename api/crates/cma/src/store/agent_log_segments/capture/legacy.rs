//! Attach the application capture identity to the certified legacy source.
use super::super::source_keys::CmaReadPort;
use super::*;
use crate::store::{
    agent_log_integrity::read::{legacy_proof_for_context, preview_legacy_proof},
    agent_log_telemetry::Scan,
};
use cma_core_store::agent_log_segments::capture_legacy::{self, LegacyScan};
use futures_util::future::BoxFuture;
use std::future::Future;

impl LegacyScan for Scan {
    fn observe<'a, F>(
        &'a mut self,
        future: F,
        record_poll: bool,
    ) -> BoxFuture<'a, F::Output>
    where
        F: Future + Send + 'a,
    {
        Box::pin(Scan::observe(self, future, record_poll))
    }

    fn document(&mut self, encoded_bytes: usize) {
        Scan::document(self, encoded_bytes);
    }

    fn complete(&mut self) {
        Scan::complete(self);
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext,
    snapshot: bool,
    caller: ScanCaller,
) -> Result<CapturedLog, TransactionLogError> {
    legacy_proof_for_context(store, agent, row, session, snapshot).await?;
    let captured =
        capture_legacy::read::<CmaReadPort, _>(&store.agent_log, agent, session, snapshot, || {
            Scan::new(caller)
        })
        .await?;
    Ok(CapturedLog {
        agent: agent.clone(),
        format: CapturedFormat::Legacy,
        incarnation: captured.incarnation,
        latest_entry: captured.latest_entry,
        projection: captured.projection,
        max_opened_generation: captured.max_opened_generation,
        max_retired_generation: captured.max_retired_generation,
        active_head: captured.active_head,
        active_leaf_digests: captured.active_leaf_digests,
        context,
    })
}

pub(super) async fn preview(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    budget: &mut preview_budget::PreviewBudget,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let before_proof = budget.reads;
    preview_legacy_proof(store, agent, row, session, budget).await?;
    capture_legacy::preview::<CmaReadPort>(&store.agent_log, agent, session, budget, before_proof)
        .await
}
