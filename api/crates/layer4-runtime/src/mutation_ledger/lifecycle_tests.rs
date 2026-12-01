use super::tests::Fixture;
use super::*;
use layer3_adapter::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentLaunch, AgentSlot, WorktreeRef,
    WorktreeRequest,
};
use serde_json::{json, Value};

pub(crate) fn lifecycle(config: &RuntimeConfig, name: &str) -> Vec<(Operation, Value)> {
    let agent = AgentSlot::new(name);
    let cwd = crate::worktree::expected_path(&config.home, "workspace", name)
        .to_string_lossy()
        .into_owned();
    let home = config.agent_home(name).to_string_lossy().into_owned();
    let add = Operation::add_worktree(&WorktreeRequest::new(
        format!("worktree:workspace:{name}:add:v1"),
        "workspace",
        name,
        "a".repeat(40),
    ));
    let create = Operation::create_agent_home(&AgentHomePlan {
        operation_id: format!("agent:{name}:home:create:v1"),
        request_sha256: "a".repeat(64),
        agent_id: agent.clone(),
        files: Vec::new(),
        symlinks: Vec::new(),
        skills: Vec::new(),
    });
    let open = Operation::open_agent(&AgentLaunch {
        operation_id: format!("agent:{name}:open:v1"),
        request_sha256: "b".repeat(64),
        agent_id: agent.clone(),
        cwd: cwd.clone(),
        home: home.clone(),
        program: "synthetic".into(),
        args: Vec::new(),
        env: Default::default(),
    });
    let close = Operation::close_agent(&AgentCloseRequest::new(
        format!("agent:{name}:close:v1"),
        agent.clone(),
    ));
    let remove_home = Operation::remove_agent_home(&AgentHomeRemoveRequest::new(
        format!("agent:{name}:home:remove:v1"),
        agent,
    ));
    let remove = Operation::remove_worktree(&WorktreeRef::new(
        format!("worktree:workspace:{name}:remove:v1"),
        "workspace",
        name,
    ));
    [add, create, open, close, remove_home, remove]
        .into_iter()
        .enumerate()
        .map(|(i, op)| {
            let mut value =
                json!({"operation_id":op.operation_id,"request_sha256":op.request_sha256});
            if i == 0 || i == 5 {
                value["workspace"] = json!("workspace");
                value["name"] = json!(name);
                if i == 0 {
                    value["path"] = json!(cwd);
                    value["branch"] = json!(format!("cma/{name}"));
                    value["base_commit"] = json!("a".repeat(40));
                }
            } else {
                value["agent_id"] = json!(name);
                if i == 1 {
                    value["path"] = json!(home);
                }
                if i == 2 {
                    value["cwd"] = json!(cwd);
                    value["home"] = json!(home);
                }
            }
            (op, value)
        })
        .collect()
}

