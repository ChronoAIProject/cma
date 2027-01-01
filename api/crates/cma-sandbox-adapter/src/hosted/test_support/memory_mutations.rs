
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_mutations_binding {
    () => {
use super::state::{self, refused, require_credential, runtime_home, safe_identity, safe_name};
use super::{
    process, HostedBackend, HostedMutation, HostedMutationReceipt, InMemoryHostedBackend,
    MemoryRuntime, SlotBinding,
};
use crate::wire::v4::{
    self, AgentResourcePlan, InstallSkillPayload, InstallSkillReceipt, PreparedAgentResources,
};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, AgentHomePlan, ResourceReading, RuntimeHandle};

impl InMemoryHostedBackend {
    pub(super) async fn exchange_control(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        let operation = request.operation();
        self.requests
            .lock()
            .await
            .push((handle.clone(), request.clone()));
        if let Some(failure) = self.queued_failure(operation) {
            return Ok(ResponseFrame::Failure(failure));
        }

        let mut runtimes = self.runtimes.lock().await;
        let runtime = runtimes
            .get_mut(handle)
            .ok_or_else(|| AdapterError::Unavailable(format!("unknown runtime {}", handle.0)))?;
        let response = match request {
            RequestFrame::Browser(_) => return refused(operation, "browser_unsupported"),
            RequestFrame::BrowserControl(_) => return refused(operation, "browser_unsupported"),
            RequestFrame::UploadAgentAttachment(_) => {
                return refused(operation, "attachment_upload_unsupported");
            }
            RequestFrame::ListAgentFiles(_)
            | RequestFrame::ReadAgentFile(_)
            | RequestFrame::WriteAgentFile(_)
            | RequestFrame::RenameAgentFile(_)
            | RequestFrame::DeleteAgentFile(_) => {
                return refused(operation, "filesystem_unsupported");
            }
            RequestFrame::CacheSkillArchive(archive) => {
                require_credential(runtime)?;
                archive.validate()?;
                Ok(ResponseFrame::CacheSkillArchive {
                    sha256: archive.sha256,
                })
            }
            RequestFrame::Resources => Ok(ResponseFrame::Resources(ResourceReading {
                uptime_ms: 1,
                cpu_millis_limit: runtime
                    .request
                    .resource_limits
                    .get("cpu")
                    .and_then(|value| value.strip_suffix('m'))
                    .and_then(|value| value.parse().ok()),
                ..ResourceReading::default()
            })),
            RequestFrame::RuntimeStatus(request) => state::inspect(runtime, request),
            RequestFrame::PreparedAgentStatus(request) => {
                super::prepared_bootstrap::inspect_prepared_agent(runtime, request)
            }
            RequestFrame::ToolProxyStatus(_) => Err(AdapterError::Unsupported(
                "this runtime has no credential tool proxy".into(),
            )),
            #[allow(unreachable_patterns)] // The wire enum still includes retired lifecycle tags.
            _ => refused(operation, "unsupported_control_operation"),
        }?;
        if self.take_lost_response(operation) {
            return Err(AdapterError::Unavailable(format!(
                "{operation:?}: response lost after effect"
            )));
        }
        Ok(response)
    }

    /// Route fixture wrappers through the same admission and effect as the typed methods.
    pub(super) async fn dispatch_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        match request {
            HostedMutation::Bootstrap(request) => self
                .bootstrap_runtime(handle, request)
                .await
                .map(HostedMutationReceipt::Bootstrap),
            HostedMutation::BootstrapPrepared(request) => self
                .mutate(
                    handle,
                    super::MutationScope::Runtime,
                    "bootstrap_prepared_runtime",
                    request,
                    super::prepared_bootstrap::bootstrap_prepared,
                )
                .await
                .map(HostedMutationReceipt::BootstrapPrepared),
            HostedMutation::InitializeWorkspace(request) => self
                .initialize_workspace(handle, request)
                .await
                .map(HostedMutationReceipt::InitializeWorkspace),
            HostedMutation::RemoveWorkspace(request) => self
                .remove_workspace(handle, request)
                .await
                .map(HostedMutationReceipt::RemoveWorkspace),
            HostedMutation::OpenComplete(request) => self
                .open_agent_complete(handle, request)
                .await
                .map(HostedMutationReceipt::OpenComplete),
            HostedMutation::PurgeSlot(request) => self
                .purge_agent_slot(handle, request)
                .await
                .map(HostedMutationReceipt::PurgeSlot),
            HostedMutation::RestoreAndReopen(request) => self
                .restore_and_reopen_batch(handle, request)
                .await
                .map(HostedMutationReceipt::RestoreAndReopen),
            HostedMutation::PrepareResources(request) => self
                .prepare_agent_resources(handle, request)
                .await
                .map(HostedMutationReceipt::PrepareResources),
            HostedMutation::Restart(request) => self
                .restart_agent(handle, request)
                .await
                .map(HostedMutationReceipt::Restart),
            HostedMutation::Stop(request) => self
                .stop_agent(handle, request)
                .await
                .map(HostedMutationReceipt::Stop),
            HostedMutation::InstallSkill(request) => self
                .install_skill(handle, request)
                .await
                .map(HostedMutationReceipt::InstallSkill),
            HostedMutation::RotateCredential(request) => self
                .rotate_credential(handle, request)
                .await
                .map(HostedMutationReceipt::RotateCredential),
        }
    }
}

