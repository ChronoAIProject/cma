use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use super::super::deployment::provider_request_identity;
use super::{HostedMutation, InMemoryHostedBackend, MemoryRuntime, WorkspaceRecoveryRequests};
use crate::provider::ProviderSandboxRequest;
use crate::wire::v4::{
    BootstrapRuntimeRequest, InstallSkillRequest, PreparedAgentResources, PublishedWorkspace,
    RotateCredentialRequest,
};
use crate::wire::{ResponseFrame, WireFailure, WireOperation};
use crate::{
    AdapterError, AgentHomePlan, AgentSlot, CommandReceipt, ConversationId, RuntimeHandle,
    RuntimeLifecycle, RuntimeObservation,
};
use serde::Serialize;
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct CredentialRequests {
    bootstrap: Mutex<Vec<(RuntimeHandle, BootstrapRuntimeRequest)>>,
    rotations: Mutex<Vec<(RuntimeHandle, RotateCredentialRequest)>>,
}

impl CredentialRequests {
    pub(super) fn record_bootstrap(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapRuntimeRequest,
    ) {
        self.bootstrap
            .lock()
            .unwrap()
            .push((handle.clone(), request.clone()));
    }

    pub(super) fn record_rotation(
        &self,
        handle: &RuntimeHandle,
        request: &RotateCredentialRequest,
    ) {
        self.rotations
            .lock()
            .unwrap()
            .push((handle.clone(), request.clone()));
    }
}

#[derive(Default)]
pub(super) struct InstallSkillRequests(Mutex<Vec<(RuntimeHandle, InstallSkillRequest)>>);

impl InstallSkillRequests {
    pub(super) fn record(&self, handle: &RuntimeHandle, request: &InstallSkillRequest) {
        self.0
            .lock()
            .unwrap()
            .push((handle.clone(), request.clone()));
    }
}

#[derive(Default)]
pub(super) struct LostLifecycleResponses(Mutex<BTreeMap<RuntimeHandle, BTreeSet<String>>>);

impl LostLifecycleResponses {
    pub(super) fn take(&self, handle: &RuntimeHandle, rt_op_id: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .get_mut(handle)
            .is_some_and(|operations| operations.remove(rt_op_id))
    }
}

pub(super) struct OpenCompleteReplyPause {
    committed: oneshot::Sender<()>,
    resume: oneshot::Receiver<()>,
}

impl OpenCompleteReplyPause {
    pub(super) async fn wait(self) {
        let _ = self.committed.send(());
        let _ = self.resume.await;
    }
}

#[derive(Default)]
pub(super) struct OpenCompleteReplyPauses(
    Mutex<BTreeMap<(RuntimeHandle, String), OpenCompleteReplyPause>>,
);

impl OpenCompleteReplyPauses {
    pub(super) fn take(
        &self,
        handle: &RuntimeHandle,
        rt_op_id: &str,
    ) -> Option<OpenCompleteReplyPause> {
        self.0
            .lock()
            .unwrap()
            .remove(&(handle.clone(), rt_op_id.to_owned()))
    }
}

/// Observable in-memory state used by Layer 2 lifecycle tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InMemoryRuntimeSnapshot {
    pub request: ProviderSandboxRequest,
    pub credential_delivered: bool,
    pub workspaces: BTreeMap<String, PublishedWorkspace>,
    pub worktrees: BTreeMap<(String, String), PreparedAgentResources>,
    pub homes: BTreeMap<AgentSlot, AgentHomePlan>,
    pub agents: BTreeMap<AgentSlot, ConversationId>,
}

impl MemoryRuntime {
    pub(super) fn snapshot(&self) -> InMemoryRuntimeSnapshot {
        InMemoryRuntimeSnapshot {
            request: self.request.clone(),
            credential_delivered: self.credential_delivered,
            workspaces: self.workspaces.clone(),
            worktrees: self.worktrees.clone(),
            homes: self.homes.clone(),
            agents: self
                .agents
                .iter()
                .filter(|(_, agent)| agent.running)
                .map(|(slot, agent)| (slot.clone(), agent.conversation_id.clone()))
                .collect(),
        }
    }
}

