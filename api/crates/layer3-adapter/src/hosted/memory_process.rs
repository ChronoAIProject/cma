use super::state::{runtime_home, safe_identity};
use super::{MemoryAgent, MemoryRuntime};
use crate::wire::v4::{
    AgentProcessPlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, PreparedAgentResources,
    PurgeAgentSlotPayload, PurgeAgentSlotReceipt, ReopenAgent, Reopened,
};
use crate::{AdapterError, AgentSlot, ConversationId};
use uuid::Uuid;

pub(super) fn open(
    runtime: &mut MemoryRuntime,
    request: &OpenAgentCompletePayload,
    fence: u64,
) -> crate::Result<OpenAgentCompleteReceipt> {
    super::preparation::require_preparation(runtime)?;
    let resources =
        super::mutations::plan_resources(runtime, &request.resources, &request.rt_op_id)?;
    let conversation_name = format!(
        "conversation\0{}\0{}\0{}",
        runtime.boot_id,
        request.rt_op_id,
        resources.agent_id.as_str()
    );
    let conversation_id = ConversationId::new(
        Uuid::new_v5(&Uuid::NAMESPACE_OID, conversation_name.as_bytes()).to_string(),
    );
    super::mutations::publish_resources(runtime, &request.rt_op_id, &request.resources, &resources);
    publish_process(
        runtime,
        &request.rt_op_id,
        &resources,
        &conversation_id,
        &request.launch,
        fence,
    );
    Ok(OpenAgentCompleteReceipt {
        provider_wait_ms: None,
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id,
    })
}

pub(super) fn adopt_prepared(
    runtime: &mut MemoryRuntime,
    request: &PrepareAgentResourcesPayload,
    fence: u64,
) -> crate::Result<PrepareAgentResourcesReceipt> {
    super::bootstrap::validate_replacement(runtime, &request.credential)?;
    validate_launch(runtime, &request.launch)?;
    validate_conversation(&request.conversation_id)?;
    let target = &request.resources.worktree;
    let mismatch = || {
        AdapterError::OperationIdentityConflict(
            "prepared agent resources or conversation differ from the retained identity".into(),
        )
    };
    let stored = runtime
        .worktrees
        .get(&(target.workspace.clone(), target.name.clone()))
        .ok_or_else(mismatch)?;
    let worktree_operation =
        super::super::agent_resources::worktree_branch_operation(&target.name, &stored.branch)
            .ok_or_else(mismatch)?;
    let resources =
        super::mutations::expected_resources(runtime, &request.resources, worktree_operation)?;
    let home = runtime
        .homes
        .get(&resources.agent_id)
        .ok_or_else(mismatch)?;
    if !runtime.installation_ready
        || stored != &resources
        || runtime.restored_conversations.get(&resources.agent_id) != Some(&request.conversation_id)
    {
        return Err(mismatch());
    }
    let requested_home = super::mutations::agent_home_plan(&request.rt_op_id, &request.resources);
    let home_matches = home.payload_sha256() == requested_home.request_sha256;
    let output_stream_id = if let Some(agent) =
        runtime.agents.get_mut(&resources.agent_id).filter(|agent| {
            agent.running
                && agent.boot_id == runtime.boot_id
                && agent.launch == request.launch
                && home_matches
        }) {
        agent.rt_op_id.clone_from(&request.rt_op_id);
        agent.accepted_fence = fence;
        agent.output_stream_id
    } else {
        publish_process(
            runtime,
            &request.rt_op_id,
            &resources,
            &request.conversation_id,
            &request.launch,
            fence,
        )
    };
    runtime
        .homes
        .insert(resources.agent_id.clone(), requested_home);
    super::bootstrap::publish_credential(runtime, &request.credential);
    Ok(PrepareAgentResourcesReceipt {
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id: request.conversation_id.clone(),
        output_stream_id,
    })
}

