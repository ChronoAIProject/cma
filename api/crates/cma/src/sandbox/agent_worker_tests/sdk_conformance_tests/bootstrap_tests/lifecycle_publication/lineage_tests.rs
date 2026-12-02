use super::*;
use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::SandboxEventKind;

pub(super) async fn repair_workspace_commit(store: &MongoSandboxStore, id: &AgentId) {
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let mut workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        workspace.resolved_commit.as_ref(),
        Some(&worktree.base_commit)
    );
    let revision = workspace.revision;
    workspace.resolved_commit = Some(worktree.base_commit);
    workspace.revision += 1;
    store.save_workspace(revision, workspace).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn rejected_lineage_is_fenced_on_every_publication_attempt() {
    for (repair, foreign_owner) in [(true, false), (false, true), (false, false)] {
        let fixture = Fixture::with_options(false, true).await;
        let h = &fixture.bootstrap.harness;
        let first_prompt = foreign_owner.then_some("Keep the admitted prompt for settlement");
        if first_prompt.is_some() {
            crate::store::agent_log_segments::startup_failure::tests::configure_funding(
                &fixture.admin.database(&fixture.database),
                &h.workspace.owner,
            )
            .await;
        }
        let waiting = fixture.bootstrap.admit(first_prompt).await;
        fixture.bootstrap.ready().await;
        let mut worktree = h
            .store
            .get_worktree(&waiting.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let previous_revision = worktree.revision;
        worktree.base_commit = fixture
            .bootstrap
            .ready_workspace
            .resolved_commit
            .clone()
            .unwrap();
        worktree.revision += 1;
        h.store
            .save_worktree(previous_revision, worktree)
            .await
            .unwrap();
        let authority = fixture
            .coordinator
            .as_ref()
            .unwrap()
            .acquire_target(&AgentPlacementTarget {
                agent_id: waiting.id.clone(),
                sandbox_id: waiting.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let claim = authority
            .run(fixture.claim_startup(&waiting, None))
            .await
            .unwrap()
            .map_err(|error| error.store_error)
            .unwrap()
            .unwrap();
        let claimed = claim.agent.clone();
        let first_command = claim.first_command.clone();
        let first_hold = claim.first_command_hold.clone();
        assert_eq!(first_command.is_some(), first_prompt.is_some());
        assert_eq!(first_hold.is_some(), first_prompt.is_some());
        assert_eq!(claim.receiver_epoch, Some(authority.token.epoch));
        assert_eq!(claimed.status, AgentStatus::Starting);
        assert_eq!(
            claimed.operation_lease().map(|lease| lease.op_kind),
            Some(MajorOpKind::StartAgent)
        );
        assert!(claimed.has_no_runtime_effects());
        let mut workspace = h
            .store
            .get_workspace(&claimed.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let original_worktree = h
            .store
            .get_worktree(&claimed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            workspace.resolved_commit.as_ref(),
            Some(&original_worktree.base_commit)
        );
        if !foreign_owner {
            let revision = workspace.revision;
            workspace.resolved_commit = Some("b".repeat(40));
            workspace.revision += 1;
            h.store
                .save_workspace(revision, workspace.clone())
                .await
                .unwrap();
        } else {
            // A consistently foreign Workspace cannot be constructed through the public store.
            let changed = fixture.admin.database(&fixture.database)
                .collection::<Document>("workspaces")
                .update_one(
                    doc! {"_id":claimed.workspace_id.as_str()},
                    doc! {
                        "$set":{"owner":"foreign-workspace-fixture", "record.owner":"foreign-workspace-fixture"},
                        "$inc":{"revision":1_i64, "record.revision":1_i64},
                    },
                ).await.unwrap();
            assert_eq!(changed.matched_count, 1);
            workspace = h
                .store
                .get_workspace(&claimed.workspace_id)
                .await
                .unwrap()
                .unwrap();
        }
        if repair {
            *fixture.trace.repair_after_abort.lock().unwrap() = Some(claimed.id.clone());
        }
        fixture.transient(doc! {"times":1_i32}.into()).await;
        let requests = h.backend.requests().await.len();
        let result = h
            .worker
            .execute_numbered_startup_for_test(claim, &authority)
            .await
            .map(|outcome| assert_eq!(outcome, Outcome::Published))
            .map_err(|error| match error {
                ExecError::Store(error) => error,
                other => panic!("unexpected startup error: {other}"),
            });
        fixture.disable().await;
        let agent = h.stored(&claimed.id).await;
        let parent = h
            .store
            .get_workspace(&claimed.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = h
            .store
            .get_worktree(&claimed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let logs = h.store.agent_log(&claimed.id, 0, 100).await.unwrap();
        let events = h
            .store
            .sandbox_events(&claimed.sandbox_id, 0, 100)
            .await
            .unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(&event.kind,
                    SandboxEventKind::AgentStatusChanged {
                        agent_id, from: AgentStatus::Starting, to: AgentStatus::Failed,
                    } if agent_id == &claimed.id
                ))
                .count(),
            usize::from(!repair),
        );
        if let Some(receipt) = first_command {
            let command = h
                .store
                .get_command(&receipt.envelope.command_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(command.receipt, receipt);
            assert_eq!(command.status, AgentResponseStatus::Failed);
            assert_eq!(
                command.work.failure.unwrap().code,
                CommandFailureCode::AgentUnavailable
            );
            let db = fixture.admin.database(&fixture.database);
            let reservation = db
                .collection::<Document>("model_budget_reservations")
                .find_one(doc! {"_id": first_hold.unwrap()})
                .await
                .unwrap()
                .unwrap();
            assert!(reservation
                .get_document("record")
                .unwrap()
                .get_document("reservation")
                .unwrap()
                .get_bool("settled")
                .unwrap());
        }
        let failures = logs
            .iter()
            .filter(|entry| {
                entry
                    .kind
                    .initial_preparation_failure()
                    .is_some_and(|(_, failure)| failure.class == "agent_lineage_invalid")
                    || matches!(
                        entry.kind,
                        AgentLogKind::StatusChanged {
                            from: AgentStatus::Starting,
                            to: AgentStatus::Failed
                        }
                    )
            })
            .count();
        assert_eq!(h.backend.requests().await.len(), requests);
        fixture.cleanup().await;

        assert!(fixture.trace.repair_after_abort.lock().unwrap().is_none());
        assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 2);
        if repair {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
            assert_eq!(agent, claimed);
            assert_eq!(worktree, original_worktree);
            assert_eq!(parent.resolved_commit.as_ref(), Some(&worktree.base_commit));
            assert_eq!(failures, 0);
        } else {
            result.unwrap();
            assert_eq!(agent.status, AgentStatus::Failed);
            assert!(agent.operation_lease().is_none());
            assert_eq!(agent.operation_fence(), claimed.operation_fence());
            assert_eq!(
                agent.failure.as_ref().unwrap().class,
                "agent_lineage_invalid"
            );
            assert_eq!(worktree.status, WorktreeStatus::Failed);
            assert_eq!(parent, workspace);
            assert_eq!(failures, 1);
        }
    }
}
