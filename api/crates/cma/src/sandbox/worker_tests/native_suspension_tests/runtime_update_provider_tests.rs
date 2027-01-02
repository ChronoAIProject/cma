use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{Agent, Sandbox};
use layer3_adapter::wire::v4::{
    AgentReopenOutcome, Reopened, RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest,
    RestoreAndReopenBatchResponse,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, ResourceReading, Result, RetainedStartupPolicyControl,
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade,
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStartupPolicyObservation, RuntimeStatus, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxAdapter, SandboxSpec,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex, OnceLock,
};

/// Work that a fixture performs while a boot is in progress.
pub(super) type BootHook = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RetainedTopology {
    pub(super) home_identity: String,
    pub(super) worktree: String,
    pub(super) workspace: String,
    pub(super) agent: String,
}

pub(super) struct UpdateRuntime {
    handle: RuntimeHandle,
    controller: String,
    sandbox_id: String,
    topology: RetainedTopology,
    state: Mutex<RuntimeState>,
    lose_suspend: AtomicBool,
    lose_upgrade: AtomicBool,
    lose_batch: AtomicBool,
    pub(super) refuse_status: AtomicBool,
    pub(super) refuse_upgrade: AtomicBool,
    pub(super) upgrade_attempts: AtomicUsize,
    pub(super) allow_fence: AtomicBool,
    held_resume_permit: OnceLock<String>,
    pub(super) hold_upgrade: AtomicBool,
    pub(super) hold_target_absence: AtomicBool,
    pub(super) lose_park: AtomicBool,
    cursor_change: Mutex<Option<(Arc<MongoSandboxStore>, Agent)>>,
    boot_hook: Mutex<Option<BootHook>>,
    stopped_inspection_hook: Mutex<Option<BootHook>>,
    pub(super) advance_version_after_target_suspend_read: AtomicBool,
    pub(super) target_suspend_versions: Mutex<Vec<(String, String)>>,
}

struct RuntimeState {
    generation: u64,
    boot: String,
    suspended: bool,
    image: String,
    target_version_advance: usize,
    suspend_keys: BTreeMap<u64, String>,
    upgrade_keys: BTreeMap<u64, String>,
    fenced_launches: BTreeSet<String>,
    park_key: Option<String>,
    batch: Option<RestoreAndReopenBatchReceipt>,
    batch_attempts: usize,
    batch_executions: usize,
}

impl UpdateRuntime {
    pub(super) fn new(sandbox: &Sandbox, agent: &Agent, lose_transitions: bool) -> Self {
        let runtime = sandbox.runtime.as_ref().unwrap();
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        let native = home.receipt.native_authority.as_ref().unwrap();
        Self {
            handle: RuntimeHandle::new(runtime.runtime_id.clone()),
            controller: native.sandbox_uid.clone(),
            sandbox_id: sandbox.id.to_string(),
            topology: RetainedTopology {
                home_identity: home.identity().unwrap(),
                worktree: agent.worktree_id.to_string(),
                workspace: agent.workspace_id.to_string(),
                agent: agent.id.to_string(),
            },
            state: Mutex::new(RuntimeState {
                generation: runtime.provision_generation.unwrap(),
                boot: runtime.boot_id.clone().unwrap(),
                suspended: false,
                image: runtime.runtime_version.clone(),
                target_version_advance: 0,
                suspend_keys: BTreeMap::new(),
                upgrade_keys: BTreeMap::new(),
                fenced_launches: BTreeSet::new(),
                park_key: None,
                batch: None,
                batch_attempts: 0,
                batch_executions: 0,
            }),
            lose_suspend: AtomicBool::new(lose_transitions),
            lose_upgrade: AtomicBool::new(lose_transitions),
            lose_batch: AtomicBool::new(true),
            refuse_status: AtomicBool::new(false),
            refuse_upgrade: AtomicBool::new(false),
            upgrade_attempts: AtomicUsize::new(0),
            allow_fence: AtomicBool::new(false),
            held_resume_permit: OnceLock::new(),
            hold_upgrade: AtomicBool::new(false),
            hold_target_absence: AtomicBool::new(false),
            lose_park: AtomicBool::new(false),
            cursor_change: Mutex::new(None),
            boot_hook: Mutex::new(None),
            stopped_inspection_hook: Mutex::new(None),
            advance_version_after_target_suspend_read: AtomicBool::new(false),
            target_suspend_versions: Mutex::new(Vec::new()),
        }
    }

