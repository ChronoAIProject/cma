//! Resolve the public Agent link and the exact preparation failure observations.

use std::time::Duration;

use layer2_core::{
    sandbox::{
        store::{AgentLogStore, AgentStore},
        AgentService,
    },
    AgentId, Caller,
};

use crate::{
    lifecycle_callback_rules::{lifecycle_callback, LifecycleCallback, LifecycleCallbackRead},
    lifecycle_diagnostic::preparation_diagnostic,
};

// formal: blocked — Read the Agent only when an id is recorded, retain the read result, and format only a surviving Agent id. | Store, tracing and URL formatter | lifecycle_callback | lifecycle_readiness::lifecycle_callback_distinguishes_unknown_cleared_and_observed
pub async fn resolve_callback_url(
    store: &dyn AgentStore,
    operation_id: &str,
    agent_id: Option<&str>,
    format: impl FnOnce(&str) -> Option<String>,
) -> Option<Option<String>> {
    let read = match agent_id {
        None => None,
        Some(id) => match store.get_agent(&AgentId(id.into())).await {
            Ok(agent) => Some(agent),
            Err(_) => {
                tracing::warn!(
                    operation_id,
                    agent_id = id,
                    "could not observe lifecycle Agent page availability"
                );
                None
            }
        },
    };
    let observed = match read.as_ref() {
        None => LifecycleCallbackRead::Unknown,
        Some(None) => LifecycleCallbackRead::Missing,
        Some(Some(agent)) => LifecycleCallbackRead::Observed {
            status: agent.status,
            agent_id: agent.id.as_str(),
        },
    };
    match lifecycle_callback(observed) {
        LifecycleCallback::Unknown => None,
        LifecycleCallback::Clear => Some(None),
        LifecycleCallback::Format(agent) => Some(format(agent)),
    }
}

// formal: blocked — Bound the original authorized Agent and last-log-entry read, then classify that same evidence. | Agent service, Store and Tokio timeout | preparation_diagnostic | lifecycle_diagnostic::lifecycle_preparation_category_rule
pub async fn observe_preparation_failure(
    agents: &AgentService,
    store: Option<&dyn AgentLogStore>,
    caller: &Caller,
    agent_id: Option<&str>,
    operation_updated_ms: i64,
) -> Option<String> {
    let id = AgentId(agent_id?.into());
    let store = store?;
    tokio::time::timeout(Duration::from_secs(2), async {
        let agent = agents.read(caller, &id).await.ok()?;
        let entry = store
            .agent_log_entry(&agent.id, agent.conversation.last_seq)
            .await
            .ok()??;
        preparation_diagnostic(&agent, &entry, operation_updated_ms)
    })
    .await
    .ok()
    .flatten()
}
