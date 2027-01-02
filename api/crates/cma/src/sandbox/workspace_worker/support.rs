use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, TypedFailure, Workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
use layer3_adapter::{
    AdapterError, SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest,
};
use std::time::{Duration, SystemTime};

pub(super) fn workspace_effect_budget(
    lease: &ActiveOpLease,
) -> Result<Duration, SandboxStoreError> {
    if lease.phase != OpExecPhase::Executing {
        return Err(SandboxStoreError::Conflict);
    }
    let deadline_ms =
        u64::try_from(lease.deadline_at_ms).map_err(|_| SandboxStoreError::Conflict)?;
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(deadline_ms))
        .ok_or(SandboxStoreError::Conflict)?
        .duration_since(SystemTime::now())
        .map_err(|_| SandboxStoreError::Conflict)
}

pub(super) fn claimed_fence(workspace: &Workspace, holder: &str) -> Result<u64, SandboxStoreError> {
    workspace
        .work
        .lease
        .as_ref()
        .filter(|lease| lease.holder == holder)
        .map(|lease| lease.fence)
        .ok_or(SandboxStoreError::Conflict)
}

pub(super) fn workspace_mutation_provenance(
    workspace: &Workspace,
    parent: &Sandbox,
    originating_fence: u64,
) -> Result<MutationProvenance, SandboxStoreError> {
    if parent.id != workspace.sandbox_id
        || parent.owner != workspace.owner
        || (parent.status != SandboxStatus::Active && !workspace.profile_bootstrap_is_ready(parent))
        || !parent.credential.delivered
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.retirement_archive_pending()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = runtime
        .provision_generation
        .filter(|generation| {
            *generation != 0 && *generation == parent.lifecycle.runtime_generation_high_water
        })
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|boot| !boot.is_empty())
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let home_identity = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(MutationProvenance {
        originating_fence,
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation,
            home_identity,
            boot_id,
        },
        workspace_id: None,
    })
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn valid_prepare_receipt(
    request: &WorkspaceRequest,
    receipt: &WorkspaceReceipt,
    expected_path: &str,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.name == request.name
        && receipt.path == expected_path
        && valid_commit(&receipt.resolved_commit)
        && match &request.source {
            layer3_adapter::WorkspaceSource::RepositorySnapshot { reference, .. } => {
                receipt.source_commit.as_deref().is_some_and(valid_commit)
                    && (request.repository_connection_id.is_none()
                        || &receipt.source_commit == reference)
            }
            layer3_adapter::WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
                receipt.source_commit.as_ref() == Some(commit)
            }
            _ => receipt.source_commit.is_none(),
        }
}

pub(super) fn valid_setup_receipt(request: &WorkspaceSetupRequest, receipt: &SetupReceipt) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.commands.len() == request.commands.len()
        && receipt.commands.iter().enumerate().all(|(index, command)| {
            command.index == index as u32
                && command.exit_code == 0
                && valid_sha256(&command.stdout_sha256)
                && valid_sha256(&command.stderr_sha256)
        })
}

pub(super) fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug)]
pub(super) struct WorkerFailure {
    pub(super) observation: Option<layer3_adapter::workspace_prepare_observation::Observation>,
    pub(super) class: &'static str,
    pub(super) detail: &'static str,
    pub(super) retryable: bool,
    pub(super) custody_deferred: bool,
}

impl WorkerFailure {
    pub(super) fn retryable(detail: &'static str) -> Self {
        Self {
            observation: None,
            class: "workspace_dependency_unavailable",
            detail,
            retryable: true,
            custody_deferred: false,
        }
    }

    pub(super) fn custody_deferred(detail: &'static str) -> Self {
        Self {
            custody_deferred: true,
            ..Self::retryable(detail)
        }
    }

    pub(super) fn terminal(class: &'static str, detail: &'static str) -> Self {
        Self {
            observation: None,
            class,
            detail,
            retryable: false,
            custody_deferred: false,
        }
    }

    pub(super) fn invalid_receipt() -> Self {
        Self::terminal(
            "workspace_runtime_receipt_invalid",
            "runtime returned invalid workspace evidence",
        )
    }

    pub(super) fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: self.detail.into(),
        }
    }
}

