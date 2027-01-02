//! Transfer only actual, durable preparation receipts after one fresh native observation.
use super::*;
use crate::sandbox::lifecycle_diagnostics::{End, Operation};
use cma_operation_runner::fenced_timeout::create_workspace_prepared::{
    prepared_completion_open, prepared_completion_receipts_match, prepared_inspection_action,
    prepared_inspection_binding, prepared_inspection_continuation, prepared_inspection_reply,
    prepared_process_observation, prepared_transfer_read, transfer_prepared, PreparedBinding,
    PreparedCompletionOpening, PreparedInspectionContinuation,
    PreparedInspectionRefusal, PreparedProcess, PreparedRead, PreparedRuntime, PreparedSetupReceipt,
    PreparedStatus, PreparedTransferPort,
};
use layer3_adapter::{AdapterError, RuntimeInspection};

struct WorkspacePreparedTransfer<'a> {
    worker: &'a WorkspaceWorker,
    workspace: &'a Workspace,
    now: SystemTime,
}

impl PreparedTransferPort for WorkspacePreparedTransfer<'_> {
    type Parent = Sandbox;
    type Completion = layer2_core::sandbox::store::WorkspacePreparationCompletion;
    type Error = SandboxStoreError;

    // formal: blocked — Read the exact claimed Workspace's parent from the store. | Async Workspace store | Use the original claimed Workspace parent ID. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    async fn read_parent(&self) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .get_sandbox(&self.workspace.sandbox_id)
            .await
    }

    // formal: blocked — Read prepared completion for the observed parent and original claimed Workspace. | Async Workspace store | Use the exact observed parent and original claimed Workspace. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    async fn read_completion(
        &self,
        parent: &Sandbox,
    ) -> Result<Option<Self::Completion>, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .prepared_workspace_completion(parent, self.workspace)
            .await
    }

    // formal: blocked — Complete the observed prepared receipt for the same parent under the store claim. | Async runtime and guarded store | The exact prepared receipt and retained parent are carried to the same claim settlement. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    async fn complete(
        &self,
        parent: &Sandbox,
        completed: Self::Completion,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .complete_prepared(self.workspace, parent, completed, self.now)
            .await
    }
}

