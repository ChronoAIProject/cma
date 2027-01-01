use cma_sandbox_ops::workspace_worker::observations::{rpc_failure_observation, INVALID_RECEIPT};
use layer2_core::sandbox::TypedFailure;
use layer3_adapter::{
    workspace_prepare_observation::{Observation, Stage},
    AdapterError,
};

pub(super) use cma_sandbox_ops::workspace_worker::authority::{
    claimed_fence, workspace_effect_budget, workspace_mutation_provenance,
};

use cma_sandbox_ops::workspace_worker::prepared_rules;

pub(super) fn valid_commit(value: &str) -> bool {
    prepared_rules::valid_commit(value.as_bytes())
}

pub(super) fn valid_sha256(value: &str) -> bool {
    prepared_rules::valid_sha256(value.as_bytes())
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
    pub(super) fn invalid_prepare_receipt() -> Self {
        Self::invalid_receipt().observed(INVALID_RECEIPT)
    }

    pub(super) fn observed(mut self, observation: Observation) -> Self {
        self.observation = Some(observation);
        self
    }

    pub(super) fn observed_rpc(self, observation: Option<Observation>, stage: Stage) -> Self {
        self.observed(rpc_failure_observation(observation, stage))
    }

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
    use cma_sandbox_ops::workspace_worker::prepared::{valid_prepare_receipt, valid_setup_receipt};
    use layer3_adapter::{
        CommandReceipt, SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest,
        WorkspaceSource,
    };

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
    use layer3_adapter::wire::v4::{
        InitializeWorkspaceReceipt, InitializeWorkspaceRequest, InitializeWorkspaceResponse,
        PublishedWorkspace,
    };
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::{
        AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
        ConversationUpdate, ResourceReading, RuntimeAdoptionRequest, RuntimeInspection,
        RuntimeLifecycle, RuntimeObservation, SandboxSpec,
    };
    use std::sync::Mutex;

    type RecordedRequests = Arc<Mutex<Vec<InitializeWorkspaceRequest>>>;

    struct Runtime {
        inspection: RuntimeInspection,
        requests: RecordedRequests,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for Runtime {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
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
            let inspection = RuntimeInspection {
                observation,
                status: Some(status),
            };
            Arc::new(Runtime {
                inspection,
                requests: Arc::default(),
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
