//! Transactions around the Core Store claim for automatic Agent title generation.

use std::time::SystemTime;

use cma_core_store::agent_titles::{
    claims::{self, requested_times, TitleClaimPort, TitleClaimStep},
    write_errors::{map_domain, map_transaction_log, ApplyError},
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentTitleClaim, AgentTitleClaimRequest, AgentTitleStoreError,
    AgentTitleTranscript, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::agent_log::scan_complete_log_with_session;
use super::agent_log_telemetry::ScanCaller;
use super::agent_titles::{map_store_error, TitleSource};
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::transaction_terminal::GuardedTerminal as _;

pub(super) use claims::{current_agent_filter, title_parent_filter, CLAIM_LINEAGE};

pub(super) fn title_lineage(
    agent: &Agent,
    parent_row: &Document,
) -> Result<Option<Document>, AgentTitleStoreError> {
    let parent = super::sandboxes::read_sandbox(parent_row).map_err(map_store_error)?;
    claims::title_lineage(agent, &parent, parent_row)
}

struct ClaimSource<'a>(&'a MongoSandboxStore);

impl TitleClaimPort for ClaimSource<'_> {
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(row)
    }

    async fn claim_transcript(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<Option<AgentTitleTranscript>, ApplyError> {
        let store = self.0;
        let row = store
            .agents
            .find_one(doc! {"_id":agent.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(|| map_domain(SandboxStoreError::NotFound))?;
        if let Some(transcript) =
            super::agent_log_segments::ordinary::title(store, agent, &row, session)
                .await
                .map_err(map_transaction_log)?
        {
            return Ok(transcript);
        }
        let mut logs = Vec::new();
        scan_complete_log_with_session(
            ScanCaller::TitleDiscovery,
            store,
            &agent.id,
            agent.conversation.last_seq,
            session,
            |entry| {
                logs.push(entry);
                Ok(())
            },
        )
        .await
        .map_err(map_transaction_log)?;
        Ok(AgentTitleTranscript::from_agent_log(agent, &logs))
    }
}

pub(super) async fn acquire_claim(
    store: &MongoSandboxStore,
    request: &AgentTitleClaimRequest,
    now: SystemTime,
) -> Result<Option<AgentTitleClaim>, AgentTitleStoreError> {
    let requested = requested_times(request, now)?;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::task::yield_now().await;
        }
        let mut session = match store.client.start_session().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) => continue,
            Err(_) => return Err(AgentTitleStoreError::Unavailable),
        };
        if let Err(error) = start_transaction(&mut session).await {
            if is_transient(&error) {
                continue;
            }
            return Err(AgentTitleStoreError::Unavailable);
        }
        let claim = match store
            .core()
            .claim_agent_title(
                &ClaimSource(store),
                request,
                store.title_effect_custody,
                requested,
                &mut session,
            )
            .await
        {
            Ok(TitleClaimStep::Settled(claim)) => {
                let _ = session.abort_guarded().await;
                return Ok(claim);
            }
            Ok(TitleClaimStep::Written(claim)) => claim,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(ApplyError::Driver(error)) if is_transient(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(ApplyError::Driver(_)) => {
                let _ = session.abort_guarded().await;
                return Err(AgentTitleStoreError::Unavailable);
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(Some(claim)),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) => {
                let snapshot_time = session
                    .operation_time()
                    .ok_or(AgentTitleStoreError::Unavailable)?;
                let store = store.clone();
                return wait_for_reconciliation("agent title claim", async move {
                    store
                        .core()
                        .agent_title_claim_confirmed(&TitleSource(&store), &claim, snapshot_time)
                        .await?
                        .then_some(claim)
                        .ok_or(AgentTitleStoreError::Unavailable)
                        .map(Some)
                })
                .await
                .map_err(|_| AgentTitleStoreError::Unavailable)?;
            }
            CommitOutcome::Failed(_) => return Err(AgentTitleStoreError::Unavailable),
        }
    }
    Err(AgentTitleStoreError::Unavailable)
}