pub(super) fn plan_resources(
    runtime: &MemoryRuntime,
    plan: &AgentResourcePlan,
    worktree_operation: &str,
) -> crate::Result<PreparedAgentResources> {
    let key = (plan.worktree.workspace.clone(), plan.worktree.name.clone());
    if runtime.homes.contains_key(&plan.agent_id)
        || runtime.worktrees.contains_key(&key)
        || runtime
            .agents
            .get(&plan.agent_id)
            .is_some_and(|agent| agent.running)
    {
        return Err(AdapterError::Rejected(
            "agent slot or worktree is unavailable".into(),
        ));
    }
    expected_resources(runtime, plan, worktree_operation)
}

pub(super) fn expected_resources(
    runtime: &MemoryRuntime,
    plan: &AgentResourcePlan,
    worktree_operation: &str,
) -> crate::Result<PreparedAgentResources> {
    if !safe_identity(plan.agent_id.as_str())
        || !safe_identity(&plan.worktree.workspace)
        || !safe_identity(&plan.worktree.name)
        || runtime.purged_slots.contains_key(&plan.agent_id)
    {
        return Err(AdapterError::Rejected(
            "invalid or purged agent slot".into(),
        ));
    }
    let workspace = runtime
        .workspaces
        .get(&plan.worktree.workspace)
        .ok_or_else(|| AdapterError::Rejected("agent workspace is absent".into()))?;
    let base_commit = if plan.base == "HEAD" || plan.base.is_empty() {
        workspace.resolved_commit.clone()
    } else if crate::hosted::live::reply::valid_git_commit(&plan.base) {
        plan.base.clone()
    } else {
        return Err(AdapterError::Rejected(
            "agent worktree base is unresolved".into(),
        ));
    };
    validate_home(plan)?;
    Ok(PreparedAgentResources {
        agent_id: plan.agent_id.clone(),
        worktree_path: format!(
            "{}/{}/.worktrees/{}",
            runtime_home(runtime),
            plan.worktree.workspace,
            plan.worktree.name
        ),
        branch: format!("cma/{}-{worktree_operation}", plan.worktree.name),
        base_commit,
        home: process::expected_home(runtime, &plan.agent_id),
    })
}

fn validate_home(plan: &AgentResourcePlan) -> crate::Result<()> {
    let mut paths = std::collections::BTreeSet::new();
    if plan
        .files
        .iter()
        .map(|file| &file.path)
        .chain(plan.symlinks.iter().map(|link| &link.path))
        .any(|path| path.split('/').any(|part| !safe_name(part)) || !paths.insert(path))
        || plan.skills.iter().any(|skill| !safe_identity(&skill.id))
    {
        return Err(AdapterError::Rejected(
            "invalid agent home destination".into(),
        ));
    }
    Ok(())
}

