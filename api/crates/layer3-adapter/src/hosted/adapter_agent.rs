use super::exchange::require_mutation_receipt;
use super::*;
use crate::hosted::access_tools::startup_access;
use crate::hosted::hosted_control_transport::with_mutation_home;
use crate::wire::v4::{
    InstallSkillRequest, InstallSkillResponse, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    PurgeAgentSlotRequest, PurgeAgentSlotResponse, RestartAgentRequest, RestartAgentResponse,
};
use crate::ConversationId;

pub(super) async fn open_complete(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &OpenAgentCompleteRequest,
) -> crate::Result<OpenAgentCompleteResponse> {
    let state = adapter.verify_mutation_target(handle, request).await?;
    let access = startup_access(
        adapter,
        handle,
        request,
        (
            &request.request.rt_op_id,
            &request.request.resources.agent_id,
            None,
        ),
    )
    .await?;
    let transport = access.as_ref().map_or(request, |access| &access.transport);
    let response = with_mutation_home(
        handle,
        &state.home_directory,
        adapter.backend.open_agent_complete(handle, transport),
    )
    .await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    super::agent_resources::validate_receipt(
        &state.home_directory,
        &request.request.resources,
        &response.receipt.resources,
        Some(&request.request.rt_op_id),
    )?;
    if !valid_conversation(&response.receipt.conversation_id) {
        return Err(AdapterError::Rejected(
            "open returned an invalid conversation ID".into(),
        ));
    }
    if let Some(access) = &access {
        access
            .confirm(response.receipt.conversation_id.0.as_ref())
            .await?;
    }
    Ok(response)
}

pub(super) async fn purge(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &PurgeAgentSlotRequest,
) -> crate::Result<PurgeAgentSlotResponse> {
    adapter.verify_mutation_target(handle, request).await?;
    let response = adapter.backend.purge_agent_slot(handle, request).await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if response.receipt.slot != request.request.slot {
        return Err(AdapterError::Rejected(
            "purge returned another agent slot".into(),
        ));
    }
    Ok(response)
}

pub(super) async fn restart(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &RestartAgentRequest,
) -> crate::Result<RestartAgentResponse> {
    adapter.verify_mutation_target(handle, request).await?;
    let agent = &request.request.agent;
    let access = startup_access(
        adapter,
        handle,
        request,
        (
            &request.request.rt_op_id,
            &agent.agent_id,
            Some(agent.conversation_id.0.as_ref()),
        ),
    )
    .await?;
    let transport = access.as_ref().map_or(request, |access| &access.transport);
    let response = adapter.backend.restart_agent(handle, transport).await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    let reopened = &response.receipt.reopened;
    if reopened.agent_id != request.request.agent.agent_id
        || reopened.conversation_id != request.request.agent.conversation_id
        || !valid_conversation(&reopened.conversation_id)
    {
        return Err(AdapterError::Rejected(
            "restart returned another agent conversation".into(),
        ));
    }
    if let Some(access) = &access {
        access.confirm(reopened.conversation_id.0.as_ref()).await?;
    }
    Ok(response)
}

pub(super) async fn stop(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &crate::wire::v4::StopAgentRequest,
) -> crate::Result<crate::wire::v4::StopAgentResponse> {
    adapter.verify_mutation_target(handle, request).await?;
    let response = adapter.backend.stop_agent(handle, request).await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if response.receipt.slot != request.request.slot || response.receipt.live_processes != 0 {
        return Err(AdapterError::Rejected(
            "stop did not prove the exact slot is empty".into(),
        ));
    }
    Ok(response)
}

pub(super) fn valid_conversation(value: &ConversationId) -> bool {
    let id: &str = value.0.as_ref();
    !id.is_empty() && id.len() <= 512 && id.trim() == id && !id.chars().any(char::is_control)
}

pub(super) async fn install_skill(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    request: &InstallSkillRequest,
) -> crate::Result<InstallSkillResponse> {
    adapter.verify_mutation_target(handle, request).await?;
    let response = adapter.backend.install_skill(handle, request).await?;
    require_mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if response.receipt.installed
        != crate::AgentSkillInstallReceipt::from_request(&request.request.install)
    {
        return Err(AdapterError::Rejected(
            "runtime returned another skill installation".into(),
        ));
    }
    Ok(response)
}

