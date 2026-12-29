use super::*;
use layer2_core::profiles::WorkspaceLocation;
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
                // Runtime attachment errors carry no settlement evidence, except
                // when the parent sandbox itself is already retiring or retired.
                if error.class != "workspace_parent_retired" {
                    error.retryable = true;
                }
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
        let Some(owner) = self.sandbox_owner(&parent, &runtime).await else {
            // Nothing was sent; retry under freshly confirmed custody.
            return self
                .handle_failure(workspace, super::owner::custody_unconfirmed(), now)
                .await;
        };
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
            self.observe_prepare_rpc(async {
                owner
                    .send(
                        &runtime,
                        self.dependencies
                            .adapter
                            .initialize_workspace(&runtime, &request),
                    )
                    .await
                    .unwrap_or_else(|| Err(super::owner::owner_lease_passed()))
            }),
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