pub(super) fn reopen(
    runtime: &mut MemoryRuntime,
    rt_op_id: &str,
    agent: &ReopenAgent,
    fence: u64,
) -> crate::Result<Reopened> {
    super::state::require_credential(runtime)?;
    validate_launch(runtime, &agent.launch)?;
    validate_conversation(&agent.conversation_id)?;
    let resource = runtime.worktrees.values().find(|resource| {
        resource.agent_id == agent.agent_id
            && resource.worktree_path == agent.cwd
            && resource.home == agent.home
    });
    let Some(resource) = resource.cloned() else {
        return Err(AdapterError::Rejected(
            "retained agent paths do not match".into(),
        ));
    };
    if !runtime.homes.contains_key(&agent.agent_id)
        || runtime.restored_conversations.get(&agent.agent_id) != Some(&agent.conversation_id)
    {
        return Err(AdapterError::Rejected(
            "retained agent conversation does not match".into(),
        ));
    }
    if runtime
        .agents
        .get(&agent.agent_id)
        .is_some_and(|agent| agent.running)
    {
        return Err(AdapterError::OperationIdentityConflict(
            "agent slot is already live".into(),
        ));
    }
    publish_process(
        runtime,
        rt_op_id,
        &resource,
        &agent.conversation_id,
        &agent.launch,
        fence,
    );
    Ok(Reopened {
        agent_id: agent.agent_id.clone(),
        conversation_id: agent.conversation_id.clone(),
    })
}

fn publish_process(
    runtime: &mut MemoryRuntime,
    rt_op_id: &str,
    resources: &PreparedAgentResources,
    conversation: &ConversationId,
    launch: &AgentProcessPlan,
    fence: u64,
) -> Uuid {
    let stream_name = format!(
        "{}\0{}\0{}",
        runtime.boot_id,
        rt_op_id,
        resources.agent_id.as_str()
    );
    let output_stream_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, stream_name.as_bytes());
    runtime
        .restored_conversations
        .insert(resources.agent_id.clone(), conversation.clone());
    runtime.agents.insert(
        resources.agent_id.clone(),
        MemoryAgent {
            conversation_id: conversation.clone(),
            rt_op_id: rt_op_id.to_owned(),
            boot_id: runtime.boot_id.clone(),
            accepted_fence: fence,
            prepared_probe_fence: 0,
            launch: launch.clone(),
            output_stream_id,
            running: true,
            connection_fence: 0,
            observed_attachment: None,
            updates: tokio::sync::mpsc::channel(1).0,
        },
    );
    output_stream_id
}

pub(super) fn purge_request(
    runtime: &mut MemoryRuntime,
    request: &PurgeAgentSlotPayload,
    workspace_id: &str,
) -> crate::Result<PurgeAgentSlotReceipt> {
    if !safe_identity(request.slot.as_str()) {
        return Err(AdapterError::Rejected("invalid agent slot".into()));
    }
    if let Some(worktree) = &request.worktree {
        if !safe_identity(&worktree.workspace) || !safe_identity(&worktree.name) {
            return Err(AdapterError::Rejected(
                "invalid agent worktree target".into(),
            ));
        }
        let mismatch = match runtime.worktree_bindings.get(&request.slot) {
            Some(recorded) => recorded.worktree != *worktree,
            None => runtime
                .worktrees
                .contains_key(&(worktree.workspace.clone(), worktree.name.clone())),
        };
        if mismatch {
            return Err(AdapterError::OperationIdentityConflict(
                "purge target differs from the recorded agent worktree".into(),
            ));
        }
    }
    purge(runtime, &request.slot, workspace_id);
    Ok(PurgeAgentSlotReceipt {
        rt_op_id: request.rt_op_id.clone(),
        slot: request.slot.clone(),
    })
}

pub(super) fn purge(runtime: &mut MemoryRuntime, slot: &AgentSlot, workspace_id: &str) {
    runtime.agents.remove(slot);
    runtime
        .worktrees
        .retain(|_, resource| &resource.agent_id != slot);
    runtime.homes.remove(slot);
    runtime.worktree_bindings.remove(slot);
    runtime.restored_conversations.remove(slot);
    runtime
        .purged_slots
        .insert(slot.clone(), workspace_id.to_owned());
}

