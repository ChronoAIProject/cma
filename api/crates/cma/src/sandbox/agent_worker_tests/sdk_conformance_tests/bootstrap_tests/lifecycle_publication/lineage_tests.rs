use super::*;
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationLineage,
    AgentWorkPublicationParents, VersionedWorktree,
};
use layer2_core::sandbox::{AgentPreparationStage, AgentWorkLease, SandboxEventKind, Worktree};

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

async fn claim_publication(fixture: &Fixture, waiting: &Agent) -> Agent {
    let claim = fixture.claim_startup(waiting, None).await.unwrap().unwrap();
    let store = &fixture.bootstrap.harness.store;
    let mut worktree = claim.worktree;
    let revision = worktree.revision;
    assert!(worktree.base_commit.is_empty());
    worktree.base_commit = claim.workspace.resolved_commit.unwrap();
    worktree.revision += 1;
    store.save_worktree(revision, worktree).await.unwrap();

    // This publication CAS also expects the ordinary lease projection. Seed
    // that projection from the real StartAgent claim before arming the fault.
    let mut agent = claim.agent;
    assert!(agent.work.lease.is_none());
    agent.work.lease = Some(AgentWorkLease {
        holder: claim.lease.owner_member,
        fence: claim.lease.op_fence,
        expires_at: rfc3339_at(
            mongodb::bson::DateTime::from_millis(claim.lease.lease_until_ms).to_system_time(),
        ),
    });
    let revision = agent.revision;
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    agent
}

fn rejected_publication(claimed: &Agent, original_worktree: &Worktree) -> AgentWorkMutation {
    let lease = claimed.operation_lease().unwrap();
    let appended_at = rfc3339_at(SystemTime::now());
    let failure = TypedFailure {
        class: "agent_lineage_invalid".into(),
        detail: "agent parent records do not describe the same runtime resources".into(),
    };
    let mut agent = claimed.clone();
    agent.work.settle(appended_at.clone());
    agent.fail(failure.clone(), appended_at.clone()).unwrap();
    agent.conversation.last_seq += 1;
    let mut worktree = original_worktree.clone();
    worktree.transition(WorktreeStatus::Failed).unwrap();
    AgentWorkMutation {
        expected_agent_revision: claimed.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent,
        worktree: Some(VersionedWorktree {
            expected_revision: original_worktree.revision,
            worktree,
        }),
        appended_at,
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: claimed.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }),
        agent_logs: vec![AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::AddWorktree,
            failure,
        }],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn rejected_lineage_is_fenced_on_every_publication_attempt() {
    for repair in [true, false] {
        let fixture = Fixture::new().await;
        let h = &fixture.bootstrap.harness;
        let waiting = fixture.bootstrap.admit(None).await;
        fixture.bootstrap.ready().await;
        let claimed = claim_publication(&fixture, &waiting).await;
        assert_eq!(claimed.status, AgentStatus::Starting);
        assert_eq!(
            claimed.operation_lease().map(|lease| lease.op_kind),
            Some(MajorOpKind::StartAgent)
        );
        assert!(claimed.has_no_runtime_effects());
        let sandbox = h
            .store
            .get_sandbox(&claimed.sandbox_id)
            .await
            .unwrap()
            .unwrap();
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
        if repair {
            let revision = workspace.revision;
            workspace.resolved_commit = Some("b".repeat(40));
            workspace.revision += 1;
            h.store
                .save_workspace(revision, workspace.clone())
                .await
                .unwrap();
            *fixture.trace.repair_after_abort.lock().unwrap() = Some(claimed.id.clone());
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
        let observed = AgentWorkPublicationParents {
            sandbox_revision: sandbox.revision,
            workspace_revision: workspace.revision,
            worktree_revision: original_worktree.revision,
            lineage: AgentWorkPublicationLineage::Rejected {
                workspace_foreign: workspace.owner != claimed.owner,
            },
        };
        let proposal = rejected_publication(&claimed, &original_worktree);
        fixture.transient(doc! {"times":1_i32}.into()).await;
        let requests = h.backend.requests().await.len();
        // The scheduler will refuse a fresh claim against a foreign Workspace.
        // Retry the publication under the original claim and rejection proof.
        let first = h
            .store
            .try_publish_agent_work(proposal.clone(), observed)
            .await;
        let second = match &first {
            Ok(AgentWorkPublication::KnownAborted) => {
                Some(h.store.try_publish_agent_work(proposal, observed).await)
            }
            _ => None,
        };
        fixture.disable().await;
        assert_eq!(first, Ok(AgentWorkPublication::KnownAborted));
        let result = second.unwrap().and_then(|outcome| match outcome {
            AgentWorkPublication::Published => Ok(()),
            AgentWorkPublication::KnownAborted => panic!("the second publication must resolve"),
        });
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
