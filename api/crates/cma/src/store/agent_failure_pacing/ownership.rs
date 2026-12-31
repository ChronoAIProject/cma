//! Open the sessions of the core store's reconnect hold and give it this store's clock.
use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};
use cma_core_store::agent_failure_pacing::ownership as hold;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession,
};
use std::sync::Arc;

#[cfg(test)]
pub(in crate::store) use hold::FIELD;
pub(in crate::store) use hold::{holds, SETTLED_OPERATION};

pub(super) fn policy_now(store: &MongoSandboxStore) -> Bson {
    #[cfg(test)]
    if let Some(now) = store.ownership_retry_hint_now {
        return Bson::DateTime(now);
    }
    let _ = store;
    Bson::String("$$NOW".into())
}

#[cfg(test)]
pub(super) mod discovery {
    use super::{hold, policy_now, Document, MongoSandboxStore};

    pub(in crate::store::agent_failure_pacing) fn active(store: &MongoSandboxStore) -> Document {
        hold::discovery::active(&policy_now(store))
    }

    pub(in crate::store::agent_failure_pacing) fn filter(
        store: &MongoSandboxStore,
    ) -> Vec<Document> {
        hold::discovery::filter(store.ownership_retry_hints_active(), &policy_now(store))
    }
}

impl MongoSandboxStore {
    pub(crate) fn with_ownership_retry_hints(mut self, enabled: bool) -> Self {
        self.ownership_retry_hints_enabled = enabled;
        self
    }
    pub(crate) fn ownership_retry_hints(self: &Arc<Self>) -> Option<Arc<dyn OwnershipRetryHints>> {
        self.ownership_retry_hints_active()
            .then(|| self.clone() as Arc<dyn OwnershipRetryHints>)
    }
    pub(in crate::store) fn ownership_retry_hints_active(&self) -> bool {
        self.ownership_retry_hints_enabled && self.agent_ownership.is_some()
    }
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Same server-time seam as discovery, including inside the claim transaction.
pub(in crate::store) async fn server_row(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<Option<(Document, DateTime)>, SandboxStoreError> {
    store
        .core()
        .agent_at_hint_time(id, policy_now(store), session)
        .await
}

#[async_trait::async_trait]
impl OwnershipRetryHints for MongoSandboxStore {
    async fn preflight(&self, id: &AgentId) -> AdvisoryDecision {
        if !self.ownership_retry_hints_active() {
            return AdvisoryDecision::Proceed;
        }
        let result = tokio::time::timeout(hold::BUDGET, async {
            let mut session = self
                .client
                .start_session()
                .snapshot(true)
                .await
                .map_err(unavailable)?;
            let Some((row, now)) = server_row(self, id, &mut session).await? else {
                return Ok(false);
            };
            let agent = read_agent(&row)?;
            if !hold::hint_is_current(&row, now) {
                return Ok(false);
            }
            let Some(parent) = self
                .sandboxes
                .find_one(doc! {"_id": agent.sandbox_id.as_str()})
                .session(&mut session)
                .await
                .map_err(unavailable)?
            else {
                return Ok(false);
            };
            Ok::<_, SandboxStoreError>(holds(&row, &agent, &read_sandbox(&parent)?, now))
        })
        .await;
        match result {
            Ok(Ok(true)) => AdvisoryDecision::Hold,
            Ok(Ok(false)) => AdvisoryDecision::Proceed,
            _ => {
                hold::hint_unavailable();
                AdvisoryDecision::Unavailable
            }
        }
    }
}