impl InMemoryHostedBackend {
    /// Signal when the exact OpenAgentComplete effect is settled, and hold its
    /// reply until the fixture sends or drops the resume sender.
    #[doc(hidden)]
    pub fn pause_open_agent_complete_reply(
        &self,
        handle: &RuntimeHandle,
        rt_op_id: &str,
    ) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (committed, arrival) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        self.open_complete_reply_pauses
            .get_or_init(OpenCompleteReplyPauses::default)
            .0
            .lock()
            .unwrap()
            .insert(
                (handle.clone(), rt_op_id.to_owned()),
                OpenCompleteReplyPause { committed, resume },
            );
        (arrival, release)
    }

    /// Record subsequent bootstrap and rotation requests for fixture assertions.
    /// Request values contain credentials and should only be recorded in tests.
    #[doc(hidden)]
    pub fn record_credential_requests(&self) {
        self.credential_requests
            .get_or_init(CredentialRequests::default);
    }

    #[doc(hidden)]
    pub fn bootstrap_requests(&self) -> Vec<(RuntimeHandle, BootstrapRuntimeRequest)> {
        self.credential_requests
            .get()
            .map(|requests| requests.bootstrap.lock().unwrap().clone())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn rotate_credential_requests(&self) -> Vec<(RuntimeHandle, RotateCredentialRequest)> {
        self.credential_requests
            .get()
            .map(|requests| requests.rotations.lock().unwrap().clone())
            .unwrap_or_default()
    }

    /// Record subsequent typed skill-install requests for fixture assertions.
    #[doc(hidden)]
    pub fn record_install_skill_requests(&self) {
        self.install_skill_requests
            .get_or_init(InstallSkillRequests::default);
    }

    #[doc(hidden)]
    pub fn install_skill_requests(&self) -> Vec<(RuntimeHandle, InstallSkillRequest)> {
        self.install_skill_requests
            .get()
            .map(|requests| requests.0.lock().unwrap().clone())
            .unwrap_or_default()
    }

    /// Record subsequent restore and workspace initialization requests in backend entry order.
    /// Restore requests contain credentials and should only be recorded in tests.
    #[doc(hidden)]
    pub fn record_workspace_recovery_requests(&self) {
        self.workspace_recovery_requests
            .get_or_init(WorkspaceRecoveryRequests::default);
    }

    #[doc(hidden)]
    pub fn workspace_recovery_requests(&self) -> Vec<(RuntimeHandle, HostedMutation)> {
        self.workspace_recovery_requests
            .get()
            .map(|requests| requests.lock().unwrap().clone())
            .unwrap_or_default()
    }

    /// Suppress delivery once when this runtime successfully applies the mutation.
    #[doc(hidden)]
    pub fn lose_next_lifecycle_response(&self, handle: &RuntimeHandle, rt_op_id: &str) {
        self.lost_lifecycle_responses
            .get_or_init(LostLifecycleResponses::default)
            .0
            .lock()
            .unwrap()
            .entry(handle.clone())
            .or_default()
            .insert(rt_op_id.to_owned());
    }

    pub(super) fn queued_failure(&self, operation: WireOperation) -> Option<WireFailure> {
        let mut failures = self.failures.lock().expect("in-memory failure queue lock");
        let index = failures
            .iter()
            .position(|failure| failure.operation == operation)?;
        failures.remove(index)
    }

    pub(super) fn take_lost_response(&self, operation: WireOperation) -> bool {
        let mut responses = self
            .lost_responses
            .lock()
            .expect("in-memory lost-response queue lock");
        let Some(index) = responses.iter().position(|queued| *queued == operation) else {
            return false;
        };
        responses.remove(index);
        true
    }
}

pub(super) fn memory_observation(
    handle: &RuntimeHandle,
    request: &ProviderSandboxRequest,
) -> crate::Result<RuntimeObservation> {
    let identity = provider_request_identity(request)?;
    Ok(RuntimeObservation {
        sandbox_id: identity.sandbox_id,
        generation: identity.generation,
        handle: handle.clone(),
        image_sha256: identity.image_sha256,
        spec_fingerprint: identity.spec_fingerprint,
        runtime_contract: identity.runtime_contract,
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    })
}

pub(super) fn reclaim(
    runtimes: &mut BTreeMap<RuntimeHandle, MemoryRuntime>,
    observation: &RuntimeObservation,
) -> crate::Result<Option<MemoryRuntime>> {
    let Some(runtime) = runtimes.get(&observation.handle) else {
        return Ok(None);
    };
    if memory_observation(&observation.handle, &runtime.request)? != *observation {
        return Err(AdapterError::Rejected(
            "provider runtime changed after it was observed".into(),
        ));
    }
    Ok(runtimes.remove(&observation.handle))
}

pub(super) fn require_credential(runtime: &MemoryRuntime) -> crate::Result<()> {
    if runtime.credential_delivered {
        Ok(())
    } else {
        Err(AdapterError::Rejected(
            "runtime credential is not ready".into(),
        ))
    }
}

pub(super) async fn check_authority(slot: Option<&AgentSlot>) -> crate::Result<()> {
    if let Some(authority) = crate::owner_protocol::current_authority() {
        if slot.is_none_or(|slot| authority.owner().agent_id != slot.as_str()) {
            return Err(AdapterError::AccessRevoked);
        }
        authority.check().await?;
    }
    Ok(())
}

pub(super) fn require_current_authority() -> crate::Result<()> {
    if crate::owner_protocol::current_authority().is_some_and(|authority| !authority.is_current()) {
        return Err(AdapterError::AccessRevoked);
    }
    Ok(())
}