pub(super) fn validate_launch(
    runtime: &MemoryRuntime,
    launch: &AgentProcessPlan,
) -> crate::Result<()> {
    if launch.program.is_empty()
        || launch.program.contains('\0')
        || launch.args.iter().any(|arg| arg.contains('\0'))
    {
        return Err(AdapterError::Rejected("invalid agent process plan".into()));
    }
    let env = &runtime.request.env;
    let github_proxy = env
        .get("CHRONO_PLATFORM_BASE_URL")
        .is_some_and(|url| !url.trim().is_empty());
    let mut github_config = None;
    for (name, value) in &launch.env {
        if name.is_empty()
            || value.contains('\0')
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(AdapterError::Rejected("invalid agent environment".into()));
        }
        let configured = env.get(name).map(String::as_str);
        let expected = match name.as_str() {
            "HOME" => Some(runtime_home(runtime)),
            "PATH" => configured.or(Some("/home/cma/.local/bin:/usr/local/bin:/usr/bin:/bin")),
            "GH_HOST" if github_proxy => Some("github.com"),
            "GH_TOKEN" if github_proxy => Some("local-proxy-no-credential-needed"),
            "GH_PROMPT_DISABLED" if github_proxy => Some("1"),
            "GH_CONFIG_DIR" if github_proxy => Some(
                github_config
                    .get_or_insert_with(|| {
                        env.get("CHRONO_RUNTIME_STATE_ROOT").map_or_else(
                            || format!("/var/lib/cma-runtime/{}/gh", env["CHRONO_SANDBOX_ID"]),
                            |state| format!("{state}/gh"),
                        )
                    })
                    .as_str(),
            ),
            _ => configured,
        };
        let reserved = matches!(name.as_str(), "HOME" | "PATH")
            || name.starts_with("CHRONO_")
            || name.starts_with("NYXID_")
            || github_proxy
                && matches!(
                    name.as_str(),
                    "GH_CONFIG_DIR"
                        | "GH_HOST"
                        | "GH_TOKEN"
                        | "GH_PROMPT_DISABLED"
                        | "CMA_GITHUB_ACCESS_PATH"
                );
        if reserved && expected != Some(value.as_str()) {
            return Err(AdapterError::Rejected(
                "agent environment conflicts with a reserved variable".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_conversation(conversation: &ConversationId) -> crate::Result<()> {
    let id: &str = conversation.0.as_ref();
    if id.is_empty() || id.len() > 512 || id.trim() != id || id.chars().any(char::is_control) {
        return Err(AdapterError::Rejected(
            "invalid agent conversation identity".into(),
        ));
    }
    Ok(())
}

pub(super) fn expected_home(runtime: &MemoryRuntime, slot: &AgentSlot) -> String {
    format!(
        "{}/.cma/agents/{}/home",
        runtime_home(runtime),
        slot.as_str()
    )
}

pub(super) fn stop(runtime: &mut MemoryRuntime, slot: &AgentSlot) -> crate::Result<()> {
    if !safe_identity(slot.as_str()) {
        return Err(AdapterError::Rejected("invalid agent slot".into()));
    }
    if let Some(agent) = runtime.agents.get_mut(slot) {
        agent.running = false;
    }
    Ok(())
}

#[cfg(test)]
mod attachment_tests {
    use super::super::lifecycle_tests;
    use crate::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
    use crate::{AdapterError, SandboxAdapter};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn v4_hosted_reconnect_requires_the_recorded_worktree() {
        let (adapter, backend, handle, receiver) = lifecycle_tests::fixture().await;
        adapter
            .bootstrap_runtime(
                &handle,
                &lifecycle_tests::bootstrap_request(&receiver, "fixture-attach"),
            )
            .await
            .unwrap();
        let (opened, _) = lifecycle_tests::open(&adapter, &handle, &receiver, "first").await;
        let (sibling, _) = lifecycle_tests::open(&adapter, &handle, &receiver, "sibling").await;
        let mut replay = lifecycle_tests::open_request(&receiver, "first");
        replay.authority_fence = 2;
        adapter.open_agent_complete(&handle, &replay).await.unwrap();
        let (updates, _receiver) = mpsc::channel(1);
        let conversation_id = opened.conversation_id.0.as_ref();
        let attach = |working_directory| {
            crate::AgentOpenRequest::new(
                "fixture-attach-first",
                crate::RuntimeOptions {
                    working_directory,
                    home_directory: opened.home.clone(),
                    slot: opened.agent_id.clone(),
                    ..Default::default()
                },
                Some(conversation_id.to_owned()),
            )
        };
        assert!(matches!(
            adapter
                .reconnect_agent(
                    &handle,
                    2,
                    &attach(sibling.cwd),
                    conversation_id,
                    updates.clone()
                )
                .await,
            Err(AdapterError::Rejected(_))
        ));
        let identity = {
            let runtimes = backend.runtimes.lock().await;
            let agent = &runtimes[&handle].agents[&opened.agent_id];
            HostedAttachmentIdentity {
                runtime: handle.clone(),
                slot: opened.agent_id.clone(),
                authority_fence: agent.accepted_fence,
                boot_id: receiver.boot_id.clone(),
                rt_op_id: agent.rt_op_id.clone(),
                conversation_id: opened.conversation_id.clone(),
                stream_id: Some(agent.output_stream_id),
            }
        };
        let request = attach(opened.cwd);
        assert!(matches!(
            adapter
                .reconnect_agent(&handle, 1, &request, conversation_id, updates.clone())
                .await,
            Err(AdapterError::StaleFence { current_fence: 2 })
        ));
        for wrong in [
            HostedAttachmentIdentity {
                runtime: crate::RuntimeHandle::new("other"),
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                slot: sibling.agent_id,
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                authority_fence: 3,
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                authority_fence: 0,
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                boot_id: "d".repeat(32),
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                rt_op_id: "e".repeat(64),
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                conversation_id: crate::ConversationId::new("other"),
                ..identity.clone()
            },
            HostedAttachmentIdentity {
                stream_id: Some(uuid::Uuid::nil()),
                ..identity.clone()
            },
        ] {
            let result = with_hosted_attachment_identity(
                wrong,
                adapter.reconnect_agent(&handle, 3, &request, conversation_id, updates.clone()),
            )
            .await;
            assert!(matches!(result, Err(AdapterError::Rejected(_))));
            assert_eq!(
                backend.runtimes.lock().await[&handle].agents[&opened.agent_id].connection_fence,
                0
            );
        }
        let channel = with_hosted_attachment_identity(
            identity.clone(),
            adapter.reconnect_agent(&handle, 3, &request, conversation_id, updates.clone()),
        )
        .await
        .unwrap();
        assert_eq!(channel.conversation_id.as_deref(), Some(conversation_id));
        replay.authority_fence = 4;
        let receipt = adapter.open_agent_complete(&handle, &replay).await.unwrap();
        assert_eq!(receipt.authority_fence, 4);
        let (replacement, _replacement_rx) = mpsc::channel(1);
        assert!(with_hosted_attachment_identity(
            HostedAttachmentIdentity {
                authority_fence: 3,
                ..identity.clone()
            },
            adapter.reconnect_agent(&handle, 4, &request, conversation_id, replacement.clone()),
        )
        .await
        .is_err());
        assert!(
            backend.runtimes.lock().await[&handle].agents[&opened.agent_id]
                .updates
                .same_channel(&updates)
        );
        with_hosted_attachment_identity(
            HostedAttachmentIdentity {
                authority_fence: receipt.authority_fence,
                ..identity
            },
            adapter.reconnect_agent(&handle, 4, &request, conversation_id, replacement.clone()),
        )
        .await
        .unwrap();
        assert!(
            backend.runtimes.lock().await[&handle].agents[&opened.agent_id]
                .updates
                .same_channel(&replacement)
        );
        assert_eq!(backend.snapshot(&handle).await.unwrap().agents.len(), 2);
    }
}
