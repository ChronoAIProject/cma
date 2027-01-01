pub use layer3_adapter::{
    AdapterError as AgentRuntimeInputError, ConversationInput as AgentRuntimeInput,
    ConversationInputSender as AgentRuntimeInputSender, ConversationUpdate as AgentRuntimeUpdate,
    PromptResponse as AgentRuntimePromptResponse, TurnStopReason as AgentRuntimeTurnStopReason,
};
pub use layer3_adapter::owner_protocol::TransportAuthority as AgentRuntimeTransportAuthority;
pub use layer3_adapter::{
    ContentBlock as AgentRuntimeContentBlock, ConversationInputGuard as AgentRuntimeInputGuard,
    ConversationSendOutcome as AgentRuntimeSendOutcome,
    PermissionDecision as AgentRuntimePermissionDecision,
    PermissionLocator as AgentRuntimePermissionLocator, PromptIdentity as AgentRuntimePromptIdentity,
};

use crate::{AgentId, RuntimeCapabilities};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRuntimeTarget {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
}

#[derive(Debug, Clone)]
pub struct AgentRuntimeConnection {
    pub capabilities: RuntimeCapabilities,
    pub input: AgentRuntimeInputSender,
}

pub use cma_sandbox_domain::agent_operation_error::AgentRuntimeError;

#[async_trait::async_trait]
pub trait AgentRuntimeRegistry: Send + Sync {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError>;

    /// Resolve the idle configuration target before admitting a settings change.
    async fn resolve_for_settings(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        self.resolve(target).await
    }

    /// Request recovery before a claimed command binds any runtime input.
    /// Implementations that own runtime attachments can schedule durable work.
    async fn recover_missing_attachment(&self, _target: &AgentRuntimeTarget) {}

    /// Retire a failed input attachment and schedule durable reattachment.
    async fn request_reconnect(
        &self,
        _target: &AgentRuntimeTarget,
    ) -> Result<(), AgentRuntimeError> {
        Err(AgentRuntimeError::Unavailable(
            "runtime reconnection is not configured".into(),
        ))
    }

    /// Retire only the writer that was used by an interrupted settings or context write.
    async fn reconnect_settings_writer(
        &self,
        target: &AgentRuntimeTarget,
        _writer: &AgentRuntimeInputSender,
    ) -> Result<(), AgentRuntimeError> {
        self.request_reconnect(target).await
    }

    /// Idempotently retire every interaction route at or below this authority.
    async fn fence(
        &self,
        agent_id: &AgentId,
        authority_fence: u64,
    ) -> Result<(), AgentRuntimeError>;
}

/// Retain the authority of the exact operation that requested recovery, even
/// when cancellation drops the operation before its delivery result settles.
#[doc(hidden)]
pub struct ReconnectOnDrop {
    runtimes: std::sync::Arc<dyn AgentRuntimeRegistry>,
    target: AgentRuntimeTarget,
    owner: Option<std::sync::Arc<crate::agent_ownership::Authority>>,
    writer: Option<AgentRuntimeInputSender>,
    awaiting_admission: Option<Box<SettingsAdmission>>,
    armed: bool,
}

struct SettingsAdmission {
    store: std::sync::Arc<dyn super::store::AgentStore>,
    operation: super::AgentOperationRecord,
}

impl ReconnectOnDrop {
    // formal: blocked — Capture the current async execution authority.
    pub fn new(
        runtimes: std::sync::Arc<dyn AgentRuntimeRegistry>,
        target: AgentRuntimeTarget,
    ) -> Self {
        Self {
            runtimes,
            target,
            owner: crate::agent_ownership::execution_authority(),
            writer: None,
            awaiting_admission: None,
            armed: true,
        }
    }

    // formal: no decision — Retain the exact writer that handles the operation.
    pub fn retain_writer(&mut self, writer: AgentRuntimeInputSender) {
        self.writer = Some(writer);
    }

    // formal: no decision — Retain the exact writer and operation until the settings admission returns.
    pub fn await_settings_admission(
        &mut self,
        writer: AgentRuntimeInputSender,
        store: std::sync::Arc<dyn super::store::AgentStore>,
        operation: super::AgentOperationRecord,
    ) {
        self.retain_writer(writer);
        self.awaiting_admission = Some(Box::new(SettingsAdmission { store, operation }));
    }

    // formal: no decision — Clear the pending operation after the caller observes admission.
    pub fn settings_admitted(&mut self) {
        self.awaiting_admission = None;
    }

    // formal: no decision — Store the caller's checked recovery outcome.
    pub fn set_armed(&mut self, armed: bool) {
        self.armed = armed;
    }
}

impl Drop for ReconnectOnDrop {
    // formal: blocked — Retire the recorded writer under its captured authority.
    fn drop(&mut self) {
        if self.armed {
            let runtimes = self.runtimes.clone();
            let target = self.target.clone();
            let owner = self.owner.clone();
            let writer = self.writer.take();
            let pending = self.awaiting_admission.take();
            tokio::spawn(async move {
                let recovery = async {
                    // Cancellation can race the store's commit receipt. Only a
                    // matching durable admission permits retiring the writer.
                    if let Some(pending) = pending {
                        let Ok(Some(current)) = pending.store.get_agent(&target.agent_id).await
                        else {
                            return Ok(());
                        };
                        if current.conversation.conversation_id.as_ref()
                            != Some(&target.conversation_id)
                            || current.conversation.runtime_generation
                                != Some(target.runtime_generation)
                            || current.conversation.operation.as_ref() != Some(&pending.operation)
                        {
                            return Ok(());
                        }
                    }
                    match writer {
                        Some(writer) => runtimes.reconnect_settings_writer(&target, &writer).await,
                        None => runtimes.request_reconnect(&target).await,
                    }
                };
                if let Some(owner) = owner {
                    let _ = owner.run(recovery).await;
                } else {
                    let _ = recovery.await;
                }
            });
        }
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn reconnect_guard_for_test(
    runtimes: std::sync::Arc<dyn AgentRuntimeRegistry>,
    target: AgentRuntimeTarget,
) -> impl Send {
    ReconnectOnDrop::new(runtimes, target)
}

// The legacy runtime adapter still owns these envelope types.
pub use layer3_adapter::{
    RuntimeOutputReceipt as AgentRuntimeOutputReceipt, RuntimeOutputSource as AgentRuntimeOutputSource,
    SessionUpdate as AgentRuntimeSessionUpdate,
};