pub(super) fn refused<T>(operation: WireOperation, code: &str) -> crate::Result<T> {
    Err(AdapterError::Rejected(format!("{operation:?}: {code}")))
}

pub(super) fn successful_commands(commands: &[String]) -> Vec<CommandReceipt> {
    let empty = digest(&[]);
    commands
        .iter()
        .enumerate()
        .map(|(index, _)| CommandReceipt {
            index: u32::try_from(index).unwrap_or(u32::MAX),
            exit_code: 0,
            stdout_sha256: empty.clone(),
            stderr_sha256: empty.clone(),
        })
        .collect()
}

pub(super) fn runtime_home(runtime: &MemoryRuntime) -> &str {
    runtime
        .request
        .env
        .get("CHRONO_RUNTIME_HOME")
        .map(String::as_str)
        .unwrap_or("/home/cma")
}

pub(super) fn safe_name(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

pub(super) fn safe_identity(value: &str) -> bool {
    value.len() <= 64 && !value.starts_with('.') && safe_name(value)
}

pub(super) fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn fingerprint(value: &impl Serialize) -> crate::Result<String> {
    serde_json::to_vec(value)
        .map(|bytes| digest(&bytes))
        .map_err(|error| AdapterError::Rejected(format!("encode replay request: {error}")))
}

pub(super) fn digest(bytes: &[u8]) -> String {
    let bytes = Sha256::digest(bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn channel(conversation_id: Option<String>) -> crate::ConversationChannel {
    crate::ConversationChannel {
        input: crate::ConversationInputSender::spawn(1, |_| async { Ok(()) }),
        conversation_id,
    }
}

pub(super) fn inspect(
    runtime: &MemoryRuntime,
    request: crate::RuntimeStatusRequest,
) -> crate::Result<ResponseFrame> {
    request.validate()?;
    let identity = runtime_identity(runtime)?;
    if identity.sandbox_id != request.sandbox_id
        || identity.generation != request.generation
        || identity.home_identity != request.home_identity
    {
        return refused(
            WireOperation::RuntimeStatus,
            "runtime_status_identity_invalid",
        );
    }
    let status = crate::RuntimeStatus {
        agent_filesystem: false,
        agent_attachment_upload: false,
        agent_skill_install: true,
        agent_skill_upgrade: true,
        agent_model_catalog: true,
        agent_browser: false,
        exact_github_credential_route: false,
        github_repository_scope: false,
        sandbox_id: request.sandbox_id.clone(),
        generation: request.generation,
        home_identity: request.home_identity.clone(),
        boot_id: runtime.boot_id.clone(),
        installation_ready: runtime.installation_ready,
        credential_ready: runtime.credential_delivered,
        restore_pending: false,
        agent_processes: runtime
            .agents
            .values()
            .filter(|agent| agent.running)
            .count()
            .try_into()
            .map_err(|_| AdapterError::Rejected("invalid agent process count".into()))?,
    };
    status.validate_for(&request)?;
    Ok(ResponseFrame::RuntimeStatus(status))
}

pub(super) fn runtime_identity(
    runtime: &MemoryRuntime,
) -> crate::Result<crate::wire::v4::RuntimeIdentity> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    let identity = provider_request_identity(&runtime.request)?;
    let home_identity = runtime
        .request
        .env
        .get("CHRONO_RUNTIME_HOME_IDENTITY")
        .cloned()
        .unwrap_or_else(|| {
            URL_SAFE_NO_PAD.encode(Sha256::digest(format!(
                "memory-home:{}",
                identity.sandbox_id
            )))
        });
    Ok(crate::wire::v4::RuntimeIdentity {
        sandbox_id: identity.sandbox_id,
        generation: identity.generation,
        home_identity,
        boot_id: runtime.boot_id.clone(),
    })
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
                authority_fence: 1,
                boot_id: receiver.boot_id,
                rt_op_id: agent.rt_op_id.clone(),
                conversation_id: opened.conversation_id.clone(),
                stream_id: Some(agent.output_stream_id),
            }
        };
        let request = attach(opened.cwd);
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
                adapter.reconnect_agent(&handle, 2, &request, conversation_id, updates.clone()),
            )
            .await;
            assert!(matches!(result, Err(AdapterError::Rejected(_))));
            assert_eq!(
                backend.runtimes.lock().await[&handle].agents[&opened.agent_id].connection_fence,
                0
            );
        }
        let channel = with_hosted_attachment_identity(
            identity,
            adapter.reconnect_agent(&handle, 2, &request, conversation_id, updates),
        )
        .await
        .unwrap();
        assert_eq!(channel.conversation_id.as_deref(), Some(conversation_id));
        assert_eq!(backend.snapshot(&handle).await.unwrap().agents.len(), 2);
    }
}
