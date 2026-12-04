use super::*;
use layer3_adapter::wire::v4::{AgentReopenOutcome, RuntimeIdentity};
#[cfg(test)]
use layer3_adapter::{
    hosted::{matching_sandbox_owner, with_acknowledged_sandbox_owner},
    owner_protocol::SandboxOwnerAcknowledgement,
    wire::v4::MutationProvenance,
};
use tokio::sync::oneshot;

pub(in crate::sandbox::worker_tests) struct OpenedProcess {
    pub pod: RuntimeHandle,
    pub receiver: RuntimeIdentity,
    pub operation_id: String,
    pub prior_agents: usize,
}

pub(super) struct ReopenReplyPause {
    entered: oneshot::Sender<OpenedProcess>,
    release: oneshot::Receiver<()>,
}

impl NativeBackend {
    pub(in crate::sandbox::worker_tests) fn pause_reopen_reply(
        &self,
    ) -> (oneshot::Receiver<OpenedProcess>, oneshot::Sender<()>) {
        let (entered, opened) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        let pause = ReopenReplyPause {
            entered,
            release: resume,
        };
        assert!(self
            .reopen_reply_pause
            .lock()
            .unwrap()
            .replace(pause)
            .is_none());
        (opened, release)
    }

    pub(super) async fn exchange_typed_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.record_agent_receiver_mutation(request);
        if let Some((transport, target)) = self.retirement_mutation(request) {
            use layer3_adapter::hosted::HostedControlTransport;
            return transport.exchange_mutation(&target, request).await;
        }
        if matches!(request, HostedMutation::Stop(_))
            && self.fail_close_transiently.load(Ordering::SeqCst)
        {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture stop was interrupted".into(),
            ));
        }
        if let HostedMutation::InitializeWorkspace(request) = request {
            if self.interrupted_workspace.load(Ordering::SeqCst) {
                self.workspace_initialization_requests
                    .lock()
                    .unwrap()
                    .push(request.clone());
                if self.discard_workspace.load(Ordering::SeqCst) {
                    self.calls.push("workspace-discarded");
                    let plan = &request.request.workspace;
                    return Err(layer3_adapter::AdapterError::InitializeWorkspaceDiscarded(
                        layer3_adapter::wire::v4::InitializeWorkspaceFailureEvidence {
                            rt_op_id: request.request.rt_op_id.clone(),
                            workspace_id: plan.workspace_id.clone(),
                            name: plan.name.clone(),
                            authority_fence: request.authority_fence,
                            reason: "fixture confirmed staging discard".into(),
                        },
                    ));
                }
                self.calls.push("workspace-indeterminate");
                return Err(layer3_adapter::AdapterError::Rejected(
                    "staged preparation has no completed identity metadata".into(),
                ));
            }
        }
        if matches!(
            request,
            HostedMutation::Bootstrap(_)
                | HostedMutation::RestoreAndReopen(_)
                | HostedMutation::RotateCredential(_)
        ) {
            self.credential_delivery_fault()?;
        }
        let pod = self.pod(handle).await?;
        let reopen_pause = if matches!(request, HostedMutation::RestoreAndReopen(_)) {
            self.reopen_reply_pause.lock().unwrap().take()
        } else {
            None
        };
        let prior_agents = if reopen_pause.is_some() {
            self.inner.snapshot(&pod).await?.agents.len()
        } else {
            0
        };
        let response = self
            .exchange_mutation_for_fixture_pod(handle, &pod, request)
            .await?;
        if let HostedMutationReceipt::RestoreAndReopen(batch) = &response {
            self.reopened_conversations.lock().unwrap().extend(
                batch
                    .receipt
                    .agents
                    .iter()
                    .filter_map(|outcome| match outcome {
                        AgentReopenOutcome::Reopened(reopened) => Some((
                            pod.clone(),
                            reopened.agent_id.clone(),
                            reopened.conversation_id.0.to_string(),
                        )),
                        AgentReopenOutcome::AgentFault(_) => None,
                    }),
            );
            if let Some(pause) = reopen_pause {
                let HostedMutation::RestoreAndReopen(request) = request else {
                    unreachable!("reopen receipt came from a different mutation");
                };
                let receiver = request.provenance.as_ref().unwrap().runtime.clone();
                pause
                    .entered
                    .send(OpenedProcess {
                        pod: pod.clone(),
                        receiver: receiver.clone(),
                        operation_id: batch.receipt.rt_op_id.clone(),
                        prior_agents,
                    })
                    .map_err(|_| absent())?;
                pause.release.await.map_err(|_| absent())?;
                let current = self.row.lock().await.as_ref().is_some_and(|row| {
                    row.observation.handle == *handle
                        && row.observation.generation == receiver.generation
                        && row.pod.as_ref() == Some(&pod)
                });
                if !current {
                    return Err(absent());
                }
                let status = RequestFrame::RuntimeStatus(layer3_adapter::RuntimeStatusRequest {
                    sandbox_id: receiver.sandbox_id,
                    generation: receiver.generation,
                    home_identity: receiver.home_identity,
                });
                if !matches!(self.inner.exchange(&pod, status).await?,
                    ResponseFrame::RuntimeStatus(status) if status.boot_id == receiver.boot_id)
                {
                    return Err(absent());
                }
            }
        }
        Ok(response)
    }

    #[cfg(test)]
    async fn exchange_mutation_for_fixture_pod(
        &self,
        provider_handle: &RuntimeHandle,
        pod: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        let effect = self.inner.exchange_mutation(pod, request);
        let Some(provenance) = mutation_provenance(request) else {
            return effect.await;
        };
        let Some(owner) = matching_sandbox_owner(provider_handle, &provenance.runtime)? else {
            return effect.await;
        };
        // The fixture uses a separate handle to address the same acknowledged receiver.
        let acknowledgement = SandboxOwnerAcknowledgement { owner };
        with_acknowledged_sandbox_owner(pod, &acknowledgement, effect).await
    }

    pub(super) async fn attach_typed_agent(
        &self,
        handle: &RuntimeHandle,
        target: (&AgentSlot, u64),
        conversation_id: &str,
        worktree_path: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let (slot, authority_fence) = target;
        self.record_agent_receiver_attachment();
        let pod = self.pod(handle).await?;
        let conversation = (pod.clone(), slot.clone(), conversation_id.to_owned());
        let reopened = self
            .reopened_conversations
            .lock()
            .unwrap()
            .contains(&conversation);
        if reopened {
            self.before_reopen(conversation_id, &updates).await?;
        }
        let mut channel = InMemoryHostedBackend::with_routed_attachment(
            handle,
            &pod,
            self.inner.attach_agent(
                &pod,
                slot,
                authority_fence,
                conversation_id,
                worktree_path,
                settings,
                updates,
            ),
        )
        .await?;
        if reopened {
            self.reopened_conversations
                .lock()
                .unwrap()
                .remove(&conversation);
        }
        let original = channel.input;
        let inputs = self.inputs.clone();
        channel.input = layer3_adapter::ConversationInputSender::spawn(8, move |input| {
            inputs.lock().unwrap().push(input.clone());
            let original = original.clone();
            async move { original.send(input).await }
        });
        Ok(channel)
    }
}

#[cfg(test)]
fn mutation_provenance(request: &HostedMutation) -> Option<&MutationProvenance> {
    match request {
        HostedMutation::Bootstrap(request) => request.provenance.as_ref(),
        HostedMutation::BootstrapPrepared(request) => request.provenance.as_ref(),
        HostedMutation::InitializeWorkspace(request) => request.provenance.as_ref(),
        HostedMutation::RemoveWorkspace(request) => request.provenance.as_ref(),
        HostedMutation::OpenComplete(request) => request.provenance.as_ref(),
        HostedMutation::PurgeSlot(request) => request.provenance.as_ref(),
        HostedMutation::RestoreAndReopen(request) => request.provenance.as_ref(),
        HostedMutation::PrepareResources(request) => request.provenance.as_ref(),
        HostedMutation::Restart(request) => request.provenance.as_ref(),
        HostedMutation::Stop(request) => request.provenance.as_ref(),
        HostedMutation::InstallSkill(request) => request.provenance.as_ref(),
        HostedMutation::RotateCredential(request) => request.provenance.as_ref(),
    }
}