pub(super) fn failure(error: AdapterError) -> WorkerFailure {
    match error {
        AdapterError::StaleFence { .. } => {
            WorkerFailure::retryable("Workspace runtime authority changed")
        }
        AdapterError::AccessRevoked => WorkerFailure::terminal(
            "workspace_access_revoked",
            "current runtime authority was revoked",
        ),
        AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::PromptNotWritten(_)
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::Unavailable(_) => {
            WorkerFailure::retryable("workspace runtime is temporarily unavailable")
        }
        AdapterError::InitializeWorkspaceDiscarded(_) => {
            WorkerFailure::retryable("Workspace cleanup proof was not matched")
        }
        AdapterError::RuntimeLedgerHold(_) => {
            WorkerFailure::retryable("runtime mutation ledger capacity requires recovery")
        }
        AdapterError::RuntimeCapacity(_) => WorkerFailure::retryable(
            "runtime_request_capacity_exhausted; admitted operation retained",
        ),
        AdapterError::TransactionCleanupCapacityExhausted => WorkerFailure::retryable(
            "transaction cleanup capacity exhausted; admitted operation retained",
        ),
        AdapterError::AtCapacity(_) => WorkerFailure::terminal(
            "workspace_resource_quota",
            "workspace runtime has no available capacity",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_ref_not_found:") => WorkerFailure::terminal(
            "repository_ref_not_found", "The requested repository ref could not be found. Start another task to change the ref.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_unavailable:") => WorkerFailure::terminal(
            "repository_unavailable", "The repository is unavailable to the connected account. Check repository access before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_archive_unavailable:") => WorkerFailure::terminal(
            "repository_archive_unavailable", "The repository archive is unavailable. Check access to the requested revision before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_connection_required:") => WorkerFailure::terminal(
            "repository_connection_required", "GitHub authorization does not allow repository preparation. Check the existing GitHub connection before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_source_invalid:") => WorkerFailure::terminal(
            "repository_source_invalid", "Repository files could not be safely prepared. The task has not run. Check source contents before starting another task.",
        ),
        AdapterError::Rejected(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeTargetStartupExited(_)
        | AdapterError::Unsupported(_) => WorkerFailure::terminal(
            "workspace_runtime_rejected",
            "workspace runtime rejected the operation",
        ),
        AdapterError::RuntimeContractMismatch(_) => WorkerFailure::terminal(
            "workspace_runtime_contract_mismatch",
            "workspace runtime contract was not admitted",
        ),
    }
}

#[cfg(test)]
mod tests {
    use layer3_adapter::{CommandReceipt, WorkspaceSource};

    use super::*;

    fn sha() -> String {
        "a".repeat(64)
    }

    #[test]
    fn prepare_receipts_bind_the_entire_request_identity() {
        let request = WorkspaceRequest::new(
            "workspace:wks-one:prepare:v1",
            "wks-one",
            "project",
            WorkspaceSource::Init,
        );
        let mut receipt = WorkspaceReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            name: request.name.clone(),
            path: "/home/cma/project".into(),
            resolved_commit: "a".repeat(40),
            source_commit: None,
        };
        assert!(valid_prepare_receipt(
            &request,
            &receipt,
            "/home/cma/project"
        ));
        receipt.workspace_id = "wks-other".into();
        assert!(!valid_prepare_receipt(
            &request,
            &receipt,
            "/home/cma/project"
        ));
    }

    #[test]
    fn setup_receipts_require_exact_successful_command_proof() {
        let request = WorkspaceSetupRequest::new(
            "workspace:wks-one:setup:v1",
            "wks-one",
            "project",
            vec!["make setup".into()],
        );
        let mut receipt = SetupReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            commands: vec![CommandReceipt {
                index: 0,
                exit_code: 0,
                stdout_sha256: sha(),
                stderr_sha256: sha(),
            }],
        };
        assert!(valid_setup_receipt(&request, &receipt));
        receipt.commands[0].index = 1;
        assert!(!valid_setup_receipt(&request, &receipt));
    }
}

