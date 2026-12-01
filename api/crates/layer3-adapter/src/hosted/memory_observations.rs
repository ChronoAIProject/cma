use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::{process, workspace, InMemoryHostedBackend, MemoryAgent, MutationScope};
use crate::wire::v4::{
    InitializeWorkspaceFailureEvidence, InitializeWorkspaceRequest, InitializeWorkspaceResponse,
    OpenAgentCompleteRequest, OpenAgentCompleteResponse,
};
use crate::{
    AdapterError, AgentSlot, ContentBlock, ConversationChannel, ConversationId, ConversationInput,
    ConversationInputSender, PromptIdentity, RuntimeHandle,
};

/// One receiver call and its result. A pending call has no result yet.
#[doc(hidden)]
#[derive(Clone)]
pub struct InMemoryMutationObservation<Request, Response> {
    pub handle: RuntimeHandle,
    pub request: Request,
    pub response: Option<crate::Result<Response>>,
}

/// A recoverable prompt accepted by an attached in-memory receiver.
#[doc(hidden)]
#[derive(Clone)]
pub struct InMemoryPromptAcceptance {
    pub handle: RuntimeHandle,
    pub slot: AgentSlot,
    pub authority_fence: u64,
    pub conversation_id: ConversationId,
    pub prompt_id: PromptIdentity,
    pub content: Vec<ContentBlock>,
}

struct MutationTrace<Request, Response>(Mutex<Vec<InMemoryMutationObservation<Request, Response>>>);

impl<Request, Response> Default for MutationTrace<Request, Response> {
    fn default() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl<Request: Clone, Response: Clone> MutationTrace<Request, Response> {
    fn record(&self, handle: &RuntimeHandle, request: &Request) -> usize {
        let mut calls = self.0.lock().unwrap();
        let entry = calls.len();
        calls.push(InMemoryMutationObservation {
            handle: handle.clone(),
            request: request.clone(),
            response: None,
        });
        entry
    }

    fn complete(&self, entry: usize, response: &crate::Result<Response>) {
        self.0.lock().unwrap()[entry].response = Some(response.clone());
    }

    fn calls(&self) -> Vec<InMemoryMutationObservation<Request, Response>> {
        self.0.lock().unwrap().clone()
    }
}

type PromptKey = (RuntimeHandle, AgentSlot, PromptIdentity);

#[derive(Default)]
struct PromptObservations {
    acceptances: Vec<InMemoryPromptAcceptance>,
    lost_acknowledgements: HashSet<PromptKey>,
}

#[derive(Default)]
pub(super) struct MemoryObservations {
    initialize_workspace: MutationTrace<InitializeWorkspaceRequest, InitializeWorkspaceResponse>,
    workspace_source_refusals: Mutex<HashMap<String, &'static str>>,
    open_agent_complete: MutationTrace<OpenAgentCompleteRequest, OpenAgentCompleteResponse>,
    prompts: Mutex<PromptObservations>,
}

impl InMemoryHostedBackend {
    /// Enable receiver observations before dispatching fixture calls.
    #[doc(hidden)]
    pub fn record_receiver_observations(&self) {
        self.observations.get_or_init(MemoryObservations::default);
    }

    /// Discard the next admitted initialization for this Workspace with a synthetic source error.
    #[doc(hidden)]
    pub fn refuse_next_workspace_initialization(&self, workspace_id: &str, reason: &'static str) {
        self.observations
            .get_or_init(MemoryObservations::default)
            .workspace_source_refusals
            .lock()
            .unwrap()
            .insert(workspace_id.to_owned(), reason);
    }

