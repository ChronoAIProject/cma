use super::*;

pub(super) async fn assert_early_rollback(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    harness: &Harness,
    ctx: &OperationContext,
    original: layer2_core::sandbox::Agent,
) {
    use crate::sandbox::worker::fenced_timeout::{FencedTimeoutGuard, Outcome};
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::sandbox::agent_io::AgentResponseStatus;
    use layer2_core::sandbox::store::{AgentLogStore, WorktreeStore};
    use layer2_core::sandbox::{FirstMessageDelivery, WorktreeStatus};
    let phases = store.sandbox_phases("provisioning");
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    let guard = FencedTimeoutGuard::new(&phases, &clock);
    let at = layer2_core::now_rfc3339();
    let receipt = original
        .conversation
        .first_message
        .as_ref()
        .unwrap()
        .common_binding
        .as_ref()
        .unwrap()
        .receipt()
        .clone();
    let command_id = &receipt.envelope.command_id;
    let before = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(before.status, AgentResponseStatus::Queued);
    let outcome = guard
        .run(
            ctx,
            async { Err(PhaseBError::Fatal) },
            async |fenced| {
                let workspace = store
                    .get_workspace(&original.workspace_id)
                    .await
                    .unwrap()
                    .unwrap();
                assert!(claim_tests::claim(store, &workspace).await.is_none());
                let proof = harness
                    .worker
                    .fence_create_allocation(store, fenced)
                    .await?
                    .unwrap();
                let (proof, receipt) = harness
                    .worker
                    .capture_create_rollback(store, fenced, proof)
                    .await?
                    .unwrap();
                Ok(Some((proof, (fenced.clone(), receipt))))
            },
            async |()| panic!("rollback published success"),
            async |(proof, (fenced, receipt)), cause| {
                let parents = database.collection::<Document>("sandboxes");
                let parent_id = doc! {"_id": ctx.sandbox_id.as_str()};
                parents
                    .update_one(
                        parent_id.clone(),
                        doc! {"$set": {"op_create_workspace.id": "wsp_foreign"}},
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    store
                        .commit_create_rollback(&fenced, proof.clone(), cause, receipt.clone(), &at)
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
                parents
                    .update_one(
                        parent_id,
                        doc! {"$set": {"op_create_workspace.id": original.workspace_id.as_str()}},
                    )
                    .await
                    .unwrap();
                let trees = database.collection::<Document>("worktrees");
                let tree_id = doc! {"_id": original.worktree_id.as_str()};
                let old = trees.find_one(tree_id.clone()).await.unwrap().unwrap();
                trees
                    .update_one(
                        tree_id.clone(),
                        doc! {"$set": {"op_lease": {"op_fence": 2_i64}}},
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    store
                        .commit_create_rollback(&fenced, proof.clone(), cause, receipt.clone(), &at)
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
                assert_eq!(
                    store.get_agent(&original.id).await.unwrap().unwrap(),
                    original
                );
                assert_eq!(
                    store
                        .get_workspace(&original.workspace_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .status,
                    WorkspaceStatus::Preparing
                );
                assert_eq!(
                    store
                        .get_sandbox(&ctx.sandbox_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .status,
                    SandboxStatus::Provisioning
                );
                trees.replace_one(tree_id, old).await.unwrap();
                let agents = database.collection::<Document>("agents");
                let agent_id = doc! {"_id": original.id.as_str()};
                let old = agents.find_one(agent_id.clone()).await.unwrap().unwrap();
                agents
                    .update_one(
                        agent_id.clone(),
                        doc! {
                            "$set": {"op_lease.owner_member": "successor"},
                        },
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    store
                        .commit_create_rollback(&fenced, proof.clone(), cause, receipt.clone(), &at)
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
                assert_eq!(
                    store.get_command(command_id).await.unwrap().unwrap(),
                    before
                );
                assert_eq!(
                    store
                        .get_worktree(&original.worktree_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .status,
                    WorktreeStatus::Creating
                );
                agents.replace_one(agent_id, old).await.unwrap();
                let first = store
                    .commit_create_rollback(&fenced, proof.clone(), cause, receipt.clone(), &at)
                    .await?;
                assert_eq!(first, Confirmed::Applied(()));
                assert_eq!(
                    store
                        .commit_create_rollback(&fenced, proof, cause, receipt, &at)
                        .await?,
                    Confirmed::Replayed(())
                );
                Ok(first)
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::RolledBack);
    let failed = store.get_agent(&original.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_parent_failed"
    );
    assert!(failed.operation_lease().is_none());
    assert!(failed.has_no_runtime_effects());
    let logs = store.agent_log(&original.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                entry.kind,
                layer2_core::sandbox::AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                }
            ))
            .count(),
        1
    );
    let terminal = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(terminal.status, AgentResponseStatus::Failed);
    assert_eq!(terminal.receipt, receipt);
    assert_eq!(terminal.revision, before.revision + 1);
    assert!(terminal.work.dispatch.is_none());
    assert_eq!(
        failed.conversation.last_seq,
        original.conversation.last_seq + 1
    );
    let input = failed.conversation.first_message.unwrap();
    assert_eq!(input.text, "Synthetic initial input");
    assert_eq!(input.state, FirstMessageDelivery::Failed);
    assert_eq!(input.attempt, 0);
    assert_eq!(
        store
            .get_workspace(&original.workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Failed
    );
    assert_eq!(
        store
            .get_worktree(&original.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    let commands = database.collection::<Document>("agent_commands");
    assert_eq!(
        commands
            .count_documents(doc! {"agent_id": original.id.as_str(), "status":"failed"})
            .await
            .unwrap(),
        1
    );
}