#[tokio::test]
async fn thousand_complete_agent_lifecycles_preserve_receipts_and_tombstones() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for i in 0..1000 {
        let name = format!("agent-{i}");
        let cycle = lifecycle(&fixture.config, &name);
        // Both preparation admissions precede either effect.
        ledger
            .admit(1, vec![cycle[0].0.clone(), cycle[1].0.clone()])
            .await
            .unwrap();
        for (index, (operation, receipt)) in cycle.iter().enumerate() {
            if index >= 2 {
                ledger
                    .admit(index as u64, vec![operation.clone()])
                    .await
                    .unwrap();
            }
            let started = ledger.begin(operation.clone()).await.unwrap();
            assert!(started.new);
            ledger
                .finish(started.record.completed(receipt).unwrap())
                .await
                .unwrap();
            if index == 2 {
                assert!(ledger.active(ProcessFilter::Any).await.unwrap());
                assert!(ledger
                    .active(ProcessFilter::Agent(name.clone()))
                    .await
                    .unwrap());
                let cwd = crate::worktree::expected_path(&fixture.config.home, "workspace", &name)
                    .to_string_lossy()
                    .into_owned();
                assert!(ledger.active(ProcessFilter::Worktree(cwd)).await.unwrap());
                assert!(ledger
                    .active(ProcessFilter::Workspace(
                        fixture
                            .config
                            .home
                            .join("workspace")
                            .to_string_lossy()
                            .into()
                    ))
                    .await
                    .unwrap());
                assert!(!ledger
                    .active(ProcessFilter::Workspace(
                        fixture.config.home.join("work").to_string_lossy().into()
                    ))
                    .await
                    .unwrap());
            }
        }
        assert!(!ledger.active(ProcessFilter::Any).await.unwrap());
    }
    let snapshot = ledger.snapshot().await.unwrap();
    assert_eq!(
        (
            snapshot.operations,
            snapshot.terminal,
            snapshot.pending,
            snapshot.processes,
            snapshot.reserved_bytes
        ),
        (6000, 6000, 0, 0, 0)
    );
    assert!(ledger
        .started_page(0, String::new())
        .await
        .unwrap()
        .is_empty());
    let first = lifecycle(&fixture.config, "agent-0");
    for (op, expected) in first.iter().skip(3) {
        ledger.admit(u64::MAX, vec![op.clone()]).await.unwrap();
        let replay = ledger.begin(op.clone()).await.unwrap();
        assert!(!replay.new);
        assert_eq!(replay.record.receipt::<Value>().unwrap(), *expected);
    }
    for (op, _) in first.iter().take(3) {
        assert_eq!(
            ledger
                .admit(u64::MAX, vec![op.clone()])
                .await
                .unwrap_err()
                .code,
            "mutation_authority_retired"
        );
    }
    assert!(ledger
        .active(ProcessFilter::Agent("a".repeat(65537)))
        .await
        .is_err());
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_home_replay_survives_replacement_but_runtime_receipt_does_not() {
    use super::{MutationEntry, MutationLifetime, MutationOutcome, MutationScope};

    let fixture = super::tests::Fixture::new();
    let workspace = MutationScope::Workspace {
        workspace: "workspace".into(),
    };
    let ledger = super::Ledger::open(fixture.database(), fixture.config.clone(), true, 32_768)
        .await
        .unwrap();
    let mut home = super::ring_tests::mutation(workspace.clone(), 1, "home");
    home.lifetime = MutationLifetime::Home;
    let runtime = super::ring_tests::mutation(workspace, 2, "runtime");
    let receipt = serde_json::json!({"verified":true});
    for request in [home.clone(), runtime.clone()] {
        let permit = ledger.admit_mutation(2, request).await.unwrap().unwrap();
        ledger.begin_mutation(&permit).await.unwrap().unwrap();
        ledger
            .finish_mutation(
                &permit,
                MutationOutcome::Completed {
                    receipt: receipt.clone(),
                },
            )
            .await
            .unwrap()
            .unwrap();
    }
    ledger.close().await.unwrap();

    let mut config = fixture.config.clone();
    let mut next_boot = runtime.clone();
    next_boot.lifetime = MutationLifetime::Runtime {
        boot_id: "b".repeat(32),
    };
    let ledger = super::Ledger::open(fixture.database(), config.clone(), false, 32_768)
        .await
        .unwrap();
    assert_eq!(
        ledger.admit_mutation(3, next_boot).await.unwrap_err().code,
        "runtime_mutation_runtime_changed"
    );
    let retained = ledger
        .admit_mutation(3, home.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&retained).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Completed { receipt: actual }) if actual == receipt
    ));
    ledger.close().await.unwrap();
    config.generation += 1;
    let ledger = super::Ledger::open(fixture.database(), config, false, 32_768)
        .await
        .unwrap();
    let retained = ledger.admit_mutation(3, home).await.unwrap().unwrap();
    assert!(matches!(
        ledger.begin_mutation(&retained).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Completed { receipt: actual }) if actual == receipt
    ));
    assert_eq!(
        ledger.admit_mutation(3, runtime).await.unwrap_err().code,
        "runtime_mutation_runtime_changed"
    );
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_converted_workspace_removal_holds_unresolved_legacy_children() {
    let source = Fixture::new();
    let ledger = source.open_historical(true).await;
    let store = ledger.store_id().await.unwrap();
    let opening = lifecycle(&source.config, "agent").swap_remove(2).0;
    ledger.admit(7, vec![opening.clone()]).await.unwrap();
    let started = ledger.begin(opening.clone()).await.unwrap().record;
    ledger.close().await.unwrap();
    let stage = source.copy_closed_database();
    let config = source.config.clone();
    Ledger::upgrade_staged_indexed_copy(stage.database(), config.clone(), 32_768, store)
        .await
        .unwrap();
    let ledger = Ledger::open(stage.database(), config, false, 32_768)
        .await
        .unwrap();

    let removal = |id: &str, physical: Option<&str>| Mutation {
        historical_workspace: physical.map(str::to_owned),
        descendants: Descendants::Invalidate,
        lifetime: MutationLifetime::Home,
        ..ring_tests::mutation(
            MutationScope::Workspace {
                workspace: id.into(),
            },
            8,
            "remove_workspace",
        )
    };
    for physical in [Some("workspace"), None] {
        assert_eq!(
            ledger
                .admit_mutation(8, removal("workspace-id", physical))
                .await
                .unwrap_err()
                .code,
            "runtime_mutation_historical_hold"
        );
    }
    let other = ledger
        .admit_mutation(8, removal("other-id", Some("other")))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&other).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    ledger
        .publish_mutation(&other, || Ok(()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ledger.test_record(opening).await.unwrap(), started);
    ledger
        .storage
        .call(|db| {
            let count: i64 = db
                .query_row("SELECT count(*) FROM mutation_receipts", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 1);
            Ok(())
        })
        .await
        .unwrap();
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_converted_worktree_binds_fence_and_tombstone_without_agent_home() {
    let source = Fixture::new();
    let ledger = source.open_historical(true).await;
    let store = ledger.store_id().await.unwrap();
    for (name, index, fence) in [("live", 0, 12), ("removed", 0, 17), ("removed", 5, 21)] {
        let (operation, receipt) = lifecycle(&source.config, name).swap_remove(index);
        ledger.admit(fence, vec![operation.clone()]).await.unwrap();
        let started = ledger.begin(operation).await.unwrap().record;
        ledger
            .finish(started.completed(&receipt).unwrap())
            .await
            .unwrap();
    }
    ledger.close().await.unwrap();
    let stage = source.copy_closed_database();
    let config = source.config.clone();
    Ledger::upgrade_staged_indexed_copy(stage.database(), config.clone(), 32_768, store)
        .await
        .unwrap();
    let ledger = Ledger::open(stage.database(), config, false, 32_768)
        .await
        .unwrap();

    let request = |slot: &str, tree: Option<&str>| Mutation {
        historical_workspace: Some("workspace".into()),
        historical_worktree: tree.map(str::to_owned),
        ..ring_tests::mutation(
            MutationScope::AgentSlot {
                workspace: "workspace-id".into(),
                slot: slot.into(),
            },
            1,
            "prepare_agent_resources",
        )
    };
    for (name, offered, current) in [("live", 11, 12), ("removed", 20, 21)] {
        assert_eq!(
            ledger
                .check_mutation_fence(offered, &request(name, Some(name)))
                .await
                .unwrap(),
            Err(layer3_adapter::wire::v4::MutationRefusal::StaleFence {
                current_fence: current
            })
        );
        assert_eq!(
            ledger
                .admit_mutation(offered, request(name, Some(name)))
                .await
                .unwrap()
                .unwrap_err(),
            layer3_adapter::wire::v4::MutationRefusal::StaleFence {
                current_fence: current
            }
        );
    }
    ledger
        .check_mutation_fence(22, &request("removed", Some("removed")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        ledger
            .admit_mutation(22, request("removed", Some("removed")))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_historical_hold"
    );
    assert_eq!(
        ledger
            .admit_mutation(22, request("unknown", None))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_historical_hold"
    );
    ledger
        .storage
        .call(|db| {
            let count: i64 = db
                .query_row("SELECT count(*) FROM mutation_receipts", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0);
            Ok(())
        })
        .await
        .unwrap();
    let live = ledger
        .admit_mutation(12, request("live", Some("live")))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&live).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn historical_sample_opener_is_create_only() {
    let fixture = Fixture::new();
    let (ledger, reopen) = Ledger::create_historical_sample_with_reopen(
        fixture.database(),
        fixture.config.clone(),
        32_768,
    )
    .await
    .unwrap();
    let store = ledger.store_id().await.unwrap();
    let (operation, receipt) = lifecycle(&fixture.config, "sample").swap_remove(5);
    ledger.admit(1, vec![operation.clone()]).await.unwrap();
    let started = ledger.begin(operation.clone()).await.unwrap().record;
    ledger
        .finish(started.completed(&receipt).unwrap())
        .await
        .unwrap();
    assert!(!ledger
        .retirement_inventory(None)
        .await
        .unwrap()
        .rows
        .is_empty());
    let busy = Ledger::reopen_historical_sample(&reopen)
        .await
        .err()
        .unwrap();
    assert_eq!(busy.code, "mutation_ledger_writer_held");
    ledger.close().await.unwrap();

    let database = fixture.database().join("ledger.sqlite3");
    let before = std::fs::read(&database).unwrap();
    assert!(
        Ledger::create_historical_sample(fixture.database(), fixture.config.clone(), 32_768)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&database).unwrap(), before);
    let retained = Ledger::reopen_historical_sample(&reopen).await.unwrap();
    assert_eq!(retained.store_id().await.unwrap(), store);
    assert!(retained.completed(operation).await.unwrap());
    retained.close().await.unwrap();
    assert_eq!(std::fs::read(database).unwrap(), before);
}

#[tokio::test]
async fn historical_sample_reopen_refuses_replaced_database_and_generation() {
    let fixture = Fixture::new();
    let (ledger, reopen) = Ledger::create_historical_sample_with_reopen(
        fixture.database(),
        fixture.config.clone(),
        32_768,
    )
    .await
    .unwrap();
    ledger.close().await.unwrap();

    let database = fixture.database().join("ledger.sqlite3");
    let original = fixture.database().join("parked.sqlite3");
    std::fs::rename(&database, &original).unwrap();
    std::fs::copy(&original, &database).unwrap();
    let unchanged = std::fs::read(&database).unwrap();
    let refused = Ledger::reopen_historical_sample(&reopen)
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, "mutation_ledger_invalid");
    assert_eq!(std::fs::read(&database).unwrap(), unchanged);
    std::fs::rename(&original, &database).unwrap();

    let mut higher = fixture.config.clone();
    higher.generation += 1;
    Ledger::open_historical_fixture(fixture.database(), higher.clone(), false, 32_768)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let refused = Ledger::reopen_historical_sample(&reopen)
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, "mutation_ledger_invalid");
    Ledger::open_historical_fixture(fixture.database(), higher, false, 32_768)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
}
