//! Real publication transactions with a synthetic skill runtime.
use super::super::*;
use crate::store::agent_ownership::MongoAgentOwnership;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, OwnershipStore, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::*;
use layer2_core::sandbox::{AgentLogEntry, AgentSkillInstallStatus, Worktree};
use layer2_core::{Authorization, Caller, Capability};
use mongodb::bson::doc;
use mongodb::Client;

mod fixture;
mod store;
use fixture::ProbeFixture;
use store::ProbeStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn live_skill_install_replays_pinned_material_after_lost_response() {
    super::exercise_live_skill_install_replays_pinned_material_after_lost_response().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_native_session_reaches_ready_through_owned_home_intent() {
    super::super::warm_handoff_tests::prepared_native_session_reaches_ready_through_owned_home_intent()
        .await;
}

#[derive(Clone, Copy, Debug)]
enum Case {
    KnownAbort,
    UnknownCommitted,
    FailedReadback,
    ParentPause,
    ParentRuntime,
    Stop,
    Delete,
    Owner,
    Valid,
    UnprovedBoundary,
    Refusal,
    Metadata,
    SnapshotSandbox,
    SnapshotWorkspace,
    SnapshotWorktree,
    WorkspaceRemoving,
    WorktreeRemoving,
    MissingSandbox,
    MissingWorkspace,
    MissingWorktree,
    AbortThenPause,
    RollbackLateReceipt,
}

async fn run(case: Case, segmented: bool) {
    let ProbeFixture {
        mut h,
        skills,
        pending,
        admin,
        app,
        database,
        observation,
        faults,
        owner,
        startup,
        scoped,
    } = fixture::create(case, segmented).await;
    let ownership = if matches!(case, Case::Owner) {
        let store = Arc::new(MongoAgentOwnership::open(&admin, &database).await.unwrap());
        h.store = Arc::new(
            (*h.store)
                .clone()
                .enable_agent_ownership(fixture::STARTUP_MEMBER.into())
                .await
                .unwrap(),
        );
        Some(store)
    } else {
        None
    };
    let store = Arc::new(ProbeStore {
        inner: h.store.clone(),
        cleanup_worker: startup,
        admin: admin.clone(),
        app,
        case,
        attempts: AtomicUsize::new(0),
        observation: observation.clone(),
        ownership,
        claimed: Mutex::new(None),
        proposed: Mutex::new(None),
        before: Mutex::new(None),
    });
    // Skill work runs only under the receiver that holds the Agent; its claim
    // holder is that member.
    let mut config =
        AgentWorkerConfig::new(fixture::STARTUP_MEMBER, DEPLOYMENT_ID).with_ownership(Some(owner));
    config.lease_duration = Duration::from_secs(30);
    config.open_timeout = Duration::from_secs(2);
    h.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: h.adapter.clone(),
            skills: skills.clone(),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        config,
    );
    h.worker
        .install_scoped_operations(
            crate::sandbox::agent_worker::support::effects::ScopedAgentOperations {
                controls: h.worker.mongo_controls(scoped.clone()),
                connections: h.worker.scoped_connections(scoped.clone()),
            },
            scoped.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    let result = h
        .worker
        .execute_claimed_for_test(pending.clone(), h.now)
        .await;
    let claimed = store
        .claimed
        .lock()
        .unwrap()
        .clone()
        .expect("the scoped worker claims the pending skill");
    fixture::clear(&admin).await;
    // The injected commit error can precede the applied commit's visibility.
    crate::store::test_visibility::majority_barrier(&admin, &database).await;
    let saved = h.stored(&claimed.id).await;
    let logs = h.store.agent_log(&claimed.id, 0, 100).await.unwrap();
    let mut requests = h.backend.install_skill_requests();
    requests.extend(faults.refused_skills.lock().unwrap().iter().cloned());
    let installs = requests.len();
    let terminals = logs
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                AgentLogKind::SkillInstallationChanged {
                    status: AgentSkillInstallStatus::Installed | AgentSkillInstallStatus::Failed,
                    ..
                }
            )
        })
        .count();
    let attempts = store.attempts.load(Ordering::SeqCst);
    let proposed = store.proposed.lock().unwrap().clone();
    let before = store.before.lock().unwrap().clone();
    let observation = observation.lock().unwrap().clone();
    eprintln!("SKILL_PARENT_PUBLICATION case={case:?} segmented={segmented} succeeded={} proposals={attempts} installs={installs} terminal_logs={terminals} status={:?} commits={} update_failures={} readback_injected={}",
        result.is_ok(), saved.work.live_skills[0].status, observation.commits, observation.update_failures, observation.readback_injected);
    // Cleanup precedes assertions so a reproduced product failure leaves no database.
    admin.database(&database).drop().await.unwrap();
    assert_eq!(installs, 1, "{case:?}: native installation count");
    let (runtime, installed) = &requests[0];
    assert_eq!(runtime, &h.runtime);
    assert_eq!(
        installed.authority_fence,
        claimed.work.lease.as_ref().unwrap().fence
    );
    assert_eq!(
        installed.request.install,
        layer3_adapter::AgentSkillInstallRequest::new(
            layer3_adapter::AgentSlot::new(claimed.id.as_str()),
            super::runtime_skill("7.0", 'a', "archive"),
        ),
        "the original operation ID, digest and material must reach the runtime"
    );
    assert_eq!(
        installed.request.rt_op_id,
        super::skill_material_tests::install_skill_key(&claimed).as_str()
    );
    assert_eq!(saved.profile, claimed.profile);
    assert_eq!(saved.work.original_open, claimed.work.original_open);
    assert_eq!(
        saved.conversation.conversation_id,
        claimed.conversation.conversation_id
    );
    assert_eq!(
        saved.conversation.runtime_generation,
        claimed.conversation.runtime_generation
    );
    assert_eq!(skills.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        saved.work.live_skills[0].material.as_ref().unwrap().version,
        "7.0"
    );
    match case {
        Case::Valid
        | Case::UnprovedBoundary
        | Case::Refusal
        | Case::Metadata
        | Case::RollbackLateReceipt => {
            assert_eq!(result, Ok(()));
            assert_eq!(attempts, 1);
            assert_eq!(terminals, 1);
            assert_eq!(saved, proposed.unwrap().agent);
            assert_eq!(
                saved.work.live_skills[0].status,
                if matches!(case, Case::Refusal) {
                    AgentSkillInstallStatus::Failed
                } else {
                    AgentSkillInstallStatus::Installed
                }
            );
        }
        Case::MissingSandbox | Case::MissingWorkspace | Case::MissingWorktree => {
            assert_eq!(result, Err(SandboxStoreError::NotFound));
            assert_eq!(attempts, 1);
            assert_eq!(terminals, 0);
            assert_eq!(saved, before.unwrap());
        }
        Case::KnownAbort => {
            assert_eq!(result, Ok(()));
            assert_eq!(attempts, 2);
            assert_eq!(observation.update_failures, 5);
            assert_eq!(terminals, 1);
            assert_eq!(
                saved.work.live_skills[0].status,
                AgentSkillInstallStatus::Installed
            );
        }
        Case::UnknownCommitted | Case::FailedReadback => {
            assert_eq!(
                attempts, 1,
                "ambiguous commit must not create a new proposal"
            );
            assert_eq!(observation.commits, 5);
            if matches!(case, Case::FailedReadback) {
                assert!(observation.readback_injected);
                assert!(
                    matches!(result, Err(SandboxStoreError::Unavailable(_))),
                    "{result:?}"
                );
                // An unavailable readback does not establish whether commit happened.
                // Require one complete exact state, never a partial or fresh proposal.
                if saved.work.live_skills[0].status == AgentSkillInstallStatus::Pending {
                    assert_eq!(
                        saved,
                        before.unwrap(),
                        "exact pre-publication state retained"
                    );
                    assert_eq!(terminals, 0);
                } else {
                    assert_eq!(
                        saved,
                        proposed.unwrap().agent,
                        "exact original committed receipt"
                    );
                    assert_eq!(terminals, 1);
                }
            } else {
                assert_eq!(result, Ok(()));
                assert_eq!(
                    saved,
                    proposed.unwrap().agent,
                    "exact original proposal receipt"
                );
                assert_eq!(terminals, 1);
                assert_eq!(
                    saved.work.live_skills[0].status,
                    AgentSkillInstallStatus::Installed
                );
            }
        }
        Case::Stop | Case::Delete => {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
            assert_eq!(attempts, 1);
            assert_eq!(
                saved.work.live_skills[0].status,
                AgentSkillInstallStatus::Failed
            );
            assert_eq!(
                saved.work.live_skills[0].error.as_deref(),
                Some("agent_stopped_before_skill_confirmation")
            );
            assert!(!logs.iter().any(|e| matches!(
                e.kind,
                AgentLogKind::SkillInstallationChanged {
                    status: AgentSkillInstallStatus::Installed,
                    ..
                }
            )));
        }
        Case::Owner
        | Case::ParentPause
        | Case::ParentRuntime
        | Case::SnapshotSandbox
        | Case::SnapshotWorkspace
        | Case::SnapshotWorktree
        | Case::WorkspaceRemoving
        | Case::WorktreeRemoving
        | Case::AbortThenPause => {
            assert_eq!(
                result,
                Err(SandboxStoreError::Conflict),
                "{case:?}: changed authority must fence the completed native result"
            );
            assert_eq!(attempts, 1);
            assert_eq!(terminals, 0);
            assert_eq!(
                saved.work.live_skills[0].status,
                AgentSkillInstallStatus::Pending
            );
        }
    }
}

