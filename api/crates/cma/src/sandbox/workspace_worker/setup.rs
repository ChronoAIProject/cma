use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest,
    InitializeWorkspaceResponse, WorkspacePlan,
};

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
        let mut source = workspace.original_prepare_request()?;
        if let (
            WorkspaceSource::RepositorySnapshot {
                source_commit: Some(commit),
                ..
            },
            RuntimeWorkspaceSource::RepositorySnapshot { reference, .. },
        ) = (&workspace.source, &mut source.source)
        {
            if !super::support::valid_commit(commit) {
                return Err(SandboxStoreError::Corrupt(
                    "Workspace source commit is invalid".into(),
                ));
            }
            *reference = Some(commit.clone());
        }
        let execution = workspace
            .work
            .execution
            .ok_or(SandboxStoreError::Conflict)?;
        let profile = &workspace.profile.content;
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
                source: source.source,
                clone_depth: source.clone_depth,
                repository_connection_id: source.repository_connection_id,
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

    fn initialized_workspace(
        mut workspace: Workspace,
        request: &InitializeWorkspaceRequest,
        reply: InitializeWorkspaceResponse,
    ) -> Result<Workspace, SandboxStoreError> {
        if !validates_initialization(
            workspace.id.as_str(),
            &workspace.name,
            &workspace.path,
            request,
            &reply,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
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

    pub(super) async fn initialize(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let workspace = self.pin_execution(workspace).await?;
        let (lease, originating_fence) = self
            .dependencies
            .store
            .workspace_operation(&workspace)
            .await?;
        if lease.phase == OpExecPhase::FencingRollback {
            return self
                .handle_failure(
                    workspace,
                    WorkerFailure::retryable("Workspace staging cleanup is unconfirmed"),
                    now,
                )
                .await;
        }
        if super::support::workspace_effect_budget(&lease).is_err() {
            return self
                .fence_initialization_rollback(workspace, &lease, now)
                .await;
        }
        if self.transfer_prepared(&workspace, now).await? {
            return Ok(());
        }
        let (parent, runtime) = match self.runtime(&workspace).await {
            Ok(value) => value,
            Err(mut error) => {
                // A previous dispatch may have staged or published the checkout.
                // Runtime attachment errors carry no settlement evidence.
                error.retryable = true;
                return self
                    .handle_failure(
                        workspace,
                        error.observed(super::observations::INSPECTION_FAILURE),
                        now,
                    )
                    .await;
            }
        };
        let request = Self::initialize_request(&workspace, &parent, &lease, originating_fence)?;
        self.dependencies
            .store
            .pin_workspace_effect_target(&workspace, &lease, &parent, &[])
            .await?;
        let Ok(budget) = super::support::workspace_effect_budget(&lease) else {
            return self
                .fence_initialization_rollback(workspace, &lease, now)
                .await;
        };
        layer2_core::sandbox::store::WorkAuthority::current()?;
        let Ok((reply, observation)) = tokio::time::timeout(
            budget,
            self.observe_prepare_rpc(
                self.dependencies
                    .adapter
                    .initialize_workspace(&runtime, &request),
            ),
        )
        .await
        else {
            return self
                .fence_initialization_rollback(workspace, &lease, now)
                .await;
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(layer3_adapter::AdapterError::StaleFence { .. }) => {
                return Err(SandboxStoreError::Conflict)
            }
            Err(layer3_adapter::AdapterError::InitializeWorkspaceDiscarded(proof))
                if proof.rt_op_id == request.request.rt_op_id
                    && proof.workspace_id == request.request.workspace.workspace_id
                    && proof.name == request.request.workspace.name
                    && proof.authority_fence == request.authority_fence =>
            {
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
            Err(error) => {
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
        };
        let initialized = match Self::initialized_workspace(workspace.clone(), &request, reply) {
            Ok(initialized) => initialized,
            Err(_) => {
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

fn validates_initialization(
    workspace_id: &str,
    name: &str,
    path: &str,
    request: &InitializeWorkspaceRequest,
    reply: &InitializeWorkspaceResponse,
) -> bool {
    let prepared = &reply.receipt.workspace;
    let plan = &request.request.workspace;
    use super::support::{valid_commit, valid_sha256};
    let source_matches = match &plan.source {
        RuntimeWorkspaceSource::RepositorySnapshot { reference, .. } => {
            prepared.source_commit.as_deref().is_some_and(|commit| {
                valid_commit(commit)
                    && reference
                        .as_deref()
                        .filter(|reference| valid_commit(reference))
                        .is_none_or(|pinned| commit.eq_ignore_ascii_case(pinned))
            })
        }
        RuntimeWorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            prepared.source_commit.as_ref() == Some(commit)
        }
        _ => prepared.source_commit.is_none(),
    };
    !(reply.authority_fence != request.authority_fence
        || reply.receipt.rt_op_id != request.request.rt_op_id
        || prepared.workspace_id != plan.workspace_id
        || prepared.workspace_id != workspace_id
        || prepared.name != plan.name
        || prepared.name != name
        || prepared.path != path
        || !valid_commit(&prepared.resolved_commit)
        || !source_matches
        || reply.receipt.setup_commands.len() != request.request.setup.commands.len()
        || !reply
            .receipt
            .setup_commands
            .iter()
            .enumerate()
            .all(|(index, command)| {
                command.index as usize == index
                    && command.exit_code == 0
                    && valid_sha256(&command.stdout_sha256)
                    && valid_sha256(&command.stderr_sha256)
            }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::{InitializeWorkspaceReceipt, PublishedWorkspace};
    use layer3_adapter::wire::FencedReceipt;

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
    fn initialize_receipt_must_match_the_claimed_incarnation() {
        let (request, receipt) = receipt_fixture(RuntimeWorkspaceSource::Init);
        let accepts = |receipt| {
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
    fn initialize_snapshot_receipt_requires_a_valid_source_commit() {
        let (request, mut receipt) = receipt_fixture(RuntimeWorkspaceSource::RepositorySnapshot {
            url: "https://github.com/example/project".into(),
            reference: None,
        });
        let accepts = |receipt| {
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

#[cfg(test)]
mod reply_loss_fixture {
    use super::*;
    use layer3_adapter::wire::v4::{InitializeWorkspaceReceipt, PublishedWorkspace};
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
        pub(crate) fn initialize_reply_loss_fixture(
            store: Arc<dyn WorkspaceLifecycleStore>,
            parent: &Sandbox,
        ) -> (Arc<Self>, RecordedRequests) {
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
            let requests = Arc::new(Mutex::new(Vec::new()));
            let adapter = Arc::new(Runtime {
                inspection,
                requests: requests.clone(),
            });
            let mut config = WorkspaceWorkerConfig::new("fixture-workspace-initialize", "test");
            config.retry_delay = Duration::ZERO;
            (
                Self::new(WorkspaceWorkerDependencies { store, adapter }, config),
                requests,
            )
        }
    }
}