    fn version(state: &RuntimeState) -> String {
        let own = if state.suspended { 2 } else { 1 };
        (own + state.target_version_advance).to_string()
    }

    pub(super) fn topology(&self) -> RetainedTopology {
        self.topology.clone()
    }

    pub(super) fn mutations(&self) -> (usize, usize, usize, usize) {
        let state = self.state.lock().unwrap();
        (
            state.suspend_keys.len(),
            state.upgrade_keys.len(),
            state.batch_attempts,
            state.batch_executions,
        )
    }

    pub(super) fn move_cursor_on_reply(&self, store: Arc<MongoSandboxStore>, agent: Agent) {
        *self.cursor_change.lock().unwrap() = Some((store, agent));
    }

    pub(super) fn closure(&self) -> (BTreeSet<String>, Option<String>) {
        let state = self.state.lock().unwrap();
        (state.fenced_launches.clone(), state.park_key.clone())
    }

    pub(super) fn accept_next_batch_reply(&self) {
        self.lose_batch.store(false, Ordering::SeqCst);
    }

    pub(super) fn lose_next_upgrade_reply(&self) {
        self.lose_upgrade.store(true, Ordering::SeqCst);
    }

    /// Run `hook` inside the next Resume or target launch, before it applies.
    pub(super) fn during_next_boot(&self, hook: BootHook) {
        *self.boot_hook.lock().unwrap() = Some(hook);
    }

    pub(super) fn after_next_stopped_inspection(&self, hook: BootHook) {
        *self.stopped_inspection_hook.lock().unwrap() = Some(hook);
    }

