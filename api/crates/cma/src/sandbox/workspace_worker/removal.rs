use std::future::Future;
use std::time::{Duration, SystemTime};

use cma_operation_runner::fenced_timeout::rollback_phase;
use cma_operation_runner::removal::{
    classify_removal_reply, offline_removal_allowed, removal_child_slots, removal_finality_budget_ms,
    removal_parent_action, removal_request_allowed, RemovalChild, RemovalChildScope,
    RemovalParentAction, RemovalPublication, RemovalSendFailure,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer3_adapter::wire::v4::{RemoveWorkspacePayload, RemoveWorkspaceRequest, RemoveWorkspaceResponse};
use layer3_adapter::{AdapterError, AgentSlot};

use crate::sandbox::lifecycle_diagnostics::{End, Operation};

use super::support::WorkerFailure;
use super::WorkspaceWorker;

// formal: blocked — The standard sort proposes index order. removal_child_slots checks the entire proposal and retains the original IDs. | removal_agent_slots_preserve_the_original_inventory
fn removal_agent_slots<'a>(
    workspace: RemovalChildScope<'_>,
    children: &[RemovalChild<'a>],
) -> Result<Vec<&'a str>, SandboxStoreError> {
    let mut order: Vec<_> = (0..children.len()).collect();
    order.sort_unstable_by_key(|&index| children[index].id);
    removal_child_slots(workspace, children, &order).ok_or_else(|| {
        SandboxStoreError::Corrupt("Workspace removal child inventory is inconsistent".into())
    })
}

// formal: blocked — Project child records, call removal_request_allowed and removal_child_slots, and use the existing typed wire envelope. | removal_agent_slots_preserve_the_original_inventory
pub(super) fn removal_request(
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    originating_fence: u64,
    children: &[Agent],
) -> Result<RemoveWorkspaceRequest, SandboxStoreError> {
    if !removal_request_allowed(workspace.status, lease.op_kind) {
        return Err(SandboxStoreError::Conflict);
    }
    let provenance =
        super::support::workspace_mutation_provenance(workspace, parent, originating_fence)?;
    let workspace_scope = RemovalChildScope {
        workspace_id: workspace.id.as_str(),
        sandbox_id: parent.id.as_str(),
        owner: parent.owner.as_str(),
    };
    let child_records: Vec<_> = children
        .iter()
        .map(|child| RemovalChild {
            id: child.id.as_str(),
            scope: RemovalChildScope {
                workspace_id: child.workspace_id.as_str(),
                sandbox_id: child.sandbox_id.as_str(),
                owner: child.owner.as_str(),
            },
        })
        .collect();
    let owned = removal_agent_slots(workspace_scope, &child_records)?;
    let request = RemoveWorkspacePayload {
        rt_op_id: lease
            .effect_keys(workspace.id.as_str())
            .supervisor_operation_key("remove-workspace")
            .to_string(),
        workspace_id: workspace.id.to_string(),
        name: workspace.name.clone(),
        agent_slots: owned
            .into_iter()
            .map(|id| AgentSlot(id.to_string()))
            .collect(),
    };
    Ok(RemoveWorkspaceRequest::new_v4(
        lease.op_fence,
        request,
        provenance,
    ))
}

// formal: blocked — Await the runtime response, apply classify_removal_reply, and await only the selected settlement with the original context. | removal_settlement_waits_for_the_reply_and_the_selected_write
async fn run_removal_settlement<SendError, StoreError, Context, Retry, Publish>(
    request: &RemoveWorkspaceRequest,
    send: impl Future<Output = Result<RemoveWorkspaceResponse, RemovalSendFailure<SendError>>>,
    conflict: StoreError,
    context: Context,
    try_offline: impl FnOnce(Context, SendError) -> Retry,
    publish: impl FnOnce(Context) -> Publish,
) -> Result<(), StoreError>
where
    Retry: Future<Output = Result<(), StoreError>>,
    Publish: Future<Output = Result<(), StoreError>>,
{
    let reply = send.await;
    let request = request.request_identity();
    let plan = match reply {
        Ok(ref response) => classify_removal_reply(request, Ok(response.reply_evidence())),
        Err(error) => classify_removal_reply(request, Err(error)),
    };
    match plan {
        RemovalPublication::Conflict => Err(conflict),
        RemovalPublication::TryOffline(error) => try_offline(context, error).await,
        RemovalPublication::Publish => publish(context).await,
    }
}