#[cfg(test)]
mod reply_loss_fixture {
    use super::super::*;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use layer3_adapter::wire::v4::{
        InitializeWorkspaceReceipt, InitializeWorkspaceRequest, InitializeWorkspaceResponse,
        PublishedWorkspace,
    };
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::{
        AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
        ConversationUpdate, ResourceReading, RetainedRuntimePod, RetainedRuntimeReplacement,
        RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor,
        RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest,
        RuntimeInspection, RuntimeLifecycle, RuntimeObservation, RuntimeProvisionRequest,
        RuntimeStartupPolicyObservation, SandboxSpec,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    type RecordedRequests = Arc<Mutex<Vec<InitializeWorkspaceRequest>>>;

    struct Runtime {
        inspection: RuntimeInspection,
        requests: RecordedRequests,
        replacement: Option<Replacement>,
        pod: Option<RetainedRuntimePod>,
        checks: Option<CaptureChecks>,
    }

    struct CaptureChecks {
        workspaces: mongodb::Collection<mongodb::bson::Document>,
        calls: AtomicUsize,
        timeout_first: bool,
    }

    struct Replacement {
        observed: RetainedRuntimeReplacement,
        expected_predecessor_pod: String,
        change_parent: Option<(Arc<MongoSandboxStore>, Sandbox)>,
        reads: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl RetainedStartupPolicyControl for Runtime {
        async fn capture_retained_runtime_pod(
            &self,
            request: &RuntimeAdoptionRequest,
            boot: &str,
        ) -> layer3_adapter::Result<Option<RetainedRuntimePod>> {
            let Some(pod) = &self.pod else {
                return Ok(None);
            };
            if let Some(checks) = &self.checks {
                if checks.calls.fetch_add(1, Ordering::SeqCst) == 0 && checks.timeout_first {
                    return std::future::pending().await;
                }
            }
            assert_eq!(request.handle.as_str(), pod.runtime_id);
            assert_eq!(request.spec.sandbox_id.as_str(), pod.sandbox_id);
            assert_eq!(request.generation, pod.generation);
            assert_eq!(boot, pod.boot_id);
            Ok(Some(pod.clone()))
        }

        async fn observe_retained_replacement(
            &self,
            request: &RuntimeAdoptionRequest,
            captured: &RetainedRuntimePod,
            current_boot: &str,
        ) -> layer3_adapter::Result<RetainedRuntimeReplacement> {
            let replacement = self.replacement.as_ref().expect("unexpected replacement probe");
            assert_eq!(request.handle.as_str(), captured.runtime_id);
            assert_eq!(request.spec.sandbox_id.as_str(), captured.sandbox_id);
            assert_eq!(request.generation, replacement.observed.generation);
            assert_eq!(current_boot, replacement.observed.boot_id);
            assert_eq!(captured.member_uid, replacement.observed.member_uid);
            assert_eq!(captured.home_identity, replacement.observed.home_identity);
            assert_eq!(captured.pod_uid, replacement.expected_predecessor_pod);
            replacement.reads.fetch_add(1, Ordering::SeqCst);
            if let Some((store, parent)) = &replacement.change_parent {
                let mut updated = parent.clone();
                updated.revision += 1;
                store.save_sandbox(parent.revision, updated).await.unwrap();
            }
            Ok(replacement.observed.clone())
        }

        async fn inspect_retained_startup_policy(
            &self,
            _: &RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<RetainedStartupPolicyPredecessor> {
            panic!("replacement observation does not inspect a suspended Runtime");
        }

        async fn upgrade_retained_runtime_policy(
            &self,
            _: &RuntimeAdoptionRequest,
            _: &RuntimeProvisionRequest,
            _: &RetainedStartupPolicyUpgrade<'_>,
        ) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("replacement observation does not upgrade the Runtime");
        }

        async fn verify_retained_startup_policy(
            &self,
            _: &RuntimeHandle,
            _: &RetainedStartupPolicyReadback<'_>,
        ) -> layer3_adapter::Result<RuntimeStartupPolicyObservation> {
            panic!("replacement observation does not verify an image transition");
        }
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for Runtime {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        fn retained_startup_policy(&self) -> Option<&dyn RetainedStartupPolicyControl> {
            if self.pod.is_some() || self.replacement.is_some() {
                Some(self)
            } else {
                None
            }
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("Workspace worker provisioned a runtime")
        }

        async fn inspect_runtime(
            &self,
            _: &RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
            Ok(Some(self.inspection.clone()))
        }

        async fn initialize_workspace(
            &self,
            handle: &RuntimeHandle,
            request: &InitializeWorkspaceRequest,
        ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
            assert_eq!(handle, &self.inspection.observation.handle);
            if let Some(checks) = &self.checks {
                use mongodb::bson::doc;

                let row = checks.workspaces.find_one(doc! {
                    "_id": &request.request.workspace.workspace_id,
                }).await.unwrap().unwrap();
                let target = row.get_document("workspace_effect_target").unwrap();
                let capture = row.get_document("workspace_effect_predecessor_pod_v1").unwrap();
                assert_eq!(capture.get_str("operation").unwrap(), target.get_str("operation").unwrap());
                let pod = mongodb::bson::deserialize_from_document::<RetainedRuntimePod>(
                    capture.get_document("pod").unwrap().clone(),
                ).unwrap();
                assert_eq!(Some(&pod), self.pod.as_ref());
            }
            let mut requests = self.requests.lock().unwrap();
            requests.push(request.clone());
            let plan = &request.request.workspace;
            if plan.name == "discarded" {
                return Err(AdapterError::InitializeWorkspaceDiscarded(
                    layer3_adapter::wire::v4::InitializeWorkspaceFailureEvidence {
                        rt_op_id: request.request.rt_op_id.clone(),
                        workspace_id: plan.workspace_id.clone(),
                        name: plan.name.clone(),
                        authority_fence: request.authority_fence,
                        reason: "fixture lost the staged checkout".into(),
                    },
                ));
            }
            if requests.len() == 1 {
                return Err(AdapterError::Unavailable(
                    "fixture lost the committed reply".into(),
                ));
            }
            let original = &requests[0];
            assert_eq!(request.request, original.request);
            assert_eq!(request.provenance, original.provenance);
            assert!(request.authority_fence > original.authority_fence);
            let plan = &original.request.workspace;
            Ok(FencedReceipt::new(
                request.authority_fence,
                InitializeWorkspaceReceipt {
                    rt_op_id: original.request.rt_op_id.clone(),
                    workspace: PublishedWorkspace {
                        workspace_id: plan.workspace_id.clone(),
                        name: plan.name.clone(),
                        path: format!("/home/cma/{}", plan.name),
                        resolved_commit: "c".repeat(40),
                        source_commit: None,
                    },
                    setup_commands: Vec::new(),
                },
            ))
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            _retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("Workspace worker reconnected an Agent")
        }

        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("Workspace worker sampled runtime resources")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("Workspace worker tore down the runtime")
        }
    }

    impl WorkspaceWorker {
        pub(crate) fn initialization_displacement_cases(parent: &Sandbox) -> [Sandbox; 3] {
            let mut boot = parent.clone();
            boot.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
            let mut generation = parent.clone();
            generation.runtime.as_mut().unwrap().provision_generation = Some(2);
            generation.lifecycle.runtime_generation_high_water = 2;
            let mut home = parent.clone();
            home.lifecycle
                .home
                .as_mut()
                .unwrap()
                .receipt
                .as_mut()
                .unwrap()
                .storage_generation = "fixture-replacement-generation".into();
            [boot, generation, home]
        }

        pub(crate) fn initialize_reply_loss_fixture(
            store: Arc<dyn WorkspaceLifecycleStore>,
            parent: &Sandbox,
        ) -> (Arc<Self>, RecordedRequests) {
            let adapter = Self::initialize_reply_loss_runtime(parent);
            let requests = Arc::clone(&adapter.requests);
            let worker =
                Self::initialize_reply_loss_worker(store, adapter, "fixture-workspace-initialize");
            (worker, requests)
        }

        pub(crate) fn initialize_reply_loss_takeover_fixture(
            store: Arc<dyn WorkspaceLifecycleStore>,
            parent: &Sandbox,
        ) -> (Arc<Self>, Arc<Self>, RecordedRequests) {
            let adapter = Self::initialize_reply_loss_runtime(parent);
            let requests = Arc::clone(&adapter.requests);
            let incumbent = Self::initialize_reply_loss_worker(
                Arc::clone(&store),
                Arc::clone(&adapter),
                "fixture-workspace-incumbent",
            );
            let successor =
                Self::initialize_reply_loss_worker(store, adapter, "fixture-workspace-successor");
            (incumbent, successor, requests)
        }

        pub(crate) fn initialize_native_capture_fixture(
            store: Arc<MongoSandboxStore>,
            workspaces: mongodb::Collection<mongodb::bson::Document>,
            parent: &Sandbox,
            timeout_first: bool,
        ) -> (Arc<Self>, RecordedRequests) {
            let mut adapter = Self::initialize_reply_loss_runtime(parent);
            Arc::get_mut(&mut adapter).unwrap().checks = Some(CaptureChecks {
                workspaces,
                calls: AtomicUsize::new(0),
                timeout_first,
            });
            let requests = Arc::clone(&adapter.requests);
            let worker =
                Self::initialize_reply_loss_worker(store, adapter, "fixture-workspace-capture");
            (worker, requests)
        }

        pub(crate) fn initialize_replacement_stop_fixture(
            store: Arc<MongoSandboxStore>,
            parent: &Sandbox,
            observed: RetainedRuntimeReplacement,
            expected_predecessor_pod: &str,
            change_parent: bool,
        ) -> (Arc<Self>, RecordedRequests, Arc<AtomicUsize>) {
            let mut adapter = Self::initialize_reply_loss_runtime(parent);
            let reads = Arc::new(AtomicUsize::new(0));
            Arc::get_mut(&mut adapter).unwrap().replacement = Some(Replacement {
                observed,
                expected_predecessor_pod: expected_predecessor_pod.to_owned(),
                change_parent: change_parent.then(|| (Arc::clone(&store), parent.clone())),
                reads: Arc::clone(&reads),
            });
            let requests = Arc::clone(&adapter.requests);
            let worker =
                Self::initialize_reply_loss_worker(store, adapter, "fixture-workspace-replacement");
            (worker, requests, reads)
        }

        fn initialize_reply_loss_runtime(parent: &Sandbox) -> Arc<Runtime> {
            let binding = parent.runtime.as_ref().unwrap();
            let generation = binding.provision_generation.unwrap();
            let home_identity = parent
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap();
            let observation = RuntimeObservation {
                sandbox_id: parent.id.to_string(),
                generation,
                handle: RuntimeHandle(binding.runtime_id.clone()),
                image_sha256: "fixture-image-digest".into(),
                spec_fingerprint: "fixture-spec-fingerprint".into(),
                runtime_contract: "4".into(),
                lifecycle: RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            };
            let status = serde_json::from_value(serde_json::json!({
                "sandbox_id": parent.id.as_str(),
                "generation": generation,
                "home_identity": home_identity,
                "boot_id": binding.boot_id.as_deref().unwrap(),
                "installation_ready": true,
                "credential_ready": true,
                "restore_pending": false,
                "agent_processes": 0,
            }))
            .unwrap();
            let pod = parent.lifecycle.home.as_ref()
                .and_then(|home| home.receipt.as_ref())
                .and_then(|receipt| receipt.native_authority.as_ref())
                .map(|member| RetainedRuntimePod {
                    sandbox_id: parent.id.to_string(),
                    runtime_id: binding.runtime_id.clone(),
                    member_uid: member.sandbox_uid.clone(),
                    pod_uid: "fixture-predecessor-pod".into(),
                    generation,
                    boot_id: binding.boot_id.clone().unwrap(),
                    home_identity: parent.lifecycle.home.as_ref().unwrap().attachment().unwrap().identity().unwrap(),
                    request_sha256: "a".repeat(64),
                });
            let inspection = RuntimeInspection {
                observation,
                status: Some(status),
            };
            Arc::new(Runtime {
                inspection,
                requests: Arc::default(),
                replacement: None,
                pod,
                checks: None,
            })
        }

        fn initialize_reply_loss_worker(
            store: Arc<dyn WorkspaceLifecycleStore>,
            adapter: Arc<Runtime>,
            holder: &str,
        ) -> Arc<Self> {
            let mut config = WorkspaceWorkerConfig::new(holder, "test");
            config.retry_delay = Duration::ZERO;
            Self::new(WorkspaceWorkerDependencies { store, adapter }, config)
        }
    }
}
