//! Confirm the exact inspection park before reporting retained attachment success.

use std::future::Future;

use layer2_core::{sandbox::store::SandboxStoreError, AgentId};

use super::retained_connection_rules::{retained_park_retirement_plan, RetainedParkRetirement};

pub trait RetainedSettlementPort: Sync {
    type Retry: Sync;

    fn owner_is_current(&self) -> bool;
    fn consumed_park(&self, retry: &Self::Retry) -> bool;
    fn complete_inspection(
        &self,
        retry: &Self::Retry,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;
    fn hold_retirement(&self, agent: &AgentId) -> Result<(), SandboxStoreError>;
    fn clear_attachment_request(&self, agent: &AgentId);
    fn wake_agent(&self, agent: &AgentId);
    fn clear_retry(
        &self,
        retry: &Self::Retry,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send;
}

// formal: blocked — Observe ownership only for a consumed park, return the first refusal on its failed confirmation, and retain the order of the following wake and retry cleanup. | live ownership clock, mutex, Store futures and scheduler | retained_park_retirement_plan | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
pub async fn settle_retained_attachment<P: RetainedSettlementPort>(
    port: &P,
    retry: &P::Retry,
    agent: &AgentId,
    installed: bool,
) -> Result<bool, SandboxStoreError> {
    let consumed = port.consumed_park(retry);
    let current = if consumed {
        port.owner_is_current()
    } else {
        false
    };
    let retired = match retained_park_retirement_plan(consumed, current) {
        RetainedParkRetirement::Continue => true,
        RetainedParkRetirement::Confirm => port.complete_inspection(retry).await.unwrap_or_else(|error| {
            tracing::warn!(agent_id = %agent, %error, "Confirming a consumed Agent inspection park failed");
            false
        }),
        RetainedParkRetirement::KeepPending => false,
    };
    if !retired {
        port.hold_retirement(agent)?;
        return Err(SandboxStoreError::Unavailable(
            "consumed Agent inspection park was not retired".into(),
        ));
    }
    port.clear_attachment_request(agent);
    if installed {
        port.wake_agent(agent);
    }
    if port.owner_is_current() {
        if let Err(error) = port.clear_retry(retry).await {
            tracing::debug!(agent_id = %agent, %error, "Clearing retained connection retry evidence failed");
        }
    }
    Ok(installed)
}