#[cfg(test)]
fn validate_removal_receipt(
    request: &RemoveWorkspaceRequest,
    response: &RemoveWorkspaceResponse,
) -> Result<(), SandboxStoreError> {
    // The supervisor returns this typed receipt only after it proves child
    // process finality and isolates the exact Workspace incarnation.
    matches!(
        classify_removal_reply::<_, ()>(request.request_identity(), Ok(response.reply_evidence())),
        RemovalPublication::Publish,
    )
    .then_some(())
    .ok_or(SandboxStoreError::Conflict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::RemoveWorkspaceReceipt;

    #[test]
    fn removal_agent_slots_preserve_the_original_inventory() {
        let scope = RemovalChildScope {
            workspace_id: "workspace",
            sandbox_id: "sandbox",
            owner: "owner",
        };
        let child = |id| RemovalChild { id, scope };

        let children = [child("é"), child("a-b"), child("a"), child("z")];
        assert_eq!(removal_agent_slots(scope, &children).unwrap(), ["a", "a-b", "z", "é"]);
        assert!(removal_agent_slots(scope, &[]).unwrap().is_empty());
        for malformed in [
            [child("same"), child("same")],
            [child("a"), RemovalChild {
                id: "b",
                scope: RemovalChildScope { owner: "foreign", ..scope },
            }],
        ] {
            assert!(matches!(
                removal_agent_slots(scope, &malformed),
                Err(SandboxStoreError::Corrupt(message))
                    if message == "Workspace removal child inventory is inconsistent",
            ));
        }
    }

    #[test]
    fn removal_receipt_must_match_the_claimed_operation_and_incarnation() {
        let request = RemoveWorkspaceRequest::new(
            12,
            RemoveWorkspacePayload {
                rt_op_id: "workspace-op".into(),
                workspace_id: "wks_test".into(),
                name: "project".into(),
                agent_slots: vec![],
            },
        );
        let receipt = RemoveWorkspaceResponse::new(
            request.authority_fence,
            RemoveWorkspaceReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                workspace_id: request.request.workspace_id.clone(),
            },
        );
        assert_eq!(validate_removal_receipt(&request, &receipt), Ok(()));
        let mutations: [fn(&mut RemoveWorkspaceResponse); 3] = [
            |r| r.authority_fence -= 1,
            |r| r.receipt.rt_op_id = "other-op".into(),
            |r| r.receipt.workspace_id = "wks_other".into(),
        ];
        for mutate in mutations {
            let mut changed = receipt.clone();
            mutate(&mut changed);
            assert_eq!(
                validate_removal_receipt(&request, &changed),
                Err(SandboxStoreError::Conflict)
            );
        }
    }

    #[test]
    fn removal_settlement_waits_for_the_reply_and_the_selected_write() {
        use std::cell::{Cell, RefCell};
        use std::future::{poll_fn, Future};
        use std::pin::pin;
        use std::task::{Context, Poll, Waker};

        let request = RemoveWorkspaceRequest::new(
            19,
            RemoveWorkspacePayload {
                rt_op_id: "operation".into(),
                workspace_id: "workspace".into(),
                name: "checkout".into(),
                agent_slots: Vec::new(),
            },
        );
        let receipt = |fence, operation: &str, workspace: &str| {
            RemoveWorkspaceResponse::new(
                fence,
                RemoveWorkspaceReceipt {
                    rt_op_id: operation.into(),
                    workspace_id: workspace.into(),
                },
            )
        };
        for (observed, effect, write_result) in [
            (
                Ok(receipt(19, "operation", "workspace")),
                Some("publish"),
                Ok(()),
            ),
            (
                Ok(receipt(19, "operation", "workspace")),
                Some("publish"),
                Err("write refused"),
            ),
            (
                Ok(receipt(18, "operation", "workspace")),
                None,
                Err("conflict"),
            ),
            (
                Ok(receipt(19, "foreign", "workspace")),
                None,
                Err("conflict"),
            ),
            (
                Ok(receipt(19, "operation", "foreign")),
                None,
                Err("conflict"),
            ),
            (Err(RemovalSendFailure::StaleFence), None, Err("conflict")),
            (
                Err(RemovalSendFailure::Unavailable("timed out")),
                Some("offline"),
                Ok(()),
            ),
            (
                Err(RemovalSendFailure::Unavailable("owner lease passed")),
                Some("offline"),
                Err("read refused"),
            ),
        ] {
            let expected_error = match &observed {
                Err(RemovalSendFailure::Unavailable(error)) => Some(*error),
                _ => None,
            };
            let given_context = ("workspace", "original-runtime", 19_u64);
            let events = RefCell::new(Vec::new());
            let reply_ready = Cell::new(false);
            let settlement_ready = Cell::new(false);
            let wait_for_settlement = || {
                poll_fn(|_| {
                    if settlement_ready.get() {
                        Poll::Ready(write_result)
                    } else {
                        Poll::Pending
                    }
                })
            };
            let mut future = pin!(run_removal_settlement(
                &request,
                async {
                    events.borrow_mut().push("send");
                    poll_fn(|_| {
                        if reply_ready.get() {
                            Poll::Ready(())
                        } else {
                            Poll::Pending
                        }
                    })
                    .await;
                    observed
                },
                "conflict",
                given_context,
                |context, error| {
                    assert_eq!(context, given_context);
                    assert_eq!(Some(error), expected_error);
                    events.borrow_mut().push("offline");
                    wait_for_settlement()
                },
                |context| {
                    assert_eq!(context, given_context);
                    events.borrow_mut().push("publish");
                    wait_for_settlement()
                },
            ));
            let mut task = Context::from_waker(Waker::noop());

            assert_eq!(future.as_mut().poll(&mut task), Poll::Pending);
            assert_eq!(*events.borrow(), ["send"]);
            reply_ready.set(true);
            match effect {
                Some(effect) => {
                    assert_eq!(future.as_mut().poll(&mut task), Poll::Pending);
                    assert_eq!(*events.borrow(), ["send", effect]);
                    settlement_ready.set(true);
                    assert_eq!(future.as_mut().poll(&mut task), Poll::Ready(write_result));
                    assert_eq!(*events.borrow(), ["send", effect]);
                }
                None => {
                    assert_eq!(
                        future.as_mut().poll(&mut task),
                        Poll::Ready(Err("conflict"))
                    );
                    assert_eq!(*events.borrow(), ["send"]);
                }
            }
        }
    }
}