    async fn boot(&self) {
        let hook = self.boot_hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook.await;
        }
    }

    pub(super) fn hold_resume_permit(&self, operation_id: String) {
        self.held_resume_permit.set(operation_id).unwrap();
    }

    fn verify_home(&self, request: &RuntimeAdoptionRequest) {
        assert_eq!(request.handle, self.handle);
        assert_eq!(
            request
                .spec
                .home_volume
                .as_ref()
                .unwrap()
                .identity()
                .unwrap(),
            self.topology.home_identity,
        );
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for UpdateRuntime {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("Op 8 must reuse the existing provider object")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("the retained update does not inspect resource use")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("Op 8 must preserve the retained provider object")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> Result<layer3_adapter::ConversationChannel> {
        panic!("Batch reopen must not reconnect conversations individually")
    }

    async fn teardown_retained_runtime(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("Op 8 must preserve the retained Home")
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        self.verify_home(request);
        let mut state = self.state.lock().unwrap();
        if request.generation != state.generation
            || (action == RuntimeTransitionAction::Resume
                && self.held_resume_permit.get().map(String::as_str) == Some(operation_id))
        {
            return Err(AdapterError::Unavailable(
                "fixture cannot read a permit for this generation".into(),
            ));
        }
        if action == RuntimeTransitionAction::Suspend && state.suspended {
            return Err(AdapterError::AdmittedSandboxSpecDrift);
        }
        let version = Self::version(&state);
        if action == RuntimeTransitionAction::Suspend
            && state.image == super::super::TARGET
            && self
                .advance_version_after_target_suspend_read
                .swap(false, Ordering::SeqCst)
        {
            // A provider status write lands between observation and dispatch.
            state.target_version_advance += 1;
        }
        Ok(RuntimeTransitionPermit {
            runtime: self.handle.clone(),
            generation: request.generation,
            controller_uid: self.controller.clone(),
            resource_version: version,
            operation_id: operation_id.into(),
            action,
        })
    }

    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.verify_home(request);
        assert_eq!(permit.runtime, self.handle);
        assert_eq!(permit.action, RuntimeTransitionAction::Suspend);
        let mut state = self.state.lock().unwrap();
        assert_eq!(state.generation, request.generation);
        if !state.suspended {
            let actual = Self::version(&state);
            if state.image == super::super::TARGET {
                self.target_suspend_versions
                    .lock()
                    .unwrap()
                    .push((permit.resource_version.clone(), actual.clone()));
            }
            if permit.resource_version != actual {
                return Err(AdapterError::Rejected(
                    "admitted runtime transition version is no longer current".into(),
                ));
            }
        }
        if let Some(key) = state.suspend_keys.get(&request.generation) {
            assert_eq!(*key, permit.operation_id);
        } else {
            state.suspended = true;
            state
                .suspend_keys
                .insert(request.generation, permit.operation_id.clone());
        }
        if self.lose_suspend.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost Suspend acknowledgement".into(),
            ));
        }
        Ok(())
    }

    async fn resume_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        self.boot().await;
        self.verify_home(request);
        assert_eq!(permit.runtime, self.handle);
        assert_eq!(permit.action, RuntimeTransitionAction::Resume);
        assert_eq!(permit.generation, request.generation);
        assert_eq!(successor.spec.home_volume, request.spec.home_volume);
        let mut state = self.state.lock().unwrap();
        assert!(state.suspended);
        assert_eq!(state.generation, request.generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(state.image.as_str())
        );
        state.suspended = false;
        state.generation = successor.generation;
        state.boot = "c".repeat(32);
        state.batch = None;
        Ok(self.handle.clone())
    }

    async fn verify_suspended_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.verify_home(request);
        let state = self.state.lock().unwrap();
        if !state.suspended
            || state.generation != request.generation
            || request.expected_image.as_deref() != Some(state.image.as_str())
            || (state.image == super::super::TARGET
                && self.hold_target_absence.load(Ordering::SeqCst))
        {
            return Err(AdapterError::Unavailable(
                "fixture compute is still running".into(),
            ));
        }
        Ok(())
    }

    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.verify_home(request);
        if !self.allow_fence.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture awaits provider finality".into(),
            ));
        }
        assert_eq!(permit.runtime, self.handle);
        assert_eq!(permit.generation, request.generation);
        assert_eq!(permit.action, RuntimeTransitionAction::Resume);
        self.state
            .lock()
            .unwrap()
            .fenced_launches
            .insert(permit.operation_id.clone());
        Ok(())
    }

    fn retained_startup_policy(&self) -> Option<&dyn RetainedStartupPolicyControl> {
        Some(self)
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<layer3_adapter::RuntimeInspection>> {
        self.verify_home(request);
        let status = self.runtime_status(&request.handle).await?;
        assert_eq!(request.spec.sandbox_id, self.sandbox_id);
        assert_eq!(request.generation, status.generation);
        assert_eq!(
            request.expected_image.as_ref(),
            Some(&self.state.lock().unwrap().image)
        );
        Ok(Some(layer3_adapter::RuntimeInspection {
            observation: layer3_adapter::RuntimeObservation {
                sandbox_id: self.sandbox_id.clone(),
                generation: status.generation,
                handle: self.handle.clone(),
                image_sha256: "fixture-image".into(),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                lifecycle: layer3_adapter::RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(status),
        }))
    }

    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<RuntimeStatus> {
        assert_eq!(*handle, self.handle);
        if self.refuse_status.load(Ordering::SeqCst) {
            return Err(AdapterError::Rejected(
                "fixture receiver refused target boot".into(),
            ));
        }
        let state = self.state.lock().unwrap();
        assert!(!state.suspended);
        Ok(serde_json::from_value(serde_json::json!({
            "sandbox_id": self.sandbox_id,
            "generation": state.generation,
            "home_identity": self.topology.home_identity,
            "boot_id": state.boot,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": if state.batch.is_some() { 1 } else { 0 },
        }))
        .unwrap())
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> Result<RestoreAndReopenBatchResponse> {
        assert_eq!(*handle, self.handle);
        let identity = &request.provenance.as_ref().unwrap().runtime;
        let receipt = {
            let mut state = self.state.lock().unwrap();
            assert_eq!(identity.generation, state.generation);
            assert_eq!(identity.boot_id, state.boot);
            assert_eq!(identity.home_identity, self.topology.home_identity);
            state.batch_attempts += 1;
            if state.batch.is_none() {
                state.batch_executions += 1;
            }
            let receipt = state
                .batch
                .get_or_insert_with(|| RestoreAndReopenBatchReceipt {
                    rt_op_id: request.request.rt_op_id.clone(),
                    agents: request
                        .request
                        .agents
                        .iter()
                        .map(|slot| {
                            assert_eq!(slot.agent_id.as_str(), self.topology.agent);
                            AgentReopenOutcome::Reopened(Reopened {
                                agent_id: slot.agent_id.clone(),
                                conversation_id: slot.conversation_id.clone(),
                            })
                        })
                        .collect(),
                });
            assert_eq!(receipt.rt_op_id, request.request.rt_op_id);
            receipt.clone()
        };
        if self.lose_batch.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost the reopen batch reply".into(),
            ));
        }
        let cursor_change = self.cursor_change.lock().unwrap().take();
        if let Some((store, agent)) = cursor_change {
            store.advance_image_update_fixture_cursor(&agent).await;
        }
        Ok(RestoreAndReopenBatchResponse::new(
            request.authority_fence,
            receipt,
        ))
    }
}

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for UpdateRuntime {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor> {
        self.verify_suspended_runtime(request).await?;
        let predecessor = {
            let state = self.state.lock().unwrap();
            RetainedStartupPolicyPredecessor {
                uid: self.controller.clone(),
                resource_version: Self::version(&state),
                request_sha256: layer3_adapter::provider_request_digest(&(
                    &self.sandbox_id,
                    state.generation,
                    &state.image,
                    &self.topology.home_identity,
                ))?,
                home_identity: self.topology.home_identity.clone(),
                image: state.image.clone(),
                generation: state.generation,
                journal_recovery: false,
            }
        };
        let hook = self.stopped_inspection_hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook.await;
        }
        Ok(predecessor)
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle> {
        self.boot().await;
        self.verify_home(request);
        assert_eq!(successor.spec.home_volume, request.spec.home_volume);
        assert_eq!(successor.generation, admission.successor_generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(admission.target_image)
        );
        assert_eq!(admission.predecessor.uid, self.controller);
        self.upgrade_attempts.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state.lock().unwrap();
        assert!(!state.fenced_launches.contains(admission.operation_id));
        if self.hold_upgrade.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture did not apply the admitted launch".into(),
            ));
        }
        if let Some(key) = state.upgrade_keys.get(&successor.generation) {
            assert_eq!(key, admission.operation_id);
            assert_eq!(state.generation, successor.generation);
        } else {
            assert!(state.suspended);
            assert_eq!(state.generation, admission.predecessor.generation);
            state.suspended = false;
            state.generation = successor.generation;
            state.image = admission.target_image.into();
            state.boot = if state.upgrade_keys.is_empty() {
                "b"
            } else {
                "d"
            }
            .repeat(32);
            state
                .upgrade_keys
                .insert(successor.generation, admission.operation_id.into());
        }
        if self.refuse_upgrade.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Rejected(
                "runtime assignment refused by pod=fixture-pod pod_uid=target-pod exit_code=1 detail={\"error\":\"injected_bad_handshake\"}".into(),
            ));
        }
        if self.lose_upgrade.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost upgrade acknowledgement".into(),
            ));
        }
        Ok(self.handle.clone())
    }

    async fn park_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        let predecessor = self.inspect_retained_startup_policy(request).await?;
        assert_eq!(&predecessor, admission.predecessor);
        let mut state = self.state.lock().unwrap();
        assert!(state.suspended);
        assert!(state.park_key.is_none());
        assert_eq!(admission.successor_generation, state.generation + 1);
        assert_ne!(admission.target_image, state.image);
        state.generation = admission.successor_generation;
        state.image = admission.target_image.into();
        state.park_key = Some(admission.operation_id.into());
        if self.lose_park.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost the stopped image change acknowledgement".into(),
            ));
        }
        Ok(())
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> Result<RuntimeStartupPolicyObservation> {
        panic!("the image-update path verifies the admitted boot through runtime status")
    }
}