pub(super) fn publish_resources(
    runtime: &mut MemoryRuntime,
    rt_op_id: &str,
    plan: &AgentResourcePlan,
    resources: &PreparedAgentResources,
) {
    runtime
        .homes
        .insert(plan.agent_id.clone(), agent_home_plan(rt_op_id, plan));
    runtime.worktree_bindings.insert(
        plan.agent_id.clone(),
        SlotBinding {
            workspace_id: runtime.workspaces[&plan.worktree.workspace]
                .workspace_id
                .clone(),
            worktree: plan.worktree.clone(),
        },
    );
    runtime.worktrees.insert(
        (plan.worktree.workspace.clone(), plan.worktree.name.clone()),
        resources.clone(),
    );
}

pub(super) fn agent_home_plan(rt_op_id: &str, plan: &AgentResourcePlan) -> AgentHomePlan {
    let mut home = AgentHomePlan {
        operation_id: rt_op_id.to_owned(),
        request_sha256: String::new(),
        agent_id: plan.agent_id.clone(),
        files: plan.files.clone(),
        symlinks: plan.symlinks.clone(),
        skills: plan.skills.clone(),
    };
    home.request_sha256 = home.payload_sha256();
    home
}

pub(super) fn install_skill(
    runtime: &mut MemoryRuntime,
    payload: &InstallSkillPayload,
) -> crate::Result<InstallSkillReceipt> {
    require_credential(runtime)?;
    let request = &payload.install;
    if !request.has_valid_sha256()
        || !safe_identity(request.agent_id.as_str())
        || !safe_identity(&request.skill.id)
    {
        return Err(AdapterError::Rejected("invalid skill installation".into()));
    }
    let home = runtime
        .homes
        .get_mut(&request.agent_id)
        .ok_or_else(|| AdapterError::Rejected("agent home is missing".into()))?;
    let installed = home
        .skills
        .iter_mut()
        .find(|skill| skill.id == request.skill.id);
    match (&request.upgrade, installed) {
        (Some(upgrade), Some(previous))
            if previous.id == upgrade.previous.id
                && previous.version == upgrade.previous.version
                && previous.archive_sha256 == upgrade.previous.archive_sha256 =>
        {
            *previous = request.skill.clone();
        }
        (None, None) => home.skills.push(request.skill.clone()),
        _ => {
            return Err(AdapterError::OperationIdentityConflict(
                "existing agent skill differs from the requested predecessor".into(),
            ));
        }
    }
    Ok(InstallSkillReceipt {
        rt_op_id: payload.rt_op_id.clone(),
        installed: crate::AgentSkillInstallReceipt::from_request(request),
    })
}

pub(super) trait MutationPayload {
    fn rt_op_id(&self) -> &str;
    fn fingerprint(&self) -> crate::Result<String>;

    fn observe_credential_request(
        _observations: &super::CredentialRequests,
        _handle: &RuntimeHandle,
        _request: &crate::wire::FencedRequest<Self>,
        _owner: Option<&crate::owner_protocol::SandboxTransportOwner>,
    ) where
        Self: Sized,
    {
    }

    fn workspace_name(&self) -> Option<&str> {
        None
    }

    fn before_admission(&self, _runtime: &MemoryRuntime) -> crate::Result<()> {
        Ok(())
    }

    fn validate_replay(
        &self,
        _runtime: &MemoryRuntime,
        _receipt: &serde_json::Value,
    ) -> crate::Result<()> {
        Ok(())
    }
}