impl WorkspaceWorker {
    // formal: blocked — Drive the Runner's admitted prepared discovery and settlement effects through exact store and runtime ports. | Async prepared-discovery and settlement ports | Missing parent or prepared completion falls through; a selected completion settles even when it schedules a retry. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    pub(super) async fn transfer_prepared(
        &self,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        transfer_prepared(
            &WorkspacePreparedTransfer {
                worker: self,
                workspace,
                now,
            },
            workspace.bootstrap_profile_slot(),
            workspace.work.prepare_recovery.is_some(),
        )
        .await
    }

    // formal: blocked — Execute the prepared completion decisions and guarded publication through the legacy aggregate and async store. | Runtime inspection, clock, legacy Workspace aggregate and guarded store | Budget before inspection; actual retry before missing execution; exact two receipts and pin before fresh publication. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    pub(in crate::sandbox) async fn complete_prepared(
        &self,
        workspace: &Workspace,
        sandbox: &Sandbox,
        completed: layer2_core::sandbox::store::WorkspacePreparationCompletion,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let (lease, _) = self
            .dependencies
            .store
            .workspace_operation(workspace)
            .await?;
        super::support::workspace_effect_budget(&lease)?;
        let execution = match prepared_completion_open(
            self.inspect_prepared(sandbox).await,
            workspace.work.execution,
        ) {
            PreparedCompletionOpening::RetryInspection(error) => {
                let mut failure = failure(error);
                failure.retryable = true;
                self.handle_failure(workspace.clone(), failure, now).await?;
                return Ok(());
            }
            PreparedCompletionOpening::MissingExecution => {
                return Err(SandboxStoreError::Corrupt(
                    "prepared Workspace execution missing".into(),
                ));
            }
            PreparedCompletionOpening::Validate(execution) => execution,
        };
        let prepare = WorkspaceRequest::with_clone_depth(
            format!("workspace:{}:prepare:v1", workspace.id),
            workspace.id.to_string(),
            workspace.name.clone(),
            RuntimeWorkspaceSource::Init,
            execution.clone_depth,
        );
        let setup = WorkspaceSetupRequest::with_timeouts(
            format!("workspace:{}:setup:v1", workspace.id),
            workspace.id.to_string(),
            workspace.name.clone(),
            workspace.profile.content.preparation_commands(),
            execution.command_timeout_seconds,
            execution.total_timeout_seconds,
            layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
        );
        let (directory, directory_receipt) =
            super::support::prepared_directory_facts(&prepare, &completed.prepare);
        let (setup_request, setup_identity, commands) =
            super::support::prepared_setup_facts(&setup, &completed.setup);
        let setup_receipt = PreparedSetupReceipt {
            identity: setup_identity,
            commands: &commands,
        };
        if !prepared_completion_receipts_match(
            workspace.source == WorkspaceSource::Empty,
            workspace.profile.content.credential_commands().len(),
            &workspace.path,
            directory,
            directory_receipt,
            setup_request,
            setup_receipt,
        ) {
            let mut failure = WorkerFailure::invalid_receipt();
            failure.retryable = true;
            self.handle_failure(workspace.clone(), failure, now).await?;
            return Ok(());
        }
        let mut next = workspace.clone();
        next.record_resolved_commit(completed.prepare.resolved_commit)
            .map_err(|_| SandboxStoreError::Corrupt("prepared Workspace commit invalid".into()))?;
        self.dependencies
            .store
            .pin_workspace_effect_target(workspace, &lease, sandbox, &[])
            .await?;
        self.dependencies
            .store
            .publish_workspace_initialization(
                workspace,
                sandbox,
                &lease,
                next,
                &rfc3339_at(SystemTime::now()),
            )
            .await?;
        Operation::workspace_finished(workspace, End::Succeeded);
        Ok(())
    }

    // formal: blocked — Read the retained request and observe the Runtime through the selected prepared binding and read decisions. | Retained runtime request and adapter | Inspect only the exact selected binding and preserve the adapter result. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    async fn inspect_prepared(&self, sandbox: &Sandbox) -> layer3_adapter::Result<()> {
        let binding = prepared_inspection_binding(sandbox.runtime.as_ref())
            .map_err(|_| AdapterError::Rejected("prepared runtime missing".into()))?;
        let request = super::super::runtime_attachment::retained_runtime_request(
            sandbox,
            binding,
            &self.config.deployment_id,
        )?;
        let started = std::time::Instant::now();
        let result = self.dependencies.adapter.inspect_runtime(&request).await;
        tracing::info!(sandbox_id = %sandbox.id, elapsed_ms = started.elapsed().as_millis() as u64, succeeded = result.is_ok(), "Prepared Workspace runtime inspection completed");
        match prepared_transfer_read(result) {
            PreparedRead::Continue(inspected) => validate_inspection(sandbox, &inspected),
            PreparedRead::Ordinary => {
                Err(AdapterError::Unavailable("prepared runtime absent".into()))
            }
            PreparedRead::Error(error) => Err(error),
        }
    }
}