macro_rules! contract {
    ($name:ident, $case:ident) => {
        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
        async fn $name() {
            for segmented in [false, true] {
                run(Case::$case, segmented).await;
            }
        }
    };
}
contract!(known_abort_one_native_install_one_terminal_log, KnownAbort);
contract!(
    unknown_commit_uses_original_receipt_without_new_proposal,
    UnknownCommitted
);
contract!(
    failed_readback_remains_unavailable_without_new_proposal,
    FailedReadback
);
contract!(
    parent_pause_after_last_read_must_fence_skill_publication,
    ParentPause
);
contract!(
    parent_runtime_after_last_read_must_fence_skill_publication,
    ParentRuntime
);
contract!(stop_after_last_read_is_not_overwritten, Stop);
contract!(delete_after_last_read_is_not_overwritten, Delete);
contract!(owner_replacement_after_last_read_is_not_overwritten, Owner);

contract!(valid_result_publishes_original_material_once, Valid);
contract!(terminal_refusal_publishes_original_material_once, Refusal);
contract!(
    compatible_parent_metadata_does_not_invalidate_result,
    Metadata
);
contract!(
    parent_pause_after_snapshot_requires_a_shared_write,
    SnapshotSandbox
);
contract!(
    workspace_removal_after_snapshot_requires_a_shared_write,
    SnapshotWorkspace
);
contract!(
    worktree_removal_after_snapshot_requires_a_shared_write,
    SnapshotWorktree
);
contract!(
    workspace_removal_after_last_read_refuses_result,
    WorkspaceRemoving
);
contract!(
    worktree_removal_after_last_read_refuses_result,
    WorktreeRemoving
);
contract!(
    missing_sandbox_refuses_result_without_partial_publication,
    MissingSandbox
);
contract!(
    missing_workspace_refuses_result_without_partial_publication,
    MissingWorkspace
);
contract!(
    missing_worktree_refuses_result_without_partial_publication,
    MissingWorktree
);
contract!(
    known_abort_revalidates_changed_parent_without_reinstalling,
    AbortThenPause
);
contract!(
    rollback_is_atomic_and_late_receipt_survives_parent_pause,
    RollbackLateReceipt
);

contract!(
    generic_work_publication_cannot_bypass_parent_proof,
    UnprovedBoundary
);
