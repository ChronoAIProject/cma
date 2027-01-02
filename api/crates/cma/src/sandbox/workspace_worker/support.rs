use cma_operation_runner::fenced_timeout::create_workspace_provenance::{
    workspace_provenance, WorkspaceProvenanceError,
};
use cma_operation_runner::fenced_timeout::create_workspace_prepared::{
    PreparedDirectoryReceipt, PreparedDirectoryRequest, PreparedSetupRequest, PreparedSource,
    PreparedStepIdentity,
};
use cma_operation_runner::fenced_timeout::create_workspace_runtime::{
    workspace_effect_deadline, workspace_effect_duration, workspace_epoch_nanos,
    workspace_mutation_target, WorkspaceMutationTarget,
};
use cma_operation_runner::workspace::Command;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, TypedFailure, Workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
use layer3_adapter::{
    AdapterError, SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest,
};
use std::time::{Duration, SystemTime};

// formal: blocked — Sample the absolute effect budget through the standard clock after the Runner selects the admitted deadline. | Platform clock | Only an executing numbered lease with a representable deadline takes the single clock sample. | sandbox::workspace_worker::support::tests::workspace_effect_budget_samples_only_an_executing_future_deadline
pub(super) fn workspace_effect_budget(
    lease: &ActiveOpLease,
) -> Result<Duration, SandboxStoreError> {
    workspace_effect_budget_at(lease, SystemTime::now)
}

// formal: blocked — Check platform clock representability and sample Unix-relative time; the Runner selects and computes the exact signed remaining budget. | Platform SystemTime representation | Preserve before-epoch precision and exactly zero at deadline equality. | sandbox::workspace_worker::support::tests::workspace_effect_budget_accepts_equality_only_while_executing
fn workspace_effect_budget_at(
    lease: &ActiveOpLease,
    now: impl FnOnce() -> SystemTime,
) -> Result<Duration, SandboxStoreError> {
    let deadline_ms = workspace_effect_deadline(lease).ok_or(SandboxStoreError::Conflict)?;
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(deadline_ms))
        .ok_or(SandboxStoreError::Conflict)?;
    let sampled = now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .map_err(|error| error.duration().as_nanos());
    let now_epoch_ns = workspace_epoch_nanos(sampled).ok_or(SandboxStoreError::Conflict)?;
    let (seconds, nanos) =
        workspace_effect_duration(deadline_ms, now_epoch_ns).ok_or(SandboxStoreError::Conflict)?;
    Ok(Duration::new(seconds, nanos))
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

// formal: blocked — Resolve the planned retained Home identity and render exact receiver coordinates for the mutation. | Legacy attached Home identity encoder | Only the admitted exact receiver can produce provenance, retaining its original operation fence and any identity error. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::mongo_publication::setup_and_prepared_completion_obey_parent_commit_order
pub(super) fn workspace_mutation_provenance(
    workspace: &Workspace,
    parent: &Sandbox,
    originating_fence: u64,
) -> Result<MutationProvenance, SandboxStoreError> {
    let target = workspace_mutation_target(
        workspace.workspace_parent_policy(parent),
        parent.lifecycle.home.as_ref(),
        originating_fence,
    );
    // Project the exact Home attachment only for the admitted receiver.
    let observed = match target {
        WorkspaceMutationTarget::Conflict => WorkspaceMutationTarget::Conflict,
        WorkspaceMutationTarget::NotReady => WorkspaceMutationTarget::NotReady,
        WorkspaceMutationTarget::Target { sandbox, generation, boot, home, originating_fence } => {
            WorkspaceMutationTarget::Target {
                sandbox,
                generation,
                boot,
                home: home.attachment().map(|attachment| attachment.identity()),
                originating_fence,
            }
        }
    };
    let plan = workspace_provenance(observed).map_err(|error| match error {
        WorkspaceProvenanceError::Conflict => SandboxStoreError::Conflict,
        WorkspaceProvenanceError::NotReady => SandboxStoreError::SandboxNotReady,
        WorkspaceProvenanceError::Corrupt(error) => SandboxStoreError::Corrupt(error.to_string()),
    })?;
    Ok(MutationProvenance {
        originating_fence: plan.originating_fence,
        runtime: RuntimeIdentity {
            sandbox_id: plan.sandbox.to_owned(),
            generation: plan.generation,
            home_identity: plan.home_identity,
            boot_id: plan.boot.to_owned(),
        },
        workspace_id: plan.workspace_id.map(str::to_owned),
    })
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// formal: no decision — Project the immutable prepare request and observed receipt fields.
pub(super) fn prepared_directory_facts<'a>(
    request: &'a WorkspaceRequest,
    receipt: &'a WorkspaceReceipt,
) -> (PreparedDirectoryRequest<'a>, PreparedDirectoryReceipt<'a>) {
    let source = match &request.source {
        layer3_adapter::WorkspaceSource::RepositorySnapshot { reference, .. } => {
            PreparedSource::Snapshot {
                reference: reference.as_deref(),
                connected: request.repository_connection_id.is_some(),
            }
        }
        layer3_adapter::WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            PreparedSource::PublicSnapshot { commit }
        }
        _ => PreparedSource::Other,
    };
    (
        PreparedDirectoryRequest {
            identity: PreparedStepIdentity {
                operation: &request.operation_id,
                request_digest: &request.request_sha256,
                workspace: &request.workspace_id,
            },
            name: &request.name,
            source,
        },
        PreparedDirectoryReceipt {
            identity: PreparedStepIdentity {
                operation: &receipt.operation_id,
                request_digest: &receipt.request_sha256,
                workspace: &receipt.workspace_id,
            },
            name: &receipt.name,
            path: &receipt.path,
            resolved_commit: &receipt.resolved_commit,
            source_commit: receipt.source_commit.as_deref(),
        },
    )
}

