#[cfg(test)]
use std::future::Future;
use std::sync::{Arc, Weak};
#[cfg(test)]
use std::time::Duration;
use std::time::SystemTime;

use layer2_core::agent_ownership::{execution_authority, WorkScope};
#[cfg(test)]
use layer2_core::profiles::ModelAccess;
#[cfg(test)]
use layer2_core::sandbox::store::AgentWorkMutation;
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
#[cfg(test)]
use layer2_core::sandbox::{Agent, AgentLogKind, Sandbox};
use layer3_adapter::owner_protocol::TransportAuthority;
#[cfg(test)]
use layer3_adapter::{AgentOpenRequest, ConversationChannel, ConversationUpdate};
use tokio::sync::mpsc;

use super::support::effects::{AgentOperationClaim, ScopedAgentConnections};
#[cfg(test)]
use super::support::{
    adapter_failure, bump_log_sequence, claimed_fence, AgentContext, WorkerFailure,
};
use super::{AgentWorker, ConnectionSweep};
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;

const UPDATE_BUFFER: usize = 256;

struct ScopedConnections {
    worker: Weak<AgentWorker>,
    store: Arc<MongoSandboxStore>,
}

impl AgentWorker {
    pub(crate) fn scoped_connections(
        self: &Arc<Self>,
        store: Arc<MongoSandboxStore>,
    ) -> Arc<dyn ScopedAgentConnections> {
        Arc::new(ScopedConnections {
            worker: Arc::downgrade(self),
            store,
        })
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for ScopedConnections {
    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker.reconcile_scoped_connections(scope, now).await
    }

    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connection_slice(scope, now, sweep)
            .await
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let authority = execution_authority()
            .filter(|authority| {
                authority.token.agent_id == receipt.agent_id
                    && Some(authority.token.epoch) == startup.receiver_epoch
                    && authority.is_current()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        authority
            .check()
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        let observed = self
            .store
            .read_runtime_attachment(&authority.token, Some((startup, receipt)))
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        let target = LiveAgentTarget {
            agent_id: receipt.agent_id.clone(),
            conversation_id: receipt.conversation_id.clone(),
            runtime_generation: receipt.runtime_generation,
        };
        if !authority.is_current() {
            return Err(SandboxStoreError::Conflict);
        }
        let registry = &worker.dependencies.registry;
        if !registry.owned_target_is_recording(&target, &authority.token) {
            let (updates, receive) = mpsc::channel(UPDATE_BUFFER);
            let channel = worker
                .reconnect_startup(&authority, &observed, updates)
                .await?;
            if channel.conversation_id.as_deref() != Some(target.conversation_id.as_str()) {
                return Err(SandboxStoreError::Conflict);
            }
            let current = self
                .store
                .read_runtime_attachment(&authority.token, Some((startup, receipt)))
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            if !authority.is_current()
                || current.attachment != observed.attachment
                || current.agent.conversation.active_turn != observed.agent.conversation.active_turn
            {
                return Err(SandboxStoreError::Conflict);
            }
            let attachment = registry
                .attach(
                    target.agent_id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    receipt.authority_fence,
                    current.agent.capabilities,
                    channel.input,
                    receive,
                    worker.dependencies.updates.clone(),
                )
                .map_err(|_| SandboxStoreError::Conflict)?;
            if registry.publish_and_activate(&attachment).is_err() {
                registry.rollback(&attachment);
                return Err(SandboxStoreError::Conflict);
            }
        }
        if !authority.is_current() || !registry.owned_target_is_recording(&target, &authority.token)
        {
            return Err(SandboxStoreError::Conflict);
        }
        if startup.first_command.is_some() {
            worker.wake_command_scheduler(&receipt.agent_id);
        }
        Ok(())
    }
}

#[cfg(test)]
impl AgentWorker {
    pub(super) async fn open_starting(
        &self,
        agent: &mut Agent,
        context: &AgentContext,
        authority_fence: u64,
        request: &AgentOpenRequest,
        now: SystemTime,
    ) -> Result<(ConversationChannel, mpsc::Receiver<ConversationUpdate>), WorkerFailure> {
        let (updates, receiver) = mpsc::channel(UPDATE_BUFFER);
        let budget = if context.sandbox.profile.content.model_access == ModelAccess::OwnCredentials
        {
            self.config.sign_in_timeout
        } else {
            self.config.open_timeout
        };
        let warm_conversation = agent.work.warm_conversation_id.clone();
        let opening = async {
            if let Some(conversation_id) = warm_conversation.as_deref() {
                self.dependencies
                    .adapter
                    .reconnect_agent(
                        &context.runtime,
                        authority_fence,
                        request,
                        conversation_id,
                        updates,
                    )
                    .await
            } else {
                self.dependencies
                    .adapter
                    .open_agent(&context.runtime, authority_fence, request, updates)
                    .await
            }
        };
        let class = if agent.conversation.active_turn.is_some()
            || agent.conversation.conversation_id.is_some()
            || warm_conversation.is_some()
        {
            layer3_adapter::agent_sandbox::RuntimeWorkloadClass::Continuity
        } else {
            layer3_adapter::agent_sandbox::RuntimeWorkloadClass::Ordinary
        };
        let opening = class.scope(opening);
        self.await_startup_open(agent, &context.sandbox, receiver, opening, budget, now)
            .await
    }

    pub(in crate::sandbox) async fn await_startup_open<F>(
        &self,
        agent: &mut Agent,
        sandbox: &Sandbox,
        mut receiver: mpsc::Receiver<ConversationUpdate>,
        opening: F,
        budget: Duration,
        now: SystemTime,
    ) -> Result<(ConversationChannel, mpsc::Receiver<ConversationUpdate>), WorkerFailure>
    where
        F: Future<Output = layer3_adapter::Result<ConversationChannel>>,
    {
        let started = tokio::time::Instant::now();
        let expires = agent
            .work
            .lease
            .as_ref()
            .and_then(|lease| layer2_core::seconds_from_rfc3339(&lease.expires_at))
            .and_then(|seconds| {
                (SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
                    .duration_since(now)
                    .ok()
            })
            .unwrap_or_default()
            .saturating_sub(Duration::from_secs(1));
        let deadline = tokio::time::sleep(budget.min(expires));
        tokio::pin!(deadline);
        tokio::pin!(opening);
        let mut buffered = Vec::new();
        let mut received = 0;
        let mut updates_open = true;
        loop {
            tokio::select! {
                biased;
                _ = &mut deadline => return Err(WorkerFailure::retryable(
                    "agent_conversation_open_timeout", "conversation did not become ready within its admitted startup deadline",
                )),
                update = receiver.recv(), if updates_open => {
                    let Some(update) = update else {
                        updates_open = false;
                        continue;
                    };
                    if let Some(notice) = classify_startup_update(&update, &mut received)? {
                        self.record_startup_notice(agent, sandbox, notice, now + started.elapsed())
                            .await?;
                    } else {
                        buffered.push(update);
                    }
                }
                opened = &mut opening => {
                    let channel = opened.map_err(adapter_failure)?;
                    return Ok((channel, prepend_updates(buffered, receiver)));
                }
            }
        }
    }

    async fn record_startup_notice(
        &self,
        current: &mut Agent,
        sandbox: &Sandbox,
        notice: AgentLogKind,
        now: SystemTime,
    ) -> Result<(), WorkerFailure> {
        *current = self
            .retry_startup_publication(current.clone(), sandbox, now, |agent, at| {
                self.record_startup_notice_once(agent, notice.clone(), at)
            })
            .await
            .map_err(publication_failure)?;
        Ok(())
    }

    async fn record_startup_notice_once(
        &self,
        mut agent: Agent,
        notice: AgentLogKind,
        now: SystemTime,
    ) -> Result<Agent, layer2_core::sandbox::store::SandboxStoreError> {
        let stamp = layer2_core::rfc3339_at(now);
        let expected = agent.revision;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        agent.revision = agent
            .revision
            .checked_add(1)
            .ok_or(layer2_core::sandbox::store::SandboxStoreError::Conflict)?;
        agent.updated_at = stamp.clone();
        bump_log_sequence(&mut agent, 1)?;
        self.dependencies
            .store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: expected,
                holder: self.config.holder.clone(),
                fence,
                agent: agent.clone(),
                worktree: None,
                appended_at: stamp,
                sandbox_event: None,
                agent_logs: vec![notice],
            })
            .await?;
        Ok(agent)
    }
}

#[cfg(test)]
fn classify_startup_update(
    update: &ConversationUpdate,
    received: &mut usize,
) -> Result<Option<AgentLogKind>, WorkerFailure> {
    let delivery = update.delivery();
    // Reliable frames are bounded at the retained runtime journal and
    // adapter ingress. Replaying more than 256 is valid after a detach.
    if delivery.receipt.is_some() {
        return Ok(None);
    }
    *received += 1;
    if *received > UPDATE_BUFFER {
        return Err(WorkerFailure::terminal(
            "agent_startup_update_limit",
            "runtime emitted too many startup updates",
        ));
    }
    Ok(match delivery.effect {
        Some(ConversationUpdate::SignInRequired { url, code, message }) => {
            Some(AgentLogKind::SignInRequired {
                url: url.clone(),
                code: code.clone(),
                message: message.clone(),
            })
        }
        _ => None,
    })
}

#[cfg(test)]
fn prepend_updates(
    buffered: Vec<ConversationUpdate>,
    mut receiver: mpsc::Receiver<ConversationUpdate>,
) -> mpsc::Receiver<ConversationUpdate> {
    if buffered.is_empty() {
        return receiver;
    }
    let (sender, output) = mpsc::channel(UPDATE_BUFFER);
    tokio::spawn(async move {
        for update in buffered {
            if sender.send(update).await.is_err() {
                return;
            }
        }
        loop {
            tokio::select! {
                _ = sender.closed() => return,
                update = receiver.recv() => {
                    let Some(update) = update else { return };
                    if sender.send(update).await.is_err() {
                        return;
                    }
                }
            }
        }
    });
    output
}

#[cfg(test)]
fn publication_failure(error: SandboxStoreError) -> WorkerFailure {
    WorkerFailure::retryable("agent_startup_notice_unavailable", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn startup_relay_preserves_order_and_releases_upstream_when_detached() {
        let (upstream, receiver) = mpsc::channel(4);
        let mut output = prepend_updates(vec![ConversationUpdate::Lost { frames: 1 }], receiver);
        upstream
            .send(ConversationUpdate::Lost { frames: 2 })
            .await
            .unwrap();
        assert!(matches!(
            output.recv().await,
            Some(ConversationUpdate::Lost { frames: 1 })
        ));
        assert!(matches!(
            output.recv().await,
            Some(ConversationUpdate::Lost { frames: 2 })
        ));
        drop(output);
        tokio::time::timeout(Duration::from_secs(1), upstream.closed())
            .await
            .expect("detaching the consumer releases an otherwise idle upstream receiver");
    }

    #[test]
    fn admitted_retained_runtime_output_bypasses_startup_limit_and_keeps_receipt() {
        use layer3_adapter::ingress_budget::{
            AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
        };
        use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate};

        let root = IngressBudget::new(512 * 1024);
        let plan = |n| AllocationPlan::new("startup open fixture", &[n]).unwrap();
        let policy = IngressOwnershipPolicy::new(
            root,
            ClassBounds::new(512 * 1024, plan(16 * 1024), plan(16 * 1024)).unwrap(),
        )
        .unwrap();
        let (ack, _rx) = mpsc::channel(1);
        let mut received = 0;

        for cursor in 1..=(UPDATE_BUFFER as u64 + 10) {
            let effect = (cursor == 1).then(|| {
                RuntimeOutputUpdate::new(
                    ConversationUpdate::SignInRequired {
                        url: "https://example.invalid/receipted".into(),
                        code: Some("RECEIPTED".into()),
                        message: None,
                    },
                    true,
                )
            });
            let admitted = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::from_admitted(
                policy
                    .reserve(IngressClass::Data, plan(1024))
                    .unwrap()
                    .initialize(|| ConversationUpdate::RuntimeOutput {
                        receipt: RuntimeOutputReceipt::new(
                            RuntimeOutputSource {
                                stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                                cursor,
                                native_conversation_id: "conversation-1".into(),
                                payload_sha256: format!("{cursor:064x}"),
                            },
                            ack.clone(),
                        ),
                        update: effect,
                    }),
            ));
            // Admitted RuntimeOutput (even wrapping SignInRequired) must be buffered for receipt ACK.
            assert!(classify_startup_update(&admitted, &mut received)
                .unwrap()
                .is_none());
            assert_eq!(received, 0);
        }

        // Unreceipted RetainedEffect(SignInRequired) is recorded as a startup notice and counted.
        let retained_notice = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::new(
            ConversationUpdate::SignInRequired {
                url: "https://example.invalid/bootstrap".into(),
                code: Some("BOOT".into()),
                message: None,
            },
            true,
        ));
        assert!(matches!(
            classify_startup_update(&retained_notice, &mut received).unwrap(),
            Some(AgentLogKind::SignInRequired { code, .. }) if code.as_deref() == Some("BOOT")
        ));
        assert_eq!(received, 1);

        // Exceeding UPDATE_BUFFER on unreceipted frames still fails terminally.
        received = UPDATE_BUFFER;
        let err = classify_startup_update(&ConversationUpdate::Lost { frames: 1 }, &mut received)
            .unwrap_err();
        assert!(err.to_string().contains("agent_startup_update_limit"));
    }
}