// formal: blocked — Project the retained binding, actual inspection and process validator into prepared_inspection_continuation and prepared_inspection_reply. | Shared Sandbox runtime_process_matches validator | The Runner admits the actual status for validation only under a matching running observation and preserves the exact refusal. | sandbox::workspace_worker::prepared::tests::prepared_inspection_keeps_the_exact_process_refusal, sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::workspace_transfer_refuses_replaced_runtime_and_stale_workspace_lease
fn validate_inspection(
    sandbox: &Sandbox,
    inspected: &RuntimeInspection,
) -> layer3_adapter::Result<()> {
    let binding = sandbox.runtime.as_ref().map(|binding| PreparedBinding {
        runtime: &binding.runtime_id,
        generation: binding.provision_generation,
        boot: binding.boot_id.as_deref(),
    });
    let observed = PreparedRuntime {
        handle: inspected.observation.handle.as_str(),
        sandbox: &inspected.observation.sandbox_id,
        generation: inspected.observation.generation,
        running: inspected.observation.lifecycle.is_running(),
    };
    let status = inspected.status.as_ref().map(|status| PreparedStatus {
        installation_ready: status.installation_ready,
        credential_ready: status.credential_ready,
        restore_pending: status.restore_pending,
    });
    let action = prepared_inspection_action(
        sandbox.id.as_str(),
        binding,
        observed,
        status,
        PreparedProcess::Unread,
    );
    let action = match prepared_inspection_continuation(action, inspected.status.as_ref()) {
        PreparedInspectionContinuation::Check(status_fields) => {
            let process = prepared_process_observation(sandbox.runtime_process_matches(status_fields));
            prepared_inspection_action(sandbox.id.as_str(), binding, observed, status, process)
        }
        PreparedInspectionContinuation::Finish(action) => action,
    };
    prepared_inspection_reply(action).map_err(|refusal| match refusal {
        PreparedInspectionRefusal::Rejected(detail) => AdapterError::Rejected(detail.into()),
        PreparedInspectionRefusal::Unavailable(detail) => AdapterError::Unavailable(detail.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{
        HomeVolumePolicy, HomeVolumeReceipt, RuntimeLifecycle, RuntimeObservation,
    };

    #[test]
    fn prepared_inspection_keeps_the_exact_process_refusal() {
        let mut parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 64,
                template_name: "fixture".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-volume".into(),
        })
        .unwrap();
        let identity = home.attachment().unwrap().identity().unwrap();
        parent.lifecycle.home = Some(Box::new(home));
        let binding = parent.runtime.as_mut().unwrap();
        binding.boot_id = Some("a".repeat(32));
        let binding = binding.clone();
        let generation = binding.provision_generation.unwrap();
        let observation = RuntimeObservation {
            sandbox_id: parent.id.to_string(),
            generation,
            handle: RuntimeHandle(binding.runtime_id.clone()),
            image_sha256: "fixture-image".into(),
            spec_fingerprint: "fixture-spec".into(),
            runtime_contract: "4".into(),
            lifecycle: RuntimeLifecycle {
                state: "running".into(),
                reason: None,
            },
        };
        let status = serde_json::from_value(serde_json::json!({
            "sandbox_id": parent.id.as_str(), "generation": generation,
            "home_identity": identity, "boot_id": binding.boot_id,
            "installation_ready": true, "credential_ready": true,
            "restore_pending": false, "agent_processes": 0,
        }))
        .unwrap();
        let inspection = RuntimeInspection {
            observation,
            status: Some(status),
        };
        parent.validate().unwrap();
        assert_eq!(validate_inspection(&parent, &inspection), Ok(()));

        let mut absent_status = inspection.clone();
        absent_status.status = None;
        let mut absent_binding = parent.clone();
        absent_binding.runtime = None;
        assert_eq!(
            validate_inspection(&absent_binding, &absent_status),
            Err(AdapterError::Rejected("prepared runtime missing".into()))
        );
        assert_eq!(
            validate_inspection(&parent, &absent_status),
            Err(AdapterError::Rejected(
                "prepared runtime status missing".into()
            ))
        );

        let mut invalid = inspection.clone();
        invalid.status.as_mut().unwrap().home_identity = "foreign-home".into();
        assert_eq!(
            validate_inspection(&parent, &invalid),
            Err(AdapterError::Rejected(
                "prepared runtime identity invalid".into()
            ))
        );
        invalid.observation.handle = RuntimeHandle("foreign-runtime".into());
        assert_eq!(
            validate_inspection(&parent, &invalid),
            Err(AdapterError::Unavailable(
                "prepared Workspace runtime is no longer ready".into()
            ))
        );

        let mut replacement = inspection.clone();
        replacement.status.as_mut().unwrap().boot_id = "b".repeat(32);
        assert_eq!(
            validate_inspection(&parent, &replacement),
            Err(AdapterError::Unavailable(
                "prepared Workspace runtime is no longer ready".into()
            ))
        );
        let mut not_ready = inspection;
        not_ready.status.as_mut().unwrap().installation_ready = false;
        assert_eq!(
            validate_inspection(&parent, &not_ready),
            Err(AdapterError::Unavailable(
                "prepared Workspace runtime is no longer ready".into()
            ))
        );
    }
}