    #[doc(hidden)]
    pub fn initialize_workspace_observations(
        &self,
    ) -> Vec<InMemoryMutationObservation<InitializeWorkspaceRequest, InitializeWorkspaceResponse>>
    {
        self.observations
            .get()
            .map(|observations| observations.initialize_workspace.calls())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn open_agent_complete_observations(
        &self,
    ) -> Vec<InMemoryMutationObservation<OpenAgentCompleteRequest, OpenAgentCompleteResponse>> {
        self.observations
            .get()
            .map(|observations| observations.open_agent_complete.calls())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn prompt_acceptances(&self) -> Vec<InMemoryPromptAcceptance> {
        self.observations
            .get()
            .map(|observations| observations.prompts.lock().unwrap().acceptances.clone())
            .unwrap_or_default()
    }

    /// Lose one reply after accepting the exact prompt. Enable before attaching.
    #[doc(hidden)]
    pub fn lose_next_prompt_acknowledgement(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        prompt_id: &PromptIdentity,
    ) {
        self.observations
            .get_or_init(MemoryObservations::default)
            .prompts
            .lock()
            .unwrap()
            .lost_acknowledgements
            .insert((handle.clone(), slot.clone(), prompt_id.clone()));
    }

    pub(super) async fn observe_initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &InitializeWorkspaceRequest,
    ) -> crate::Result<InitializeWorkspaceResponse> {
        let observations = self.observations.get();
        let trace = observations.map(|obs| &obs.initialize_workspace);
        let entry = trace.map(|trace| trace.record(handle, request));
        let workspace = &request.request.workspace;
        let response = self
            .mutate(
                handle,
                MutationScope::Workspace(workspace.workspace_id.clone()),
                "initialize_workspace",
                request,
                |runtime, payload| {
                    workspace::initialize(runtime, payload, || {
                        if let Some(reason) = observations.and_then(|obs| {
                            obs.workspace_source_refusals
                                .lock()
                                .unwrap()
                                .remove(&workspace.workspace_id)
                        }) {
                            return Err(AdapterError::InitializeWorkspaceDiscarded(
                                InitializeWorkspaceFailureEvidence {
                                    rt_op_id: payload.rt_op_id.clone(),
                                    workspace_id: workspace.workspace_id.clone(),
                                    name: workspace.name.clone(),
                                    authority_fence: request.authority_fence,
                                    reason: crate::ingress_budget::diagnostic::text(reason),
                                },
                            ));
                        }
                        Ok(())
                    })
                },
            )
            .await
            .map_err(|error| match error {
                // A settled discard is re-enveloped at the currently accepted fence.
                AdapterError::InitializeWorkspaceDiscarded(mut evidence) => {
                    evidence.authority_fence = request.authority_fence;
                    AdapterError::InitializeWorkspaceDiscarded(evidence)
                }
                error => error,
            });
        if let Some((trace, entry)) = trace.zip(entry) {
            trace.complete(entry, &response);
        }
        response
    }

    pub(super) async fn observe_open_complete(
        &self,
        handle: &RuntimeHandle,
        request: &OpenAgentCompleteRequest,
    ) -> crate::Result<OpenAgentCompleteResponse> {
        let trace = self.observations.get().map(|obs| &obs.open_agent_complete);
        let entry = trace.map(|trace| trace.record(handle, request));
        let mut pause = None;
        let fence = request.authority_fence;
        let response = match MutationScope::agent(request, &request.request.resources.agent_id) {
            Ok(scope) => {
                self.mutate(
                    handle,
                    scope,
                    "open_agent_complete",
                    request,
                    |runtime, request| {
                        let receipt = process::open(runtime, request, fence)?;
                        pause = self
                            .open_complete_reply_pauses
                            .get()
                            .and_then(|pauses| pauses.take(handle, &request.rt_op_id));
                        Ok(receipt)
                    },
                )
                .await
            }
            Err(error) => Err(error),
        };
        if let Some((trace, entry)) = trace.zip(entry) {
            trace.complete(entry, &response);
        }
        if response.is_ok() {
            if let Some(pause) = pause {
                pause.wait().await;
            }
        }
        response
    }

    pub(super) fn observed_channel(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        agent: &mut MemoryAgent,
    ) -> ConversationChannel {
        let conversation_id = Some(agent.conversation_id.0.to_string());
        let input = if self.observations.get().is_some() {
            let attachment = Arc::new(());
            agent.observed_attachment = Some(attachment.clone());
            let backend = self.clone();
            let handle = handle.clone();
            let slot = slot.clone();
            let conversation = agent.conversation_id.clone();
            let fence = agent.connection_fence;
            ConversationInputSender::spawn(1, move |input| {
                let backend = backend.clone();
                let handle = handle.clone();
                let slot = slot.clone();
                let conversation_id = conversation.clone();
                let attachment = attachment.clone();
                async move {
                    let ConversationInput::RecoverablePrompt { content, prompt_id } = input else {
                        return Ok(());
                    };
                    let prompt = InMemoryPromptAcceptance {
                        handle,
                        slot,
                        authority_fence: fence,
                        conversation_id,
                        prompt_id,
                        content,
                    };
                    backend.accept_observed_prompt(prompt, &attachment).await
                }
            })
        } else {
            ConversationInputSender::spawn(1, |_| async { Ok(()) })
        };
        ConversationChannel {
            input,
            conversation_id,
        }
    }

    async fn accept_observed_prompt(
        &self,
        prompt: InMemoryPromptAcceptance,
        attachment: &Arc<()>,
    ) -> crate::Result<()> {
        let runtimes = self.runtimes.lock().await;
        let live = runtimes
            .get(&prompt.handle)
            .and_then(|runtime| runtime.agents.get(&prompt.slot))
            .is_some_and(|agent| {
                agent.running
                    && agent.accepted_fence <= prompt.authority_fence
                    && agent
                        .observed_attachment
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, attachment))
            });
        if !live {
            return Err(AdapterError::PromptNotWritten(
                "in-memory prompt attachment was superseded".into(),
            ));
        }
        let mut prompts = self.observations.get().unwrap().prompts.lock().unwrap();
        let key = (
            prompt.handle.clone(),
            prompt.slot.clone(),
            prompt.prompt_id.clone(),
        );
        prompts.acceptances.push(prompt);
        if prompts.lost_acknowledgements.remove(&key) {
            return Err(AdapterError::Unavailable(
                "in-memory prompt acknowledgement lost after acceptance".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::lifecycle_tests::{bootstrap_request, envelope, fixture, open_request};
    use super::*;
    use crate::wire::v4::InitializeWorkspacePayload;
    use crate::{AgentOpenRequest, ConversationSendOutcome, RuntimeOptions, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_receiver_observes_prompt_acceptance_before_losing_acknowledgement() {
        let (adapter, backend, handle, receiver) = fixture().await;
        adapter
            .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "prompt-fixture"))
            .await
            .unwrap();
        let opened = adapter
            .open_agent_complete(&handle, &open_request(&receiver, "prompt-slot"))
            .await
            .unwrap()
            .receipt;
        let slot = opened.resources.agent_id;
        let conversation = opened.conversation_id.0.as_ref();
        let attach = AgentOpenRequest::new(
            "prompt-fixture-attach",
            RuntimeOptions {
                working_directory: opened.resources.worktree_path,
                home_directory: opened.resources.home,
                slot: slot.clone(),
                ..Default::default()
            },
            Some(conversation.to_owned()),
        );
        let prompt = |sequence| ConversationInput::RecoverablePrompt {
            content: vec![ContentBlock::from("fixture prompt")],
            prompt_id: PromptIdentity::new(conversation, 1, sequence),
        };
        let (updates, _receiver) = tokio::sync::mpsc::channel(1);
        let unobserved = adapter
            .reconnect_agent(&handle, 1, &attach, conversation, updates.clone())
            .await
            .unwrap();
        unobserved.input.send(prompt(1)).await.unwrap();
        assert!(backend.prompt_acceptances().is_empty());

        let lost = PromptIdentity::new(conversation, 1, 2);
        backend.lose_next_prompt_acknowledgement(&handle, &slot, &lost);
        let first = adapter
            .reconnect_agent(&handle, 2, &attach, conversation, updates.clone())
            .await
            .unwrap();
        let current = adapter
            .reconnect_agent(&handle, 2, &attach, conversation, updates.clone())
            .await
            .unwrap();
        assert!(matches!(
            first.input.send_classified(prompt(2)).await,
            ConversationSendOutcome::PreWriteFailure(AdapterError::PromptNotWritten(_))
        ));
        assert!(backend.prompt_acceptances().is_empty());
        assert!(matches!(
            current.input.send_classified(prompt(2)).await,
            ConversationSendOutcome::Ambiguous(AdapterError::Unavailable(_))
        ));
        let accepted = backend.prompt_acceptances();
        let [accepted] = accepted.as_slice() else {
            panic!("receiver must record exactly one acceptance");
        };
        assert_eq!(
            (&accepted.handle, &accepted.slot, accepted.authority_fence),
            (&handle, &slot, 2)
        );
        assert_eq!(accepted.conversation_id.0.as_ref(), conversation);
        assert_eq!(accepted.prompt_id, lost);
        assert!(
            matches!(&accepted.content[..], [ContentBlock::Text(text)] if text.text == "fixture prompt")
        );
        let replacement = adapter
            .reconnect_agent(&handle, 3, &attach, conversation, updates)
            .await
            .unwrap();
        assert!(matches!(
            replacement.input.send_classified(prompt(2)).await,
            ConversationSendOutcome::WriteConfirmed
        ));
        assert_eq!(backend.prompt_acceptances().len(), 2);
    }

    #[tokio::test]
    async fn v4_hosted_receiver_observes_typed_workspace_and_open_readbacks() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "observed-lifecycle");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        backend.record_receiver_observations();
        let mut workspace = bootstrap.request.default_workspace;
        workspace.name = "observed".into();
        workspace.workspace_id = "observed-workspace".into();
        let initialize = envelope(
            &receiver,
            None,
            1,
            InitializeWorkspacePayload {
                rt_op_id: super::super::state::digest(b"observed-workspace"),
                workspace,
                setup: bootstrap.request.install,
            },
        );
        backend
            .refuse_next_workspace_initialization("observed-workspace", "repository_ref_not_found");
        let refused = adapter
            .initialize_workspace(&handle, &initialize)
            .await
            .unwrap_err();
        let AdapterError::InitializeWorkspaceDiscarded(evidence) = &refused else {
            panic!("receiver must report the exact Workspace discard");
        };
        assert_eq!(evidence.rt_op_id, initialize.request.rt_op_id);
        assert_eq!(evidence.workspace_id, "observed-workspace");
        assert_eq!(evidence.name, "observed");
        assert_eq!(evidence.authority_fence, 1);
        assert_eq!(evidence.reason, "repository_ref_not_found");
        let mut replay = initialize.clone();
        replay.authority_fence = 2;
        assert!(matches!(
            adapter.initialize_workspace(&handle, &replay).await,
            Err(AdapterError::InitializeWorkspaceDiscarded(evidence)) if evidence.authority_fence == 2
        ));
        assert!(!backend
            .snapshot(&handle)
            .await
            .unwrap()
            .workspaces
            .contains_key("observed"));
        let mut replacement = initialize.clone();
        replacement.authority_fence = 3;
        replacement.provenance.as_mut().unwrap().originating_fence = 3;
        replacement.request.rt_op_id =
            super::super::state::digest(b"observed-workspace-replacement");
        let initialized = adapter
            .initialize_workspace(&handle, &replacement)
            .await
            .unwrap();
        let mut invalid = initialize.clone();
        invalid.authority_fence = 3;
        invalid.request.setup.commands.push("fixture".into());
        let refusal = adapter.initialize_workspace(&handle, &invalid).await;
        assert!(matches!(
            refusal,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        let workspace_calls = backend.initialize_workspace_observations();
        assert_eq!(workspace_calls.len(), 4);
        assert_eq!(workspace_calls[0].request, initialize);
        assert_eq!(workspace_calls[0].response, Some(Err(refused)));
        assert_eq!(workspace_calls[2].response, Some(Ok(initialized)));
        assert_eq!(workspace_calls[3].request, invalid);
        assert!(matches!(
            workspace_calls[3].response,
            Some(Err(AdapterError::OperationIdentityConflict(_)))
        ));

        let mut opening = open_request(&receiver, "observed-slot");
        let opened = adapter
            .open_agent_complete(&handle, &opening)
            .await
            .unwrap();
        opening.authority_fence = 2;
        let replayed = adapter
            .open_agent_complete(&handle, &opening)
            .await
            .unwrap();
        let open_calls = backend.open_agent_complete_observations();
        assert_eq!(open_calls.len(), 2);
        assert_eq!(open_calls[0].handle, handle);
        assert_eq!(open_calls[0].response, Some(Ok(opened)));
        assert_eq!(open_calls[1].request, opening);
        assert_eq!(open_calls[1].response, Some(Ok(replayed)));
    }
}
