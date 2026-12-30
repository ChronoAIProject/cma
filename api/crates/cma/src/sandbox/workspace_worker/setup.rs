use super::*;
use cma_operation_runner::workspace::attempt::{
    prepare_initialization, InitializationAttempt, InitializationPort,
};
use cma_operation_runner::workspace::runtime::{classify_runtime_initialization, RuntimeReply};
use cma_operation_runner::workspace::{
    construction_input, initialization_publication, Outcome, Publication,
};
use layer2_core::profiles::WorkspaceLocation;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest,
    InitializeWorkspaceResponse, WorkspacePlan,
};
use layer3_adapter::AdapterError;

impl WorkspaceWorker {
    /// Build the same immutable initialize body after an acknowledgment is lost.
    fn initialize_request(
        workspace: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        originating_fence: u64,
    ) -> Result<InitializeWorkspaceRequest, SandboxStoreError> {
        if workspace.status != WorkspaceStatus::Preparing
            || lease.op_kind != MajorOpKind::CreateWorkspace
        {
            return Err(SandboxStoreError::Conflict);
        }
        let provenance =
            super::support::workspace_mutation_provenance(workspace, parent, originating_fence)?;
        let source = match &workspace.source {
            WorkspaceSource::RepositorySnapshot {
                url,
                reference,
                source_commit,
            } => {
                if source_commit
                    .as_deref()
                    .is_some_and(|commit| !super::support::valid_commit(commit))
                {
                    return Err(SandboxStoreError::Corrupt(
                        "Workspace source commit is invalid".into(),
                    ));
                }
                RuntimeWorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: source_commit.as_ref().or(reference.as_ref()).cloned(),
                }
            }
            WorkspaceSource::PublicRepositorySnapshot { url, commit, .. } => {
                RuntimeWorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: commit.clone(),
                }
            }
            WorkspaceSource::GitRepository { url, reference } => RuntimeWorkspaceSource::Clone {
                url: url.clone(),
                reference: reference.clone(),
            },
            WorkspaceSource::Empty => RuntimeWorkspaceSource::Init,
        };
        let execution = workspace
            .work
            .execution
            .ok_or(SandboxStoreError::Conflict)?;
        let profile = &workspace.profile.content;
        let repository_connection_id = match &profile.location {
            WorkspaceLocation::RepositorySnapshot { connection_id, .. } => connection_id.clone(),
            _ => None,
        };
        let mut commands = profile.preparation_commands();
        commands.extend(profile.credential_commands());
        let budget = lease.op_kind.hard_deadline().as_secs();
        let payload = InitializeWorkspacePayload {
            rt_op_id: lease
                .effect_keys(workspace.id.as_str())
                .supervisor_operation_key("initialize-workspace")
                .to_string(),
            workspace: WorkspacePlan {
                workspace_id: workspace.id.to_string(),
                name: workspace.name.clone(),
                source,
                clone_depth: execution.clone_depth,
                repository_connection_id,
            },
            setup: CommandPlan {
                commands,
                timeout_seconds: execution.command_timeout_seconds.min(budget),
                total_timeout_seconds: execution.total_timeout_seconds.min(budget),
                output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
            },
        };
        Ok(InitializeWorkspaceRequest::new_v4(
            lease.op_fence,
            payload,
            provenance,
        ))
    }

    // formal: blocked — The legacy layer2_core Workspace aggregate and record_resolved_commit setter have no verified import. | sandbox::workspace_worker::setup::tests::initialized_snapshot_copies_only_receipt_commit_fields
    fn initialized_workspace(
        mut workspace: Workspace,
        reply: InitializeWorkspaceResponse,
    ) -> Result<Workspace, SandboxStoreError> {
        let prepared = reply.receipt.workspace;
        if let WorkspaceSource::RepositorySnapshot { source_commit, .. }
        | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } = &mut workspace.source
        {
            *source_commit = prepared.source_commit;
        }
        workspace
            .record_resolved_commit(prepared.resolved_commit)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(workspace)
    }

    // formal: blocked — Tokio timeout and the async SandboxAdapter and WorkspaceLifecycleStore ports have no Verus contracts. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_initialize_reply_loss
    pub(super) async fn initialize(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let (lease, originating_fence) = self
            .dependencies
            .store
            .workspace_operation(&workspace)
            .await?;
        let attempt = WorkspaceInitialization {
            worker: self,
            workspace: &workspace,
            lease: &lease,
            originating_fence,
            now,
        };
        let (parent, request, reply, observation) =
            match prepare_initialization(&attempt, lease.phase).await? {
                InitializationAttempt::WaitForCleanup => {
                    return self
                        .handle_failure(
                            workspace,
                            WorkerFailure::retryable("Workspace staging cleanup is unconfirmed"),
                            now,
                        )
                        .await;
                }
                InitializationAttempt::FenceExpired => {
                    return self
                        .fence_initialization_rollback(workspace, &lease, now)
                        .await;
                }
                InitializationAttempt::Prepared => return Ok(()),
                InitializationAttempt::TargetRefused(error) => {
                    return self.handle_failure(workspace, error, now).await;
                }
                InitializationAttempt::Dispatched(dispatched) => (
                    dispatched.parent,
                    dispatched.request,
                    dispatched.reply,
                    dispatched.observation,
                ),
            };
        let outcome = initialization_outcome(
            workspace.id.as_str(),
            &workspace.name,
            &workspace.path,
            &request,
            reply.as_ref(),
        );
        let constructed = construction_input(outcome, reply).map(|receipt| {
            receipt.and_then(|reply| Self::initialized_workspace(workspace.clone(), reply).ok())
        });
        let initialized = match initialization_publication(outcome, constructed) {
            Publication::Conflict => return Err(SandboxStoreError::Conflict),
            Publication::Discard(AdapterError::InitializeWorkspaceDiscarded(proof)) => {
                tracing::warn!(
                    workspace_id = %workspace.id,
                    sandbox_id = %parent.id,
                    reason = %proof.reason,
                    "Workspace initialization was discarded by runtime"
                );
                self.dependencies
                    .store
                    .publish_workspace_initialization_discard(
                        &workspace,
                        &parent,
                        &lease,
                        &rfc3339_at(SystemTime::now()),
                    )
                    .await?;
                return Ok(());
            }
            Publication::RetryUnavailable(error) | Publication::Discard(error) => {
                // Keep the name reserved until the runtime confirms staging finality.
                tracing::warn!(workspace_id = %workspace.id, error = %error, "Workspace initialization reply was unavailable");
                return self
                    .handle_prepare_failure(
                        workspace,
                        WorkerFailure::retryable("Workspace initialization receipt is unavailable")
                            .observed_rpc(observation, super::observations::Stage::PrepareRpc),
                        now,
                        &parent,
                    )
                    .await;
            }
            Publication::Ready(initialized) => initialized,
            Publication::RetryInvalidReceipt => {
                let mut failure = WorkerFailure::invalid_prepare_receipt();
                failure.retryable = true;
                return self
                    .handle_prepare_failure(workspace, failure, now, &parent)
                    .await;
            }
        };
        self.dependencies
            .store
            .publish_workspace_initialization(
                &workspace,
                &parent,
                &lease,
                initialized,
                &rfc3339_at(SystemTime::now()),
            )
            .await?;
        Ok(())
    }

    async fn fence_initialization_rollback(
        &self,
        workspace: Workspace,
        lease: &ActiveOpLease,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.dependencies
            .store
            .fence_expired_workspace_effect(&workspace, lease)
            .await?;
        self.handle_failure(
            workspace,
            WorkerFailure::retryable("Workspace staging cleanup is unconfirmed"),
            now,
        )
        .await
    }
}

