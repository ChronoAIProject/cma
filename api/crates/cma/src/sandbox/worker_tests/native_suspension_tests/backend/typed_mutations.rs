use super::*;
use layer3_adapter::wire::v4::AgentReopenOutcome;

impl NativeBackend {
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
        let response = self.inner.exchange_mutation(&pod, request).await?;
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
        }
        Ok(response)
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
        let mut channel = self
            .inner
            .attach_agent(
                &pod,
                slot,
                authority_fence,
                conversation_id,
                worktree_path,
                settings,
                updates,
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
