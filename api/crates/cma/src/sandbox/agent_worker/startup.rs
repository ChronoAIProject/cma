use std::time::SystemTime;

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentWorkStep};
use layer3_adapter::{AgentOpenRequest, ConversationChannel};
use tokio::sync::mpsc;

use super::startup_support::{
    initial_open_request, live_target, registry_failure, valid_conversation_id,
};
use super::support::{
    adapter_failure, claimed_fence, request_evidence, runtime_capabilities, runtime_options,
    AgentContext, WorkerFailure,
};
use super::AgentWorker;
use crate::sandbox::live_agents::{LiveAgentAttachment, LiveAgentTarget};

const UPDATE_BUFFER: usize = 256;

#[path = "startup_attachment.rs"]
mod attachment;
pub(super) use attachment::validated_open_request;

impl AgentWorker {
    pub(super) async fn open_conversation(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        // The context path owns the open and publication state machines.
        Box::pin(self.open_conversation_with_context(agent, None, now)).await
    }

    pub(super) async fn open_conversation_with_context(
        &self,
        agent: Agent,
        prepared: Option<AgentContext>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        // Prepared retention can attach only to the conversation already
        // established by its owning Sandbox operation. StartAgent owns cold Open.
        if agent.work.warm_conversation_id.is_none() {
            return Err(SandboxStoreError::Unavailable(
                "Agent startup requires its scoped StartAgent operation".into(),
            ));
        }
        let started = tokio::time::Instant::now();
        let attempt_now = now;
        let mut timing = super::startup_timing::StartupTiming::new(&agent);
        let context = match match prepared {
            Some(context) => self.prepared_open_context(&agent, context).await,
            None => self.startup_context(&agent).await,
        } {
            Ok(context) => context,
            Err(failure) => {
                return self
                    .handle_failure(agent, failure, now + started.elapsed())
                    .await
            }
        };
        timing.completed("open_context");
        if agent.conversation.conversation_id.is_some()
            || agent.conversation.runtime_generation.is_some()
        {
            return self
                .handle_context_failure(
                    &context,
                    agent,
                    WorkerFailure::terminal(
                        "agent_conversation_state_invalid",
                        "an unopened starting agent already has runtime identity",
                    ),
                    now,
                )
                .await;
        }
        let request = initial_open_request(&agent, &context);
        let evidence = request_evidence(
            AgentWorkStep::OpenConversation,
            &request.operation_id,
            &request.request_sha256,
        );
        let mut agent = self
            .prepare_side_effect(
                agent,
                &evidence,
                None,
                &context.sandbox,
                now + started.elapsed(),
            )
            .await?;
        timing.completed("open_intent");
        let authority_fence = claimed_fence(&agent, &self.config.holder)?;
        let opened = self
            .attach_retained_startup(
                &mut agent,
                &context,
                authority_fence,
                &request,
                now + started.elapsed(),
            )
            .await;
        timing.completed("open_runtime");
        let startup_timing = timing.finish();
        let agent_id = agent.id.clone();
        self.retain_startup_timing(&agent_id, startup_timing);
        let now = now + started.elapsed();
        let (channel, updates) = match opened {
            Ok(opened) => opened,
            Err(failure) => {
                return self
                    .handle_context_failure(&context, agent, failure, now)
                    .await
            }
        };
        let conversation_id = match valid_conversation_id(channel.conversation_id) {
            Ok(id) => id,
            Err(failure) => {
                return self
                    .handle_context_failure(&context, agent, failure, now)
                    .await
            }
        };
        let generation = 1;
        let attachment = match self.attach(
            &agent,
            conversation_id.clone(),
            generation,
            channel.input,
            updates,
        ) {
            Ok(attachment) => attachment,
            Err(failure) => {
                return self
                    .handle_context_failure(&context, agent, failure, now)
                    .await
            }
        };
        let result = async {
            let published = self
                .publish_prepared_open_ready(&agent, &context, &evidence, &attachment, now)
                .await;
            match published {
                Ok(true) => {
                    tracing::info!(agent_id = %agent.id, "Prepared Agent Open and Ready published atomically");
                    return self
                        .publish_prepared_connection(
                            &agent,
                            &context,
                            &attachment,
                            attempt_now + started.elapsed(),
                        )
                        .await;
                }
                Err(SandboxStoreError::Conflict) => {
                    tracing::info!(agent_id = %agent.id, outcome = "conflict", "Prepared Agent publication selected ordinary readiness checks");
                    return self
                        .retain_completed_open_after_conflict(
                            &agent,
                            &context.sandbox,
                            &request,
                            &attachment,
                            attempt_now + started.elapsed(),
                        )
                        .await;
                }
                Err(error) => return Err(error),
                Ok(false) => {
                    tracing::info!(agent_id = %agent.id, outcome = "ineligible", "Prepared Agent publication selected ordinary readiness checks");
                }
            }
            self.startup_progress(
                agent,
                AgentWorkStep::PublishReady,
                now,
                evidence,
                Some((conversation_id, generation)),
                &context.sandbox,
            )
            .await
        }
        .await;
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                self.dependencies.registry.rollback(&attachment);
                Err(error)
            }
        }
    }

    pub(super) async fn publish_ready(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let context = match self.startup_context(&agent).await {
            Ok(context) => context,
            Err(failure) => {
                return self
                    .handle_failure(agent, failure, now + started.elapsed())
                    .await
            }
        };
        if let Err(detail) = layer2_core::sandbox::desktop_creation::prepare_desktop(
            self.dependencies.adapter.as_ref(),
            &agent,
            &context.sandbox,
        )
        .await
        {
            return self
                .handle_context_failure(
                    &context,
                    agent,
                    WorkerFailure::retryable("desktop_preparation_unavailable", detail),
                    now + started.elapsed(),
                )
                .await;
        }
        let target = match live_target(&agent) {
            Ok(target) => target,
            Err(failure) => {
                return self
                    .handle_context_failure(&context, agent, failure, now + started.elapsed())
                    .await
            }
        };
        let authority_fence = claimed_fence(&agent, &self.config.holder)?;
        let attachment = match self
            .dependencies
            .registry
            .attachment(&target, authority_fence)
        {
            Ok(Some(attachment)) => attachment,
            Ok(None) => match self.reattach(&agent, &context, &target).await {
                Ok(attachment) => attachment,
                Err(failure) => {
                    return self
                        .handle_context_failure(&context, agent, failure, now + started.elapsed())
                        .await
                }
            },
            Err(error) => {
                return self
                    .handle_context_failure(
                        &context,
                        agent,
                        registry_failure(error),
                        now + started.elapsed(),
                    )
                    .await;
            }
        };
        let result = self
            .retry_startup_publication(
                agent,
                &context.sandbox,
                now + started.elapsed(),
                |current, at| self.publish_ready_once(current, &context, &target, at),
            )
            .await;
        if result.is_err() {
            self.dependencies.registry.rollback(&attachment);
        }
        result
    }
}