// formal: no decision — Project setup identity and command count and borrow every command receipt from the same observed list.
pub(super) fn prepared_setup_facts<'a>(
    request: &'a WorkspaceSetupRequest,
    receipt: &'a SetupReceipt,
) -> (
    PreparedSetupRequest<'a>,
    PreparedStepIdentity<'a>,
    Vec<Command<'a>>,
) {
    let commands = receipt
        .commands
        .iter()
        .map(|command| Command {
            index: command.index,
            exit_code: command.exit_code,
            stdout_sha256: &command.stdout_sha256,
            stderr_sha256: &command.stderr_sha256,
        })
        .collect();
    (
        PreparedSetupRequest {
            identity: PreparedStepIdentity {
                operation: &request.operation_id,
                request_digest: &request.request_sha256,
                workspace: &request.workspace_id,
            },
            command_count: request.commands.len(),
        },
        PreparedStepIdentity {
            operation: &receipt.operation_id,
            request_digest: &receipt.request_sha256,
            workspace: &receipt.workspace_id,
        },
        commands,
    )
}

#[cfg(test)]
fn valid_prepare_receipt(
    request: &WorkspaceRequest,
    receipt: &WorkspaceReceipt,
    path: &str,
) -> bool {
    let (request, receipt) = prepared_directory_facts(request, receipt);
    cma_operation_runner::fenced_timeout::create_workspace_prepared::prepared_directory_receipt_matches(request, receipt, path)
}

#[cfg(test)]
fn valid_setup_receipt(request: &WorkspaceSetupRequest, receipt: &SetupReceipt) -> bool {
    let (request, identity, commands) = prepared_setup_facts(request, receipt);
    let receipt =
        cma_operation_runner::fenced_timeout::create_workspace_prepared::PreparedSetupReceipt {
            identity,
            commands: &commands,
        };
    cma_operation_runner::fenced_timeout::create_workspace_prepared::prepared_setup_receipt_matches(
        request, receipt,
    )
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
    fn workspace_effect_budget_accepts_equality_only_while_executing() {
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        let mut lease = ActiveOpLease::successor(
            None,
            "workspace:sample:create".into(),
            MajorOpKind::CreateWorkspace,
            "member".into(),
            1000,
        )
        .unwrap();
        let deadline = SystemTime::UNIX_EPOCH + Duration::from_millis(lease.deadline_at_ms as u64);
        assert_eq!(
            workspace_effect_budget_at(&lease, || deadline).unwrap(),
            Duration::ZERO
        );
        assert!(workspace_effect_budget_at(&lease, || deadline + Duration::from_nanos(1)).is_err());
        assert_eq!(
            workspace_effect_budget_at(&lease, || deadline - Duration::from_nanos(1)).unwrap(),
            Duration::from_nanos(1)
        );
        assert_eq!(
            workspace_effect_budget_at(&lease, || SystemTime::UNIX_EPOCH - Duration::from_nanos(1))
                .unwrap(),
            Duration::from_millis(lease.deadline_at_ms as u64) + Duration::from_nanos(1)
        );
        lease.phase = OpExecPhase::FencingRollback;
        assert!(workspace_effect_budget_at(&lease, || panic!(
            "rollback must not sample the clock"
        ))
        .is_err());
        lease.phase = OpExecPhase::Executing;
        lease.deadline_at_ms = -1;
        assert!(workspace_effect_budget_at(&lease, || panic!(
            "invalid deadline must not sample the clock"
        ))
        .is_err());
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

    #[test]
    fn workspace_effect_budget_samples_only_an_executing_future_deadline() {
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        let mut lease = ActiveOpLease::successor(
            None,
            "workspace:sample:create".into(),
            MajorOpKind::CreateWorkspace,
            "member".into(),
            1000,
        )
        .unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        assert!(workspace_effect_budget(&lease).is_err());
        lease.phase = OpExecPhase::Executing;
        lease.deadline_at_ms = -1;
        assert!(workspace_effect_budget(&lease).is_err());
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        lease.deadline_at_ms = now_ms + 60_000;
        let budget = workspace_effect_budget(&lease).unwrap();
        assert!(budget > Duration::ZERO);
        assert!(budget < Duration::from_secs(120));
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
