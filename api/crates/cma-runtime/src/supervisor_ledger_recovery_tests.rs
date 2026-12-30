//! Supervisor fault regressions adapted from the independent PR 1463 probes.
use super::*;
use crate::ledger_storage::fault_vfs::{Event, State as FaultState, Vfs};
use crate::mutation_journal::Status;
use crate::mutation_ledger::{Fenced, MutationOutcome, MutationPermit};
use crate::supervisor::guards::mutation_fingerprint;
use cma_runtime_wire::agent::SkillArchive;
use serde_json::{json, Value};

#[path = "supervisor_ledger_recovery_fixture.rs"]
mod cases;
use cases::Case;

fn mutation(
    fence: u64,
    scope: MutationScope,
    action: &'static str,
    payload: &impl serde::Serialize,
) -> Mutation {
    Mutation {
        scope,
        action,
        rt_op_id: id(fence),
        originating_fence: fence,
        fingerprint: mutation_fingerprint(payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    }
}

async fn reenter(
    supervisor: &Supervisor,
    permit: &MutationPermit,
    started: bool,
    (operation, fault): (Operation, Option<Arc<FaultState>>),
) -> Fenced<Value> {
    assert!(started, "recovery must resume the original Started receipt");
    let result = cases::recover_effect(supervisor, permit, operation).await;
    if let Some(fault) = fault {
        // Fenced reentry can write admission metadata before executing the effect.
        // Inject only once the effect has returned and terminal persistence is next.
        fault.arm(Event::DatabaseWrite);
    }
    result
}

async fn recovery(case: Case, inject: bool, startup: bool) {
    let fixture = RuntimeFixture::new();
    let config = &fixture.config;
    let (supervisor, ledger) = indexed(config, 32_768).await;
    let operation = cases::prepare(case, &supervisor, &ledger).await;
    let mutation = mutation(
        2,
        MutationScope::AgentSlot {
            workspace: WORKSPACE.into(),
            slot: SLOT.into(),
        },
        "recover_slot_effect",
        &operation,
    );
    let permit = ledger
        .admit_mutation(2, mutation.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    close_store(supervisor, ledger).await;

    let vfs = Vfs::new();
    let ledger = Arc::new(
        Ledger::open_fault_vfs(
            config.state_root.join("indexed-test"),
            config.clone(),
            vfs.name(),
        )
        .await
        .unwrap(),
    );
    let mut supervisor = Supervisor::new(config.clone(), SupervisorBoundary::default()).unwrap();
    Arc::get_mut(&mut supervisor).unwrap().mutations =
        Store::new(config.clone(), Some(Arc::clone(&ledger)));
    if startup {
        // Startup must leave this receipt for the original owner's fenced retry.
        Supervisor::finish_startup(Arc::clone(&supervisor))
            .await
            .unwrap();
    }
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::Started
    ));

    let fault = inject.then(|| vfs.state.clone());
    let outcome = if case.status() == Status::Indeterminate {
        // The ledger supports explicit unknown outcomes. Ordinary dispatcher
        // errors use the failed receipt variant.
        let error = reenter(&supervisor, &permit, true, (operation, fault))
            .await
            .unwrap_err();
        assert_eq!(error.code, "worktree_add_indeterminate");
        ledger
            .finish_mutation(
                &permit,
                MutationOutcome::Indeterminate {
                    code: error.code,
                    detail: error.detail,
                },
            )
            .await
            .map(|result| result.unwrap())
    } else {
        supervisor
            .dispatch_mutation(
                2,
                mutation,
                (operation, fault),
                None,
                |supervisor, permit, started, payload| {
                    Box::pin(reenter(supervisor, permit, started, payload))
                },
            )
            .await
            .map(|result| {
                result.unwrap();
            })
    };
    let events = vfs.state.events();
    let record = ledger.begin_mutation(&permit).await.unwrap().unwrap();
    let remaining: i64 = ledger
        .test_retirement_storage(|db| {
            Ok(db
                .query_row(
                    "SELECT COUNT(*) FROM mutation_receipts WHERE state = 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap())
        })
        .await
        .unwrap();
    let reserve = ledger.snapshot().await.unwrap().emergency_remaining_bytes;
    let archive = cases::skill_archive(b"# Following control effect\n");
    let cache_path = config.state_root.join("warm-skills").join(&archive.sha256);
    let follows = if startup {
        None
    } else {
        let cache = self::mutation(3, MutationScope::Sandbox, "cache_recovery_probe", &archive);
        Some(
            supervisor
                .dispatch_mutation(
                    3,
                    cache,
                    archive.clone(),
                    None,
                    |supervisor, _, _, archive: SkillArchive| {
                        Box::pin(async move {
                            crate::skills::cache_archive(&supervisor.config, &archive)?;
                            Ok(Ok(json!({"sha256": archive.sha256})))
                        })
                    },
                )
                .await,
        )
    };
    let published_cache = std::fs::read(&cache_path);
    let effect_preserved = cases::effect_preserved(case, config);
    close_store(supervisor, ledger).await;

    assert!(
        effect_preserved,
        "{case:?}: expected effect state must survive failed receipt persistence"
    );
    if inject {
        assert!(events.contains(&Event::DatabaseWrite));
        assert_eq!(remaining, 1);
        assert!(
            matches!(record, MutationEntry::Started),
            "{case:?}: failed terminal commit must retain Started"
        );
        assert_eq!(reserve, 0);
        let error = outcome.expect_err("recovery must not swallow failed terminal persistence");
        assert_eq!(error.code, "mutation_ledger_storage_hold");
        assert!(!error.retryable);
        if let Some(follows) = follows {
            assert_eq!(follows.unwrap_err().code, "mutation_ledger_storage_hold");
        }
        assert!(
            published_cache.as_ref().unwrap_err().kind() == std::io::ErrorKind::NotFound,
            "following control effect must not publish its cache"
        );
    } else {
        assert_eq!(remaining, 0);
        match (case.status(), record) {
            (Status::Completed, MutationEntry::Settled(MutationOutcome::Completed { .. }))
            | (
                Status::Indeterminate,
                MutationEntry::Settled(MutationOutcome::Indeterminate { .. }),
            ) => outcome.unwrap(),
            (Status::Failed, MutationEntry::Settled(MutationOutcome::Failed { code, detail })) => {
                let error = outcome.unwrap_err();
                assert_eq!(error.code, code);
                assert_eq!(error.detail, detail);
                assert!(!error.retryable);
            }
            (expected, actual) => panic!("{case:?}: expected {expected:?}, got {actual:?}"),
        }
        assert!(reserve > 0);
        if startup {
            assert_eq!(
                published_cache.unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        } else {
            assert_eq!(follows.unwrap().unwrap().unwrap()["sha256"], archive.sha256);
            assert_eq!(published_cache.unwrap(), archive.bytes);
        }
    }
}

#[tokio::test]
async fn indexed_recovery_healthy_controls_record_terminal_results() {
    for case in Case::ALL {
        recovery(case, false, false).await;
    }
}

#[tokio::test]
async fn indexed_close_recovery_propagates_terminal_storage_hold() {
    recovery(Case::Close, true, false).await;
}

#[tokio::test]
async fn indexed_remove_worktree_recovery_propagates_terminal_storage_hold() {
    recovery(Case::Remove, true, false).await;
}

#[tokio::test]
async fn indexed_add_worktree_recovery_propagates_terminal_storage_hold() {
    recovery(Case::Add, true, false).await;
}

#[tokio::test]
async fn indexed_skill_recovery_propagates_terminal_storage_hold() {
    recovery(Case::Skill, true, false).await;
}

#[tokio::test]
async fn indexed_failed_recovery_requires_durable_terminal_result() {
    for case in [Case::AddFailed, Case::SkillFailed] {
        recovery(case, true, false).await;
    }
}

#[tokio::test]
async fn indexed_indeterminate_recovery_requires_durable_terminal_result() {
    recovery(Case::AddIndeterminate, true, false).await;
}

#[tokio::test]
async fn indexed_startup_recovery_propagates_terminal_storage_hold() {
    for case in Case::ALL {
        recovery(case, false, true).await;
        recovery(case, true, true).await;
    }
}