#[cfg(test)]
mod removal_fixture {
    use super::*;
    use crate::sandbox::workspace_worker::{WorkspaceWorkerConfig, WorkspaceWorkerDependencies};
    use layer3_adapter::wire::v4::{InitializeWorkspaceRequest, InitializeWorkspaceResponse};
    use layer3_adapter::{
        AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
        InspectionAdmission, ResourceReading, RuntimeAdoptionRequest, RuntimeHandle,
        RuntimeInspection, RuntimeObservation, SandboxAdapter, SandboxSpec,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    pub(crate) type RemovalRequests = Arc<Mutex<Vec<RemoveWorkspaceRequest>>>;

    struct RecordingAdapter {
        adapter: Arc<dyn SandboxAdapter>,
        removals: RemovalRequests,
        lose_reply: AtomicBool,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for RecordingAdapter {
        fn capabilities(&self) -> AdapterCapabilities {
            self.adapter.capabilities()
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("Workspace worker provisioned a runtime")
        }

        async fn runtime_inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
            self.adapter.runtime_inventory().await
        }

        async fn inspect_runtime_after(
            &self,
            request: &RuntimeAdoptionRequest,
            admission: &InspectionAdmission,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
            self.adapter.inspect_runtime_after(request, admission).await
        }

        async fn initialize_workspace(
            &self,
            runtime: &RuntimeHandle,
            request: &InitializeWorkspaceRequest,
        ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
            self.adapter.initialize_workspace(runtime, request).await
        }

        async fn remove_workspace(
            &self,
            runtime: &RuntimeHandle,
            request: &RemoveWorkspaceRequest,
        ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
            self.removals.lock().unwrap().push(request.clone());
            let response = self.adapter.remove_workspace(runtime, request).await?;
            if self.lose_reply.swap(false, Ordering::Relaxed) {
                return Err(AdapterError::Unavailable(
                    "RemoveWorkspace acknowledgement was lost".into(),
                ));
            }
            Ok(response)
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
        pub(crate) fn new_recording_removals(
            dependencies: WorkspaceWorkerDependencies,
            config: WorkspaceWorkerConfig,
            removals: RemovalRequests,
        ) -> Arc<Self> {
            Self::new_recording_removals_with_reply_loss(dependencies, config, removals, false)
        }

        pub(crate) fn new_recording_removals_with_reply_loss(
            mut dependencies: WorkspaceWorkerDependencies,
            config: WorkspaceWorkerConfig,
            removals: RemovalRequests,
            lose_reply: bool,
        ) -> Arc<Self> {
            dependencies.adapter = Arc::new(RecordingAdapter {
                adapter: dependencies.adapter,
                removals,
                lose_reply: AtomicBool::new(lose_reply),
            });
            Self::new(dependencies, config)
        }
    }
}

fn removal_authority_blocker(parent: &Sandbox) -> Option<WorkerFailure> {
    let Ok(authorities) = layer2_core::sandbox::store::WorkAuthority::current() else {
        return Some(WorkerFailure::retryable("Workspace work authority expired"));
    };
    if authorities
        .iter()
        .filter_map(|authority| authority.parent())
        .any(|original| {
            original.id == parent.id
                && (original.owner != parent.owner
                    || original.status != parent.status
                    || original.runtime != parent.runtime
                    || original.credential.key_generation != parent.credential.key_generation
                    || original.lifecycle.runtime_generation_high_water
                        != parent.lifecycle.runtime_generation_high_water
                    || !super::same_parent_operation(original, parent))
        })
    {
        return Some(WorkerFailure::retryable(
            "Workspace parent runtime authority changed",
        ));
    }
    None
}

impl WorkspaceWorker {
    pub(super) async fn remove(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let parent = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if self
            .settle_offline_removal(&parent, &workspace, now)
            .await?
        {
            return Ok(());
        }
        if let Some(failure) = removal_authority_blocker(&parent) {
            return self.handle_failure(workspace, failure, now).await;
        }
        let archive_verified = parent
            .lifecycle
            .retirement_archive
            .as_ref()
            .map(|archive| archive.verified.is_some());
        let advance_children = match removal_parent_action(
            parent.status,
            parent.owner.as_str(),
            workspace.owner.as_str(),
            parent.lifecycle.checkpoint_capture.is_some(),
            archive_verified,
        ) {
            RemovalParentAction::Conflict => return Err(SandboxStoreError::Conflict),
            RemovalParentAction::RetryPaused => {
                let failure = WorkerFailure::retryable("paused Workspace child settlement is pending");
                return self.handle_failure(workspace, failure, now).await;
            }
            RemovalParentAction::RetryPausing => {
                let failure = WorkerFailure::retryable("sandbox runtime is not ready");
                return self.handle_failure(workspace, failure, now).await;
            }
            RemovalParentAction::AdvanceChildren => true,
            RemovalParentAction::WaitForChildren => false,
        };
        let (lease, originating_fence) = self
            .dependencies
            .store
            .workspace_operation(&workspace)
            .await?;
        if !rollback_phase(lease.phase)
            && super::support::workspace_effect_budget(&lease).is_err()
        {
            return self.fence_expired_removal(workspace, &lease, now).await;
        }
        let children = if advance_children {
            self.dependencies
                .store
                .advance_workspace_removal_children(&workspace, &parent, &lease, &rfc3339_at(now))
                .await?
        } else {
            None
        };
        let Some(children) = children else {
            // Child Stop and Delete each need a separate worker pass.
            if advance_children {
                return self
                    .reschedule(workspace, now + self.config.pending_delay())
                    .await;
            }
            return self
                .handle_failure(
                    workspace,
                    WorkerFailure::retryable("Workspace removal is waiting for child settlement"),
                    now,
                )
                .await;
        };
        let (observed, runtime) = match self.runtime(&workspace).await {
            Ok(value) => value,
            Err(error) => return self.handle_failure(workspace, error, now).await,
        };
        let request = removal_request(&workspace, &observed, &lease, originating_fence, &children)?;
        let Some(owner) = self.sandbox_owner(&observed, &runtime).await else {
            // Nothing was sent; retry under freshly confirmed custody.
            return self
                .handle_failure(workspace, super::owner::custody_unconfirmed(), now)
                .await;
        };
        self.dependencies
            .store
            .pin_workspace_effect_target(&workspace, &lease, &observed, &children)
            .await?;
        WorkAuthority::current()?;
        let budget = if let Some(probe_ms) = removal_finality_budget_ms(lease.phase) {
            // The saved target and original operation key still bind the
            // supervisor's process and directory finality checks.
            Duration::from_millis(probe_ms)
        } else if let Ok(budget) = super::support::workspace_effect_budget(&lease) {
            budget
        } else {
            return self.fence_expired_removal(workspace, &lease, now).await;
        };
        let send = async {
            let reply = tokio::time::timeout(budget, async {
                owner
                    .send(
                        &runtime,
                        self.dependencies
                            .adapter
                            .remove_workspace(&runtime, &request),
                    )
                    .await
                    .unwrap_or_else(|| Err(super::owner::owner_lease_passed()))
            })
            .await;
            match reply {
                Ok(Ok(response)) => Ok(response),
                Ok(Err(AdapterError::StaleFence { .. })) => Err(RemovalSendFailure::StaleFence),
                Ok(Err(error)) => Err(RemovalSendFailure::Unavailable(error)),
                Err(_) => Err(RemovalSendFailure::Unavailable(AdapterError::Unavailable(
                    "Workspace removal deadline elapsed with process finality unconfirmed".into(),
                ))),
            }
        };
        run_removal_settlement(
            &request,
            send,
            SandboxStoreError::Conflict,
            workspace,
            |workspace, error| async move {
                let parent = self
                    .dependencies
                    .store
                    .get_sandbox(&workspace.sandbox_id)
                    .await?;
                if let Some(parent) = parent {
                    if self
                        .settle_offline_removal(&parent, &workspace, now)
                        .await?
                    {
                        return Ok(());
                    }
                }
                tracing::warn!(workspace_id = %workspace.id, %error, "Workspace removal receipt was unavailable");
                self.handle_failure(
                    workspace,
                    WorkerFailure::retryable("Workspace removal receipt is unavailable"),
                    now,
                )
                .await
            },
            |workspace| async move {
                self.dependencies
                    .store
                    .publish_workspace_removal(
                        &workspace,
                        &observed,
                        &lease,
                        &rfc3339_at(SystemTime::now()),
                    )
                    .await?;
                Operation::workspace_finished(&workspace, End::Succeeded);
                Ok(())
            },
        )
        .await
    }

    async fn fence_expired_removal(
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
            WorkerFailure::retryable("Workspace removal requires finality confirmation"),
            now,
        )
        .await
    }

    // formal: blocked — Await the store only when offline_removal_allowed admits the parent and owner. | offline_removal_requires_a_paused_or_retired_parent_and_matching_owner
    async fn settle_offline_removal(
        &self,
        parent: &Sandbox,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if !offline_removal_allowed(
            parent.status,
            parent.owner.as_str(),
            workspace.owner.as_str(),
        ) {
            return Ok(false);
        }
        let removed = self
            .dependencies
            .store
            .settle_offline_workspace_work(workspace, rfc3339_at(now))
            .await?;
        if removed {
            Operation::workspace_finished(workspace, End::Succeeded);
        }
        Ok(removed)
    }
}

#[cfg(test)]
#[path = "paused_delete_audit_tests.rs"]
mod paused_delete_audit_tests;