struct WorkspaceInitialization<'a> {
    worker: &'a WorkspaceWorker,
    workspace: &'a Workspace,
    lease: &'a ActiveOpLease,
    originating_fence: u64,
    now: SystemTime,
}

struct InitializationTarget {
    parent: Sandbox,
    runtime: RuntimeHandle,
    request: InitializeWorkspaceRequest,
    owner: super::owner::SandboxOwnerAuthority,
}

struct InitializationDispatch {
    parent: Sandbox,
    request: InitializeWorkspaceRequest,
    reply: Result<InitializeWorkspaceResponse, AdapterError>,
    observation: Option<layer3_adapter::workspace_prepare_observation::Observation>,
}

impl InitializationPort for WorkspaceInitialization<'_> {
    type Target = InitializationTarget;
    type Reply = InitializationDispatch;
    type Refusal = WorkerFailure;
    type Error = SandboxStoreError;

    fn sample_budget(&self) -> Option<Duration> {
        super::support::workspace_effect_budget(self.lease).ok()
    }

    async fn transfer_prepared(&self) -> Result<bool, SandboxStoreError> {
        self.worker
            .transfer_prepared(self.workspace, self.now)
            .await
    }

    async fn resolve_target(
        &self,
    ) -> Result<Result<Self::Target, WorkerFailure>, SandboxStoreError> {
        let (parent, runtime) = match self.worker.runtime(self.workspace).await {
            Ok(value) => value,
            Err(mut error) => {
                // Without a settled parent retirement, an earlier send can still
                // have staged or published the checkout.
                if error.class != "workspace_parent_retired" {
                    error.retryable = true;
                }
                return Ok(Err(error.observed(super::observations::INSPECTION_FAILURE)));
            }
        };
        let request = WorkspaceWorker::initialize_request(
            self.workspace,
            &parent,
            self.lease,
            self.originating_fence,
        )?;
        let Some(owner) = self.worker.sandbox_owner(&parent, &runtime).await else {
            return Ok(Err(super::owner::custody_unconfirmed()));
        };
        Ok(Ok(InitializationTarget {
            parent,
            runtime,
            request,
            owner,
        }))
    }

    async fn pin_target(&self, target: &InitializationTarget) -> Result<(), SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .pin_workspace_effect_target(self.workspace, self.lease, &target.parent, &[])
            .await
    }

    async fn send(
        &self,
        target: InitializationTarget,
        budget: Duration,
    ) -> Result<Option<InitializationDispatch>, SandboxStoreError> {
        let InitializationTarget {
            parent,
            runtime,
            request,
            owner,
        } = target;
        layer2_core::sandbox::store::WorkAuthority::current()?;
        let Ok((reply, observation)) = tokio::time::timeout(
            budget,
            self.worker.observe_prepare_rpc(async {
                owner
                    .send(
                        &runtime,
                        self.worker
                            .dependencies
                            .adapter
                            .initialize_workspace(&runtime, &request),
                    )
                    .await
                    .unwrap_or_else(|| Err(super::owner::owner_lease_passed()))
            }),
        )
        .await
        else {
            return Ok(None);
        };
        Ok(Some(InitializationDispatch {
            parent,
            request,
            reply,
            observation,
        }))
    }
}