pub(super) async fn reconnect_agent(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    authority_fence: u64,
    request: &AgentOpenRequest,
    (conversation_id, recovered_prompt, recovered_context): (
        &str,
        Option<crate::PromptIdentity>,
        Option<u64>,
    ),
    updates: mpsc::Sender<ConversationUpdate>,
) -> crate::Result<ConversationChannel> {
    if recovered_context.is_some_and(|sequence| sequence == 0)
        || recovered_context.is_some() && recovered_prompt.is_some()
    {
        return Err(AdapterError::Rejected(
            "invalid context recovery authority".into(),
        ));
    }
    if !valid_conversation(&ConversationId::new(conversation_id))
        || request
            .resume_conversation
            .as_deref()
            .is_some_and(|id| id != conversation_id)
        || authority_fence == 0
    {
        return Err(AdapterError::Rejected(
            "invalid retained attachment authority".into(),
        ));
    }
    adapter.validate_options(handle, &request.options).await?;
    let mut settings = adapter.runtime.open_settings(request)?;
    if settings.recovered_prompt.is_some() || settings.recovered_context_sequence.is_some() {
        return Err(AdapterError::Rejected(
            "runtime supplied prompt recovery authority".into(),
        ));
    }
    settings.recovered_prompt = recovered_prompt;
    settings.recovered_context_sequence = recovered_context;
    // Provider rendering has no authority to add channel tools. Only the
    // configured control-plane source can prove an eligible creation record.
    if settings.context_refresh.is_some()
        || settings.channel_tool.is_some()
        || settings.provider_tool.is_some()
        || settings.access_tool.is_some()
    {
        return Err(AdapterError::Rejected(
            "runtime supplied channel tool authority".into(),
        ));
    }
    let (channel_tool, provider_tool, access_tool) = tokio::join!(
        async {
            match &adapter.channel_tools {
                Some(source) => {
                    crate::reopen_diagnostics::measure("channel_tool", async {
                        tokio::time::timeout(
                            std::time::Duration::from_secs(5),
                            source.resolve(handle, request, authority_fence),
                        )
                        .await
                        .map_err(|_| {
                            AdapterError::Unavailable("channel tool authority timed out".into())
                        })?
                    })
                    .await
                }
                None => Ok(None),
            }
        },
        crate::reopen_diagnostics::measure("provider_tool", async {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                adapter.resolve_provider_tools(handle, request, authority_fence),
            )
            .await
            .map_err(|_| AdapterError::Unavailable("provider tool authority timed out".into()))?
        }),
        async {
            match &adapter.access_tools {
                Some(source) => {
                    crate::reopen_diagnostics::measure("access_tool", async {
                        tokio::time::timeout(
                            std::time::Duration::from_secs(5),
                            source.resolve(handle, request, authority_fence),
                        )
                        .await
                        .map_err(|_| {
                            AdapterError::Unavailable("access tool authority timed out".into())
                        })?
                    })
                    .await
                }
                None => Ok(None),
            }
        },
    );
    settings.channel_tool = channel_tool?;
    if let Some(binding) = &settings.channel_tool {
        binding.require_request(handle, request, authority_fence)?;
    }
    settings.provider_tool = provider_tool?;
    if settings.channel_tool.is_some() && settings.provider_tool.is_some() {
        return Err(AdapterError::Rejected(
            "Agent has conflicting tool authorities".into(),
        ));
    }
    let provider_tool = settings.provider_tool.clone();
    settings.access_tool = access_tool?;
    if let Some(binding) = &settings.access_tool {
        binding.require_request(handle, request, authority_fence)?;
    }
    let access_tool = settings.access_tool.clone();
    let tool_binding = settings.channel_tool.clone();
    if settings.own_credential != request.options.own_credential {
        return Err(AdapterError::Rejected(
            "agent runtime changed the requested credential ownership mode".into(),
        ));
    }
    settings.context_refresh = crate::reopen_diagnostics::measure(
        "context_binding",
        adapter.bind_context_refresh(handle, request, &settings),
    )
    .await?;
    let channel = adapter
        .backend
        .attach_agent(
            handle,
            &request.options.slot,
            authority_fence,
            conversation_id,
            &request.options.working_directory,
            settings,
            updates,
        )
        .await?;
    if channel.conversation_id.as_deref() != Some(conversation_id) {
        return Err(AdapterError::Rejected(
            "attachment returned another agent conversation".into(),
        ));
    }
    if let (Some(source), Some(binding)) = (&adapter.channel_tools, tool_binding) {
        let conversation = channel.conversation_id.as_deref().ok_or_else(|| {
            AdapterError::Rejected("channel tool session has no conversation identity".into())
        })?;
        super::super::tool_confirmation::confirm(|| source.confirm_open(&binding, conversation))
            .await?;
    }
    if let (Some(source), Some(binding)) = (&adapter.provider_tools, provider_tool) {
        let conversation = channel.conversation_id.as_deref().ok_or_else(|| {
            AdapterError::Rejected("provider tool session has no conversation identity".into())
        })?;
        super::super::tool_confirmation::confirm(|| source.confirm_open(&binding, conversation))
            .await?;
    }
    if let (Some(source), Some(binding)) = (&adapter.access_tools, access_tool) {
        let conversation = channel.conversation_id.as_deref().ok_or_else(|| {
            AdapterError::Rejected("access tool session has no conversation identity".into())
        })?;
        super::super::tool_confirmation::confirm(|| source.confirm_open(&binding, conversation))
            .await?;
    }
    Ok(channel)
}

