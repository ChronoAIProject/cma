use super::*;

fn gate_hex_op(seed: u64) -> String {
    format!("{seed:064x}")
}

fn gate_scoped_slot_mutation(
    workspace_id: &str,
    repo_name: &str,
    slot: &str,
    action: &'static str,
    rt_op_id: String,
    fence: u64,
    fingerprint: [u8; 32],
) -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: workspace_id.into(),
            slot: slot.into(),
        },
        action,
        rt_op_id,
        originating_fence: fence,
        fingerprint,
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some(repo_name.into()),
        historical_worktree: Some(slot.into()),
    }
}

fn gate_remove_workspace_mutation(
    workspace_id: &str,
    repo_name: &str,
    rt_op_id: String,
    fence: u64,
    fingerprint: [u8; 32],
) -> Mutation {
    Mutation {
        scope: MutationScope::Workspace {
            workspace: workspace_id.into(),
        },
        action: "remove_workspace",
        rt_op_id,
        originating_fence: fence,
        fingerprint,
        descendants: Descendants::Invalidate,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some(repo_name.into()),
        historical_worktree: None,
    }
}

#[tokio::test]
async fn workspace_removal_accepts_conflict_cleaned_losers_and_rejects_unverified_slots() {
    use crate::install::InstallIntent;
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
    use crate::supervisor::indexed_tests::fixture::test_credential;
    use crate::supervisor::mutation_fingerprint;
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, RemoveWorkspacePayload, WorktreeTarget};
    use layer3_adapter::AgentSlot;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-rm-conflict-evidence-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    supervisor
        .prepare_installation_for_test(&InstallIntent::new("gate-rm-conflict-install", Vec::new()))
        .await
        .unwrap();
    supervisor
        .install_credential_for_test("gate-rm-conflict-cred", &test_credential())
        .await
        .unwrap();

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };

    // Part 1: Workspace removal listing purged winner + immediate conflict loser +
    // deferred .lock conflict loser finished during remove_workspace_effect (with NO
    // prior Purge receipt for either loser) must succeed cleanly.
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");
    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-rm".into(),
    };
    let op_win = gate_hex_op(0x101);
    let op_imm = gate_hex_op(0x102);
    let op_def = gate_hex_op(0x103);
    let (win_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-win",
        &op_win,
    )
    .await;
    let (imm_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-lose-immediate",
        &op_imm,
    )
    .await;
    let (def_binding, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace",
        &target,
        "slot-lose-deferred",
        &op_def,
    )
    .await;

    let win_res = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "open_agent_complete",
                op_win.clone(),
                1,
                [0x11; 32],
            ),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);

    // Immediate conflict cleanup: persists fenced evidence before removing SlotBinding.
    let imm_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose-immediate",
                "open_agent_complete",
                op_imm.clone(),
                1,
                [0x12; 32],
            ),
            imm_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(imm_err.code, "agent_slot_identity_changed");
    assert!(!imm_err.retryable);
    assert!(SlotBinding::read(&supervisor.config, &imm_binding.slot)
        .unwrap()
        .is_none());
    let imm_evidence = WorktreeConflictCleanupEvidence::read(&supervisor.config, &imm_binding.slot)
        .unwrap()
        .expect("immediate conflict cleanup must persist durable fenced evidence");
    assert_eq!(imm_evidence.workspace_id, "workspace");
    assert_eq!(imm_evidence.operation, op_imm);
    assert_eq!(imm_evidence.fence.fenced_at, 1);

    // Deferred .lock conflict cleanup: keeps SlotBinding pending until lock clears.
    let def_branch = crate::worktree::slot_branch("shared-rm", &op_def);
    let def_lock = repo
        .join(".git/refs/heads")
        .join(format!("{def_branch}.lock"));
    std::fs::write(&def_lock, b"").unwrap();
    let def_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose-deferred",
                "open_agent_complete",
                op_def.clone(),
                1,
                [0x13; 32],
            ),
            def_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(def_err.code, "slot_branch_cleanup_unavailable");
    assert!(def_err.retryable);
    assert!(
        SlotBinding::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .expect("deferred loser SlotBinding must remain pending")
            .worktree_conflict_cleanup
    );
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .is_none(),
        "evidence must not be written before branch deletion succeeds"
    );

    // Purge only the winner; neither loser has a PurgeAgentSlot receipt.
    let op_purge_win = gate_hex_op(0x104);
    let purge_win_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win.clone(),
        slot: win_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_win_receipt = supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "purge_agent_slot",
                op_purge_win.clone(),
                2,
                mutation_fingerprint(&purge_win_payload).unwrap(),
            ),
            purge_win_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(purge_win_receipt.rt_op_id, op_purge_win);
    assert!(SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .is_none());

    // Clear the ref lock and remove the workspace listing winner + both losers.
    std::fs::remove_file(&def_lock).unwrap();
    let op_remove = gate_hex_op(0x105);
    let remove_payload = RemoveWorkspacePayload {
        rt_op_id: op_remove.clone(),
        workspace_id: "workspace".into(),
        name: "project".into(),
        agent_slots: vec![
            win_binding.slot.clone(),
            imm_binding.slot.clone(),
            def_binding.slot.clone(),
        ],
    };
    let remove_mutation = gate_remove_workspace_mutation(
        "workspace",
        "project",
        op_remove.clone(),
        3,
        mutation_fingerprint(&remove_payload).unwrap(),
    );
    let removed = supervisor
        .dispatch_mutation(
            3,
            remove_mutation.clone(),
            remove_payload.clone(),
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed.rt_op_id, op_remove);
    assert_eq!(removed.workspace_id, "workspace");
    assert!(!repo.exists());
    assert!(SlotBinding::read(&supervisor.config, &def_binding.slot)
        .unwrap()
        .is_none());
    let def_evidence = WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
        .unwrap()
        .expect("deferred cleanup finished during workspace removal must persist evidence");
    assert_eq!(def_evidence.operation, op_def);

    // Settled replay of RemoveWorkspace remains idempotent, and recovery prunes
    // superseded evidence files cleanly without leaking across recreation.
    let replayed = supervisor
        .dispatch_mutation(3, remove_mutation, remove_payload, None, |s, p, st, pl| {
            Box::pin(s.remove_workspace_effect(p, st, pl))
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replayed, removed);
    supervisor.recover_journals().await.unwrap();
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &imm_binding.slot)
            .unwrap()
            .is_none()
    );
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &def_binding.slot)
            .unwrap()
            .is_none()
    );

    // Part 2: Listing an unknown/unverified slot still fails closed with
    // workspace_removal_lineage_changed.
    let repo_fail = supervisor.config.home.join("project-fail");
    init_gate_test_git_repo(&repo_fail, "workspace-fail");
    let target_fail = WorktreeTarget {
        workspace: "project-fail".into(),
        name: "shared-fail".into(),
    };
    let op_win2 = gate_hex_op(0x111);
    let op_lose2 = gate_hex_op(0x112);
    let (win2, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-fail",
        &target_fail,
        "slot-win-2",
        &op_win2,
    )
    .await;
    let (lose2, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-fail",
        &target_fail,
        "slot-lose-2",
        &op_lose2,
    )
    .await;
    supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace-fail",
                "project-fail",
                "slot-win-2",
                "open_agent_complete",
                op_win2,
                1,
                [0x21; 32],
            ),
            win2.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        supervisor
            .dispatch_mutation(
                1,
                gate_scoped_slot_mutation(
                    "workspace-fail",
                    "project-fail",
                    "slot-lose-2",
                    "open_agent_complete",
                    op_lose2,
                    1,
                    [0x22; 32],
                ),
                lose2.clone(),
                None,
                publish_effect,
            )
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    let op_purge_win2 = gate_hex_op(0x113);
    let purge_win2 = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win2.clone(),
        slot: win2.slot.clone(),
        worktree: Some(target_fail),
    };
    supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace-fail",
                "project-fail",
                "slot-win-2",
                "purge_agent_slot",
                op_purge_win2,
                2,
                mutation_fingerprint(&purge_win2).unwrap(),
            ),
            purge_win2,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    let op_rm_unknown = gate_hex_op(0x114);
    let rm_unknown = RemoveWorkspacePayload {
        rt_op_id: op_rm_unknown.clone(),
        workspace_id: "workspace-fail".into(),
        name: "project-fail".into(),
        agent_slots: vec![win2.slot, lose2.slot, AgentSlot::new("slot-unknown")],
    };
    let unknown_err = supervisor
        .dispatch_mutation(
            3,
            gate_remove_workspace_mutation(
                "workspace-fail",
                "project-fail",
                op_rm_unknown,
                3,
                mutation_fingerprint(&rm_unknown).unwrap(),
            ),
            rm_unknown,
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown_err.code, "workspace_removal_lineage_changed");
    assert!(!unknown_err.retryable);
    assert!(repo_fail.is_dir());

    // Part 3: If the loser's Git branch reappears / is not actually gone, workspace
    // removal must still fail closed despite the persisted evidence file.
    let repo_branch = supervisor.config.home.join("project-branch");
    init_gate_test_git_repo(&repo_branch, "workspace-branch");
    let target_branch = WorktreeTarget {
        workspace: "project-branch".into(),
        name: "shared-branch".into(),
    };
    let op_win3 = gate_hex_op(0x121);
    let op_lose3 = gate_hex_op(0x122);
    let (win3, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-branch",
        &target_branch,
        "slot-win-3",
        &op_win3,
    )
    .await;
    let (lose3, _, _) = stage_gate_test_binding_for_workspace(
        &supervisor.config,
        "workspace-branch",
        &target_branch,
        "slot-lose-3",
        &op_lose3,
    )
    .await;
    supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace-branch",
                "project-branch",
                "slot-win-3",
                "open_agent_complete",
                op_win3,
                1,
                [0x31; 32],
            ),
            win3.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        supervisor
            .dispatch_mutation(
                1,
                gate_scoped_slot_mutation(
                    "workspace-branch",
                    "project-branch",
                    "slot-lose-3",
                    "open_agent_complete",
                    op_lose3.clone(),
                    1,
                    [0x32; 32],
                ),
                lose3.clone(),
                None,
                publish_effect,
            )
            .await
            .unwrap_err()
            .code,
        "agent_slot_identity_changed"
    );
    let op_purge_win3 = gate_hex_op(0x123);
    let purge_win3 = PurgeAgentSlotPayload {
        rt_op_id: op_purge_win3.clone(),
        slot: win3.slot.clone(),
        worktree: Some(target_branch),
    };
    supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace-branch",
                "project-branch",
                "slot-win-3",
                "purge_agent_slot",
                op_purge_win3,
                2,
                mutation_fingerprint(&purge_win3).unwrap(),
            ),
            purge_win3,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    let recreated_branch = crate::worktree::slot_branch("shared-branch", &op_lose3);
    let git_out = std::process::Command::new("git")
        .current_dir(&repo_branch)
        .args(["branch", &recreated_branch])
        .output()
        .unwrap();
    assert!(git_out.status.success(), "{git_out:?}");
    let op_rm_branch = gate_hex_op(0x124);
    let rm_branch = RemoveWorkspacePayload {
        rt_op_id: op_rm_branch.clone(),
        workspace_id: "workspace-branch".into(),
        name: "project-branch".into(),
        agent_slots: vec![win3.slot, lose3.slot],
    };
    let branch_err = supervisor
        .dispatch_mutation(
            3,
            gate_remove_workspace_mutation(
                "workspace-branch",
                "project-branch",
                op_rm_branch,
                3,
                mutation_fingerprint(&rm_branch).unwrap(),
            ),
            rm_branch,
            None,
            |s, p, st, pl| Box::pin(s.remove_workspace_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(branch_err.code, "workspace_removal_lineage_changed");
    assert!(repo_branch.is_dir());

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn purge_agent_slot_and_replay_succeed_for_conflict_cleaned_loser_without_touching_winner() {
    use crate::mutation_ledger::MutationOutcome;
    use crate::supervisor::agent::receipts::SlotBinding;
    use crate::supervisor::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
    use crate::supervisor::mutation_fingerprint;
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, WorktreeTarget};
    use layer3_adapter::AgentSlot;

    let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "cma-gate-purge-conflict-replay-{}",
        uuid::Uuid::new_v4()
    ));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let repo = supervisor.config.home.join("project");
    init_gate_test_git_repo(&repo, "workspace");

    let target = WorktreeTarget {
        workspace: "project".into(),
        name: "shared-purge".into(),
    };
    let op_win = gate_hex_op(0x201);
    let op_lose = gate_hex_op(0x202);
    let op_crash = gate_hex_op(0x205);
    let (win_binding, _win_stage, win_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-win", &op_win).await;
    let (lose_binding, lose_stage, lose_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-lose", &op_lose).await;
    let (crash_binding, crash_stage, crash_reg) =
        stage_gate_test_binding(&supervisor.config, &target, "slot-crash", &op_crash).await;

    let publish_effect: MutationExecutor<SlotBinding, serde_json::Value> =
        |supervisor, permit, _started, binding| {
            Box::pin(async move {
                match supervisor.publish_slot_worktree(permit, &binding).await? {
                    Ok(()) => Ok(Ok(serde_json::json!({"published": true}))),
                    Err(refusal) => Ok(Err(refusal)),
                }
            })
        };

    // Publish winner cleanly and place a sentinel inside its live checkout.
    let win_res = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-win",
                "open_agent_complete",
                op_win.clone(),
                1,
                [0x41; 32],
            ),
            win_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(win_res["published"], true);
    let published =
        crate::worktree::expected_path(&supervisor.config.home, "project", "shared-purge");
    let winner_sentinel = published.join("winner-sentinel");
    std::fs::write(&winner_sentinel, b"winner-live").unwrap();

    // Loser hits target conflict, persists fenced evidence, and removes its SlotBinding.
    let lose_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-lose",
                "open_agent_complete",
                op_lose.clone(),
                1,
                [0x42; 32],
            ),
            lose_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(lose_err.code, "agent_slot_identity_changed");
    assert!(!lose_stage.exists() && !lose_reg.exists());
    assert!(SlotBinding::read(&supervisor.config, &lose_binding.slot)
        .unwrap()
        .is_none());
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &lose_binding.slot)
            .unwrap()
            .is_some()
    );

    // Purge loser while winner still occupies target checkout -> succeeds cleanly.
    let op_purge_1 = gate_hex_op(0x203);
    let purge_1_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_1.clone(),
        slot: lose_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_1_mutation = gate_scoped_slot_mutation(
        "workspace",
        "project",
        "slot-lose",
        "purge_agent_slot",
        op_purge_1.clone(),
        2,
        mutation_fingerprint(&purge_1_payload).unwrap(),
    );
    for _ in 0..2 {
        let receipt = supervisor
            .dispatch_mutation(
                2,
                purge_1_mutation.clone(),
                purge_1_payload.clone(),
                None,
                |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.rt_op_id, op_purge_1);
        assert_eq!(receipt.slot, lose_binding.slot);
    }

    // Exercise direct started=true replay of purge_agent_slot_effect (simulating
    // crash replay before finish_mutation commits) while winner still occupies path.
    let op_purge_2 = gate_hex_op(0x204);
    let purge_2_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_2.clone(),
        slot: lose_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let purge_2_mutation = gate_scoped_slot_mutation(
        "workspace",
        "project",
        "slot-lose",
        "purge_agent_slot",
        op_purge_2.clone(),
        3,
        mutation_fingerprint(&purge_2_payload).unwrap(),
    );
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(3, purge_2_mutation)
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    for started in [false, true] {
        let receipt = supervisor
            .purge_agent_slot_effect(&permit, started, purge_2_payload.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.rt_op_id, op_purge_2);
        assert_eq!(receipt.slot, lose_binding.slot);
    }
    ledger
        .finish_mutation(
            &permit,
            MutationOutcome::Completed {
                receipt: serde_json::json!({
                    "rt_op_id": op_purge_2,
                    "slot": lose_binding.slot,
                }),
            },
        )
        .await
        .unwrap()
        .unwrap();

    // Crash-safety check: if crash happened after persisting evidence and before
    // removing SlotBinding, purge finishes removing SlotBinding cleanly.
    let crash_branch = crate::worktree::slot_branch("shared-purge", &op_crash);
    let crash_lock = repo
        .join(".git/refs/heads")
        .join(format!("{crash_branch}.lock"));
    std::fs::write(&crash_lock, b"").unwrap();
    let crash_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-crash",
                "open_agent_complete",
                op_crash.clone(),
                1,
                [0x45; 32],
            ),
            crash_binding.clone(),
            None,
            publish_effect,
        )
        .await
        .unwrap_err();
    assert_eq!(crash_err.code, "slot_branch_cleanup_unavailable");
    assert!(!crash_stage.exists() && !crash_reg.exists());
    std::fs::remove_file(&crash_lock).unwrap();
    let pending_crash = SlotBinding::read(&supervisor.config, &crash_binding.slot)
        .unwrap()
        .unwrap();
    let pre_fence = ledger
        .read_conflict_cleanup_fence(
            pending_crash.workspace.clone(),
            pending_crash.slot.as_str().to_owned(),
            pending_crash.operation.clone(),
        )
        .await
        .unwrap();
    WorktreeConflictCleanupEvidence::from_binding(&supervisor.config, &pending_crash, pre_fence)
        .unwrap()
        .write(&supervisor.config)
        .unwrap();
    assert!(
        SlotBinding::read(&supervisor.config, &crash_binding.slot)
            .unwrap()
            .is_some(),
        "simulated crash point retains SlotBinding after persisting evidence"
    );
    let op_purge_crash = gate_hex_op(0x206);
    let purge_crash_payload = PurgeAgentSlotPayload {
        rt_op_id: op_purge_crash.clone(),
        slot: crash_binding.slot.clone(),
        worktree: Some(target.clone()),
    };
    let crash_receipt = supervisor
        .dispatch_mutation(
            2,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-crash",
                "purge_agent_slot",
                op_purge_crash.clone(),
                2,
                mutation_fingerprint(&purge_crash_payload).unwrap(),
            ),
            purge_crash_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(crash_receipt.rt_op_id, op_purge_crash);
    assert!(SlotBinding::read(&supervisor.config, &crash_binding.slot)
        .unwrap()
        .is_none());
    assert!(
        WorktreeConflictCleanupEvidence::read(&supervisor.config, &crash_binding.slot)
            .unwrap()
            .is_some()
    );

    // An unrelated slot with NO conflict-cleanup evidence targeting the winner's
    // live checkout path must still be rejected.
    let op_unverified = gate_hex_op(0x207);
    let unverified_payload = PurgeAgentSlotPayload {
        rt_op_id: op_unverified.clone(),
        slot: AgentSlot::new("slot-unverified"),
        worktree: Some(target),
    };
    let unverified_err = supervisor
        .dispatch_mutation(
            1,
            gate_scoped_slot_mutation(
                "workspace",
                "project",
                "slot-unverified",
                "purge_agent_slot",
                op_unverified,
                1,
                mutation_fingerprint(&unverified_payload).unwrap(),
            ),
            unverified_payload,
            None,
            |s, p, st, pl| Box::pin(s.purge_agent_slot_effect(p, st, pl)),
        )
        .await
        .unwrap_err();
    assert_eq!(unverified_err.code, "agent_slot_identity_changed");

    // Winner's checkout, sentinel, branch, Git registration, and SlotBinding are
    // 100% untouched after all loser purge and replay calls.
    win_binding
        .worktree_identity
        .unwrap()
        .require(&published)
        .unwrap();
    assert_eq!(std::fs::read(&winner_sentinel).unwrap(), b"winner-live");
    assert!(win_reg.is_dir());
    assert_eq!(
        std::fs::read_to_string(win_reg.join("gitdir"))
            .unwrap()
            .trim_end(),
        published.join(".git").to_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(win_reg.join("locked"))
            .unwrap()
            .trim_end(),
        op_win
    );
    let winner_branch = crate::worktree::slot_branch("shared-purge", &op_win);
    assert_eq!(
        gate_test_slot_branches(&repo, "shared-purge"),
        vec![format!("refs/heads/{winner_branch}")]
    );
    let current_win = SlotBinding::read(&supervisor.config, &win_binding.slot)
        .unwrap()
        .expect("winner SlotBinding must remain intact");
    assert!(current_win.same_writer_lineage(&win_binding));

    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}