macro_rules! mutation_payload {
    ($kind:ident) => {
        impl MutationPayload for v4::$kind {
            fn rt_op_id(&self) -> &str {
                &self.rt_op_id
            }

            fn fingerprint(&self) -> crate::Result<String> {
                state::fingerprint(self)
            }
        }
    };
    ($kind:ident, $payload:ident => $fingerprint:expr) => {
        impl MutationPayload for v4::$kind {
            fn rt_op_id(&self) -> &str {
                &self.rt_op_id
            }

            fn fingerprint(&self) -> crate::Result<String> {
                let $payload = self;
                state::fingerprint(&$fingerprint)
            }
        }
    };
}

mutation_payload!(BootstrapPreparedRuntimePayload);
mutation_payload!(InitializeWorkspacePayload);
mutation_payload!(RemoveWorkspacePayload);
impl MutationPayload for v4::OpenAgentCompletePayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        state::fingerprint(self)
    }

    fn workspace_name(&self) -> Option<&str> {
        Some(&self.resources.worktree.workspace)
    }

    fn before_admission(&self, runtime: &MemoryRuntime) -> crate::Result<()> {
        process::validate_launch(runtime, &self.launch)
    }

    fn validate_replay(
        &self,
        runtime: &MemoryRuntime,
        receipt: &serde_json::Value,
    ) -> crate::Result<()> {
        let receipt = serde_json::from_value(receipt.clone())
            .map_err(|_| AdapterError::Rejected("invalid stored Open receipt".into()))?;
        validate_open_replay(runtime, self, &receipt)
    }
}

impl MutationPayload for v4::PurgeAgentSlotPayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        state::fingerprint(self)
    }

    fn workspace_name(&self) -> Option<&str> {
        self.worktree
            .as_ref()
            .map(|worktree| worktree.workspace.as_str())
    }
}
mutation_payload!(RestartAgentPayload);
mutation_payload!(StopAgentPayload);
mutation_payload!(RestoreAndReopenBatchPayload, payload => (
    &payload.rt_op_id,
    credential_identity(&payload.credential),
    &payload.pending_dir_tombstones,
    &payload.agents,
));
impl MutationPayload for v4::PrepareAgentResourcesPayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        state::fingerprint(&(
            &self.rt_op_id,
            credential_identity(&self.credential),
            &self.resources,
            &self.conversation_id,
            &self.launch,
        ))
    }

    fn workspace_name(&self) -> Option<&str> {
        Some(&self.resources.worktree.workspace)
    }
}

impl MutationPayload for v4::InstallSkillPayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        if !self.install.has_valid_sha256() {
            return Err(AdapterError::Rejected(
                "invalid skill content fingerprint".into(),
            ));
        }
        // The capability URL can be refreshed while the archive identity stays pinned.
        state::fingerprint(&(
            &self.rt_op_id,
            &self.install.operation_id,
            &self.install.request_sha256,
        ))
    }
}

pub(super) fn credential_identity(
    credential: &v4::CredentialPlan,
) -> (Option<u64>, &Option<crate::GithubCredentialRoute>) {
    (credential.custody_generation, &credential.github_route)
}

fn validate_open_replay(
    runtime: &MemoryRuntime,
    request: &v4::OpenAgentCompletePayload,
    receipt: &v4::OpenAgentCompleteReceipt,
) -> crate::Result<()> {
    let target = &request.resources.worktree;
    let slot = &receipt.resources.agent_id;
    let binding = runtime.worktree_bindings.get(slot);
    let worktree = runtime
        .worktrees
        .get(&(target.workspace.clone(), target.name.clone()));
    if binding.is_some_and(|binding| binding.worktree == *target)
        && worktree == Some(&receipt.resources)
        && runtime.homes.contains_key(slot)
        && runtime.agents.get(slot).is_some_and(|agent| {
            agent.running
                && agent.boot_id == runtime.boot_id
                && agent.rt_op_id == receipt.rt_op_id
                && agent.conversation_id == receipt.conversation_id
                && agent.launch == request.launch
        })
    {
        return Ok(());
    }
    Err(AdapterError::Unavailable(
        "the original OpenAgentComplete writer is no longer live".into(),
    ))
}
    };
}