#[cfg(test)]
mod launch_admission_tests {
    use crate::hosted::memory::lifecycle_tests::{bootstrap_request, fixture, open_request};
    use crate::{AdapterError, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_invalid_launch_does_not_displace_open_authority() {
        let (adapter, backend, handle, receiver) = fixture().await;
        adapter
            .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "launch-preflight"))
            .await
            .unwrap();
        let mut original = open_request(&receiver, "launch-preflight");
        let before = backend.snapshot(&handle).await.unwrap();
        for fault in ["invalid name", "HOME", "program"] {
            let mut invalid = original.clone();
            invalid.authority_fence = 8;
            let launch = &mut invalid.request.launch;
            if fault == "program" {
                launch.program.clear();
            } else {
                launch.env.insert(fault.into(), "/wrong-home".into());
            }
            assert!(matches!(
                adapter.open_agent_complete(&handle, &invalid).await,
                Err(AdapterError::Rejected(_))
            ));
            assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        }
        original.authority_fence = 2;
        adapter
            .open_agent_complete(&handle, &original)
            .await
            .unwrap();
        original.authority_fence = 1;
        original.request.launch.program.clear();
        assert_eq!(
            adapter.open_agent_complete(&handle, &original).await,
            Err(AdapterError::StaleFence { current_fence: 2 })
        );
    }
}

#[cfg(test)]
mod open_replay_tests {
    use crate::hosted::memory::lifecycle_tests::{
        bootstrap_request, credential, envelope, fixture, open_request,
    };
    use crate::wire::v4::{
        PrepareAgentResourcesPayload, ReopenAgent, RestartAgentPayload, StopAgentPayload,
    };
    use crate::{AdapterError, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_open_replay_requires_its_original_live_writer() {
        for replacement in ["stop", "restart", "prepare"] {
            let (adapter, backend, handle, receiver) = fixture().await;
            adapter
                .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "open-replay"))
                .await
                .unwrap();
            let mut request = open_request(&receiver, "writer");
            backend.lose_next_lifecycle_response(&handle, &request.request.rt_op_id);
            assert!(matches!(
                adapter.open_agent_complete(&handle, &request).await,
                Err(AdapterError::Unavailable(_))
            ));
            request.authority_fence = 2;
            let opened = adapter
                .open_agent_complete(&handle, &request)
                .await
                .unwrap();
            assert_eq!(opened.authority_fence, 2);
            let resource = opened.receipt.resources;
            let slot = resource.agent_id.clone();
            if replacement != "prepare" {
                adapter
                    .stop_agent(
                        &handle,
                        &envelope(
                            &receiver,
                            Some("workspace-id"),
                            3,
                            StopAgentPayload {
                                rt_op_id: "d".repeat(64),
                                slot: slot.clone(),
                            },
                        ),
                    )
                    .await
                    .unwrap();
            }
            match replacement {
                "restart" => {
                    adapter
                        .restart_agent(
                            &handle,
                            &envelope(
                                &receiver,
                                Some("workspace-id"),
                                4,
                                RestartAgentPayload {
                                    rt_op_id: "e".repeat(64),
                                    agent: ReopenAgent {
                                        agent_id: slot.clone(),
                                        conversation_id: opened.receipt.conversation_id,
                                        launch: request.request.launch.clone(),
                                        cwd: resource.worktree_path,
                                        home: resource.home,
                                    },
                                },
                            ),
                        )
                        .await
                        .unwrap();
                }
                "prepare" => {
                    adapter
                        .prepare_agent_resources(
                            &handle,
                            &envelope(
                                &receiver,
                                Some("workspace-id"),
                                4,
                                PrepareAgentResourcesPayload {
                                    rt_op_id: "f".repeat(64),
                                    credential: credential(),
                                    resources: request.request.resources.clone(),
                                    conversation_id: opened.receipt.conversation_id,
                                    launch: request.request.launch.clone(),
                                },
                            ),
                        )
                        .await
                        .unwrap();
                }
                _ => {}
            }
            let before = backend.snapshot(&handle).await.unwrap();
            request.authority_fence = 5;
            assert!(matches!(
                adapter.open_agent_complete(&handle, &request).await,
                Err(AdapterError::Unavailable(_))
            ));
            assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
            let lower_fence = envelope(
                &receiver,
                Some("workspace-id"),
                4,
                StopAgentPayload {
                    rt_op_id: "c".repeat(64),
                    slot,
                },
            );
            assert!(matches!(
                adapter.stop_agent(&handle, &lower_fence).await,
                Err(AdapterError::StaleFence { current_fence: 5 })
            ));
            assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        }
    }
}