// formal: blocked — Legacy AdapterError type has no Verus export. | sandbox::workspace_worker::setup::tests::initialize_outcome_maps_every_adapter_error
fn initialization_outcome(
    workspace_id: &str,
    name: &str,
    path: &str,
    request: &InitializeWorkspaceRequest,
    reply: Result<&InitializeWorkspaceResponse, &AdapterError>,
) -> Outcome {
    let evidence = match reply {
        Ok(reply) => RuntimeReply::Receipt(reply.reply_evidence()),
        Err(AdapterError::StaleFence { .. }) => RuntimeReply::Stale,
        Err(AdapterError::InitializeWorkspaceDiscarded(discard)) => RuntimeReply::Discard(discard),
        Err(
            AdapterError::PromptNotWritten(_)
            | AdapterError::InputAuthorityUnavailable(_)
            | AdapterError::Unavailable(_)
            | AdapterError::DesktopStarting
            | AdapterError::DesktopFailed
            | AdapterError::NativeClaimNotReady(_)
            | AdapterError::Rejected(_)
            | AdapterError::AdmittedSandboxSpecDrift
            | AdapterError::NativePoolConfigurationDrift
            | AdapterError::NativePoolBindingUidMismatch
            | AdapterError::NativePoolTargetWatermarkDrift
            | AdapterError::NativePoolTargetSuperseded
            | AdapterError::NativePoolDrainUnrecordedClaim
            | AdapterError::NativePoolDrainAttachedMember
            | AdapterError::NativePoolDefinitionAbsent { .. }
            | AdapterError::AccessRevoked
            | AdapterError::SkillUpgradeRefused(_)
            | AdapterError::OperationIdentityConflict(_)
            | AdapterError::RuntimeLedgerHold(_)
            | AdapterError::RuntimeStartupHold(_)
            | AdapterError::AtCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::Unsupported(_)
            | AdapterError::RuntimeContractMismatch(_)
            | AdapterError::RuntimeTargetStartupExited(_),
        ) => RuntimeReply::Unavailable,
    };
    classify_runtime_initialization(
        request.request_identity(),
        workspace_id,
        name,
        path,
        evidence,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::{InitializeWorkspaceReceipt, PublishedWorkspace};
    use layer3_adapter::wire::FencedReceipt;

    fn validates_initialization(
        workspace_id: &str,
        name: &str,
        path: &str,
        request: &InitializeWorkspaceRequest,
        reply: &InitializeWorkspaceResponse,
    ) -> bool {
        initialization_outcome(workspace_id, name, path, request, Ok(reply)) == Outcome::Complete
    }

    fn receipt_fixture(
        source: RuntimeWorkspaceSource,
    ) -> (InitializeWorkspaceRequest, InitializeWorkspaceResponse) {
        let payload = InitializeWorkspacePayload {
            rt_op_id: "workspace-op".into(),
            workspace: WorkspacePlan {
                workspace_id: "wks_test".into(),
                name: "project".into(),
                source,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: vec![],
                timeout_seconds: 60,
                total_timeout_seconds: 60,
                output_limit_bytes: 1024,
            },
        };
        let receipt = FencedReceipt::new(
            9,
            InitializeWorkspaceReceipt {
                rt_op_id: payload.rt_op_id.clone(),
                workspace: PublishedWorkspace {
                    workspace_id: payload.workspace.workspace_id.clone(),
                    name: payload.workspace.name.clone(),
                    path: "/home/cma/project".into(),
                    resolved_commit: "a".repeat(40),
                    source_commit: None,
                },
                setup_commands: vec![],
            },
        );
        (InitializeWorkspaceRequest::new(9, payload), receipt)
    }

    #[test]
    fn initialized_snapshot_copies_only_receipt_commit_fields() {
        use layer2_core::profiles::{WorkspaceProfileContent, WorkspaceProfileSnapshot};
        use layer2_core::sandbox::{WorkspaceOrigin, WorkspaceWorkState};
        use layer2_core::WorkspaceProfileId;

        let parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
        let at = "2026-01-01T00:00:00Z";
        let workspace = Workspace {
            id: WorkspaceId("wks_test".into()),
            sandbox_id: parent.id,
            owner: parent.owner,
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("wkp_test".into()),
                revision: 1,
                digest: "d".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: Vec::new(),
                    agent_profiles: Vec::new(),
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: None,
            status: WorkspaceStatus::Preparing,
            work: WorkspaceWorkState::new(at.into()),
            next_worktree_number: 1,
            created_at: at.into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 4,
        };
        let url = "https://github.com/example/project".to_string();
        let pinned = "b".repeat(40);
        for (current_source, receipt_source, expected_source) in [
            (
                WorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: pinned.clone(),
                    source_commit: None,
                },
                RuntimeWorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: pinned.clone(),
                },
                WorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: pinned.clone(),
                    source_commit: Some(pinned.clone()),
                },
            ),
            (
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: None,
                    source_commit: None,
                },
                RuntimeWorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: None,
                },
                WorkspaceSource::RepositorySnapshot {
                    url,
                    reference: None,
                    source_commit: Some(pinned.clone()),
                },
            ),
        ] {
            let mut current = workspace.clone();
            current.source = current_source;
            let (request, mut reply) = receipt_fixture(receipt_source);
            reply.receipt.workspace.resolved_commit = "C".repeat(40);
            reply.receipt.workspace.source_commit = Some(pinned.clone());
            assert!(validates_initialization(
                current.id.as_str(),
                &current.name,
                &current.path,
                &request,
                &reply,
            ));

            let initialized =
                WorkspaceWorker::initialized_workspace(current.clone(), reply).unwrap();
            let mut expected = current;
            expected.source = expected_source;
            expected.resolved_commit = Some("c".repeat(40));
            assert_eq!(initialized, expected);
        }
    }

    #[test]
    fn initialize_receipt_must_match_the_claimed_incarnation() {
        let (request, receipt) = receipt_fixture(RuntimeWorkspaceSource::Init);
        let accepts = |receipt: &InitializeWorkspaceResponse| {
            validates_initialization(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                receipt,
            )
        };
        assert!(accepts(&receipt));
        let mutations: [fn(&mut InitializeWorkspaceResponse); 7] = [
            |r| r.authority_fence -= 1,
            |r| r.receipt.rt_op_id = "other-op".into(),
            |r| r.receipt.workspace.workspace_id = "wks_other".into(),
            |r| r.receipt.workspace.name = "other".into(),
            |r| r.receipt.workspace.path = "/home/cma/other".into(),
            |r| r.receipt.workspace.resolved_commit.clear(),
            |r| r.receipt.workspace.source_commit = Some("b".repeat(40)),
        ];
        for mutate in mutations {
            let mut changed = receipt.clone();
            mutate(&mut changed);
            assert!(!accepts(&changed));
        }
    }

    #[test]
    fn initialize_outcome_projects_stale_and_discard_evidence() {
        use layer3_adapter::wire::v4::InitializeWorkspaceFailureEvidence;

        let (request, mut receipt) = receipt_fixture(RuntimeWorkspaceSource::Init);
        let classify = |reply: Result<&InitializeWorkspaceResponse, &AdapterError>| {
            initialization_outcome("wks_test", "project", "/home/cma/project", &request, reply)
        };
        let stale = AdapterError::StaleFence { current_fence: 10 };
        assert_eq!(classify(Err(&stale)), Outcome::Stale);
        receipt.authority_fence = 8;
        assert_eq!(classify(Ok(&receipt)), Outcome::InvalidReceipt);
        let discarded = InitializeWorkspaceFailureEvidence {
            rt_op_id: "workspace-op".into(),
            workspace_id: "wks_test".into(),
            name: "project".into(),
            authority_fence: 9,
            reason: "test discard".into(),
        };
        let exact = AdapterError::InitializeWorkspaceDiscarded(discarded.clone());
        assert_eq!(classify(Err(&exact)), Outcome::Discarded);

        let wrong = [
            InitializeWorkspaceFailureEvidence {
                rt_op_id: "wrong-op".into(),
                ..discarded.clone()
            },
            InitializeWorkspaceFailureEvidence {
                workspace_id: "wrong-id".into(),
                ..discarded.clone()
            },
            InitializeWorkspaceFailureEvidence {
                name: "wrong-name".into(),
                ..discarded.clone()
            },
            InitializeWorkspaceFailureEvidence {
                authority_fence: 8,
                ..discarded
            },
        ];
        for proof in &wrong {
            let error = AdapterError::InitializeWorkspaceDiscarded(proof.clone());
            assert_eq!(classify(Err(&error)), Outcome::Unavailable);
        }
        let unavailable = AdapterError::Unavailable("test reply loss".into());
        assert_eq!(classify(Err(&unavailable)), Outcome::Unavailable);
    }

    #[test]
    fn initialize_outcome_maps_every_adapter_error() {
        use layer3_adapter::agent_sandbox::{
            NativeClaimGuardReason, RuntimeCapacityFailure, RuntimeCapacityReason,
            RuntimePermitKind, RuntimeWorkloadClass,
        };
        use layer3_adapter::wire::v4::InitializeWorkspaceFailureEvidence;
        use layer3_adapter::{
            AgentSkillUpgradeRefusal, RuntimeContractMismatch, RuntimeStartupFailure,
            RuntimeStartupFailureClass, RuntimeTargetStartupExit,
        };

        let (request, _) = receipt_fixture(RuntimeWorkspaceSource::Init);
        let discard = InitializeWorkspaceFailureEvidence {
            rt_op_id: "workspace-op".into(),
            workspace_id: "wks_test".into(),
            name: "project".into(),
            authority_fence: 9,
            reason: "fixture discard".into(),
        };
        let errors = [
            AdapterError::PromptNotWritten("fixture".into()),
            AdapterError::InputAuthorityUnavailable("fixture".into()),
            AdapterError::Unavailable("fixture".into()),
            AdapterError::DesktopStarting,
            AdapterError::DesktopFailed,
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
            AdapterError::Rejected("fixture".into()),
            AdapterError::AdmittedSandboxSpecDrift,
            AdapterError::NativePoolConfigurationDrift,
            AdapterError::NativePoolBindingUidMismatch,
            AdapterError::NativePoolTargetWatermarkDrift,
            AdapterError::NativePoolTargetSuperseded,
            AdapterError::NativePoolDrainUnrecordedClaim,
            AdapterError::NativePoolDrainAttachedMember,
            AdapterError::NativePoolDefinitionAbsent {
                pool: true,
                template: false,
            },
            AdapterError::AccessRevoked,
            AdapterError::SkillUpgradeRefused(AgentSkillUpgradeRefusal::Modified),
            AdapterError::OperationIdentityConflict("fixture".into()),
            AdapterError::RuntimeLedgerHold("fixture".into()),
            AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
                RuntimeStartupFailureClass::ExitedBeforeServing,
                3,
            )),
            AdapterError::AtCapacity("fixture".into()),
            AdapterError::TransactionCleanupCapacityExhausted,
            AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
                kind: RuntimePermitKind::Request,
                class: RuntimeWorkloadClass::Ordinary,
                reason: RuntimeCapacityReason::Exhausted,
            }),
            AdapterError::Unsupported("fixture".into()),
            AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
                image: "fixture".into(),
                expected: "4".into(),
                found: None,
            }),
            AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
                sandbox_uid: "fixture-sandbox".into(),
                pod_uid: "fixture-pod".into(),
                generation: 1,
                target_image: "fixture".into(),
                container_id: "fixture-container".into(),
                exit_code: 1,
                reason: None,
            }),
        ];
        let classify_error = |error: &AdapterError| {
            initialization_outcome(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                Err(error),
            )
        };
        for error in &errors {
            assert_eq!(classify_error(error), Outcome::Unavailable, "{error:?}");
        }
        assert_eq!(
            classify_error(&AdapterError::StaleFence { current_fence: 10 }),
            Outcome::Stale,
        );
        assert_eq!(
            classify_error(&AdapterError::InitializeWorkspaceDiscarded(discard)),
            Outcome::Discarded,
        );
    }

    #[test]
    fn initialize_receipt_checks_the_request_identity_and_each_command() {
        let (mut request, mut receipt) = receipt_fixture(RuntimeWorkspaceSource::Init);
        request.request.setup.commands = vec!["echo one".into(), "echo two".into()];
        let digest = "aB".repeat(32);
        receipt.receipt.setup_commands = (0..2)
            .map(|index| layer3_adapter::CommandReceipt {
                index,
                exit_code: 0,
                stdout_sha256: digest.clone(),
                stderr_sha256: digest.clone(),
            })
            .collect();
        let accepts = |request: &InitializeWorkspaceRequest,
                       receipt: &InitializeWorkspaceResponse| {
            validates_initialization("wks_test", "project", "/home/cma/project", request, receipt)
        };
        assert!(accepts(&request, &receipt));
        let mut wrong_plan = request.clone();
        wrong_plan.request.workspace.workspace_id = "wrong-id".into();
        assert!(!accepts(&wrong_plan, &receipt));
        wrong_plan = request.clone();
        wrong_plan.request.workspace.name = "wrong-name".into();
        assert!(!accepts(&wrong_plan, &receipt));

        let mutations: [fn(&mut InitializeWorkspaceResponse); 5] = [
            |r| {
                r.receipt.setup_commands.pop();
            },
            |r| r.receipt.setup_commands.swap(0, 1),
            |r| r.receipt.setup_commands[1].exit_code = -1,
            |r| r.receipt.setup_commands[1].stdout_sha256 = "a".repeat(63),
            |r| r.receipt.setup_commands[1].stderr_sha256 = "g".repeat(64),
        ];
        for mutate in mutations {
            let mut changed = receipt.clone();
            mutate(&mut changed);
            assert!(!accepts(&request, &changed));
        }
    }

    #[test]
    fn initialize_public_snapshot_requires_exact_source_commit_text() {
        let (request, mut receipt) =
            receipt_fixture(RuntimeWorkspaceSource::PublicRepositorySnapshot {
                url: "https://github.com/example/project".into(),
                commit: "b".repeat(40),
            });
        let accepts = |receipt: &InitializeWorkspaceResponse| {
            validates_initialization(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                receipt,
            )
        };
        assert!(!accepts(&receipt));
        receipt.receipt.workspace.source_commit = Some("B".repeat(40));
        assert!(!accepts(&receipt));
        receipt.receipt.workspace.source_commit = Some("b".repeat(40));
        assert!(accepts(&receipt));
    }

    #[test]
    fn initialize_snapshot_receipt_requires_a_valid_source_commit() {
        let (request, mut receipt) = receipt_fixture(RuntimeWorkspaceSource::RepositorySnapshot {
            url: "https://github.com/example/project".into(),
            reference: None,
        });
        let accepts = |receipt: &InitializeWorkspaceResponse| {
            validates_initialization(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                receipt,
            )
        };
        assert!(!accepts(&receipt));
        for commit in [String::new(), "x".repeat(40), "a".repeat(39)] {
            receipt.receipt.workspace.source_commit = Some(commit);
            assert!(!accepts(&receipt));
        }
        for length in [40, 64] {
            receipt.receipt.workspace.source_commit = Some("c".repeat(length));
            assert!(accepts(&receipt));
        }
    }

    #[test]
    fn initialize_snapshot_commit_pin_applies_with_and_without_a_connection() {
        let pinned = "d".repeat(40);
        let (mut request, mut receipt) =
            receipt_fixture(RuntimeWorkspaceSource::RepositorySnapshot {
                url: "https://github.com/example/project".into(),
                reference: Some(pinned.clone()),
            });
        for connection in [None, Some("fixture-connection".into())] {
            request.request.workspace.repository_connection_id = connection;
            receipt.receipt.workspace.source_commit = Some("e".repeat(40));
            assert!(!validates_initialization(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                &receipt
            ));
            receipt.receipt.workspace.source_commit = Some(pinned.clone());
            assert!(validates_initialization(
                "wks_test",
                "project",
                "/home/cma/project",
                &request,
                &receipt
            ));
        }
        request.request.workspace.source = RuntimeWorkspaceSource::RepositorySnapshot {
            url: "https://github.com/example/project".into(),
            reference: Some("refs/heads/develop".into()),
        };
        assert!(validates_initialization(
            "wks_test",
            "project",
            "/home/cma/project",
            &request,
            &receipt
        ));
    }
}
