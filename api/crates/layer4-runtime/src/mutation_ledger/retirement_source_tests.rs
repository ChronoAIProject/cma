use super::*;
use crate::mutation_ledger::{lifecycle_tests::lifecycle, tests::Fixture};
use sha2::{Digest, Sha256};

#[tokio::test]
async fn workspace_slot_absence_requires_the_latest_exact_purge_after_reopen() {
    use crate::mutation_ledger::{
        ring_tests::mutation, Descendants, Mutation, MutationLifetime, MutationOutcome,
        MutationScope,
    };
    use layer3_adapter::{
        wire::v4::{MutationRefusal, PurgeAgentSlotReceipt},
        AgentSlot,
    };

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let child = |workspace: &str, slot: &str| MutationScope::AgentSlot {
        workspace: workspace.into(),
        slot: slot.into(),
    };
    for (workspace, slot, succeeded) in [
        ("workspace", "purged", true),
        ("workspace", "reopened", true),
        ("workspace", "failed", false),
        ("other-workspace", "foreign", true),
    ] {
        let purge = Mutation {
            lifetime: MutationLifetime::Home,
            ..mutation(child(workspace, slot), 1, "purge_agent_slot")
        };
        let receipt = PurgeAgentSlotReceipt {
            rt_op_id: purge.rt_op_id.clone(),
            slot: AgentSlot::new(slot),
        };
        let permit = ledger.admit_mutation(1, purge).await.unwrap().unwrap();
        ledger.begin_mutation(&permit).await.unwrap().unwrap();
        let outcome = if succeeded {
            MutationOutcome::Completed {
                receipt: serde_json::to_value(receipt).unwrap(),
            }
        } else {
            MutationOutcome::Failed {
                code: "failed".into(),
                detail: "fixture".into(),
            }
        };
        ledger
            .finish_mutation(&permit, outcome)
            .await
            .unwrap()
            .unwrap();
    }
    let successor = mutation(child("workspace", "reopened"), 2, "open_agent_complete");
    ledger.admit_mutation(2, successor).await.unwrap().unwrap();
    let removal = Mutation {
        lifetime: MutationLifetime::Home,
        descendants: Descendants::Invalidate,
        ..mutation(
            MutationScope::Workspace {
                workspace: "workspace".into(),
            },
            3,
            "remove_workspace",
        )
    };
    let initial = ledger
        .admit_mutation(3, removal.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(ledger
        .workspace_slot_absent(&initial, "workspace", "purged")
        .await
        .is_err());
    ledger.begin_mutation(&initial).await.unwrap().unwrap();
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    let permit = ledger.admit_mutation(4, removal).await.unwrap().unwrap();
    assert_eq!(
        ledger
            .workspace_slot_absent(&initial, "workspace", "purged")
            .await
            .unwrap(),
        Err(MutationRefusal::StaleFence { current_fence: 4 })
    );
    let before = ledger.snapshot().await.unwrap();
    assert!(ledger
        .workspace_slot_absent(&permit, "workspace", "purged")
        .await
        .unwrap()
        .unwrap());
    for slot in ["reopened", "failed", "foreign", "missing"] {
        assert!(
            !ledger
                .workspace_slot_absent(&permit, "workspace", slot)
                .await
                .unwrap()
                .unwrap(),
            "{slot}"
        );
    }
    assert!(ledger
        .workspace_slot_absent(&permit, "other-workspace", "foreign")
        .await
        .is_err());
    assert_eq!(ledger.snapshot().await.unwrap(), before);
    ledger.close().await.unwrap();
}

async fn admit_started(ledger: &Ledger, fence: u64, mutation: Mutation) -> MutationPermit {
    let permit = ledger
        .admit_mutation(fence, mutation)
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    permit
}

async fn complete_effect(ledger: &Ledger, permit: &MutationPermit, receipt: serde_json::Value) {
    ledger
        .finish_mutation(permit, MutationOutcome::Completed { receipt })
        .await
        .unwrap()
        .unwrap();
}

async fn purge_child(ledger: &Ledger, slot: &str, fence: u64) {
    use crate::mutation_ledger::{ring_tests::mutation, MutationLifetime};
    let purge = Mutation {
        lifetime: MutationLifetime::Home,
        ..mutation(
            MutationScope::AgentSlot {
                workspace: "workspace".into(),
                slot: slot.into(),
            },
            fence,
            "purge_agent_slot",
        )
    };
    let receipt = PurgeAgentSlotReceipt {
        rt_op_id: purge.rt_op_id.clone(),
        slot: layer3_adapter::AgentSlot::new(slot),
    };
    let permit = admit_started(ledger, fence, purge).await;
    complete_effect(ledger, &permit, serde_json::to_value(receipt).unwrap()).await;
}

fn remove_workspace(fence: u64) -> Mutation {
    use crate::mutation_ledger::{ring_tests::mutation, Descendants, MutationLifetime};
    Mutation {
        lifetime: MutationLifetime::Home,
        descendants: Descendants::Invalidate,
        ..mutation(
            MutationScope::Workspace {
                workspace: "workspace".into(),
            },
            fence,
            "remove_workspace",
        )
    }
}

#[tokio::test]
async fn workspace_slot_absence_checks_unsettled_and_out_of_order_child_effects() {
    use crate::mutation_ledger::ring_tests::mutation;

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for slot in ["resolved", "late", "started", "indeterminate"] {
        let prior = mutation(
            MutationScope::AgentSlot {
                workspace: "workspace".into(),
                slot: slot.into(),
            },
            1,
            "open_agent_complete",
        );
        let permit = admit_started(&ledger, 1, prior.clone()).await;
        match slot {
            "resolved" => {
                complete_effect(&ledger, &permit, serde_json::json!({"effect": "open"})).await
            }
            "indeterminate" => ledger
                .finish_mutation(
                    &permit,
                    MutationOutcome::Indeterminate {
                        code: "interrupted".into(),
                        detail: "fixture".into(),
                    },
                )
                .await
                .unwrap()
                .unwrap(),
            _ => {}
        }
        purge_child(&ledger, slot, 2).await;
        if slot == "late" {
            let takeover = admit_started(&ledger, 3, prior).await;
            complete_effect(&ledger, &takeover, serde_json::json!({"effect": "open"})).await;
        }
    }
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    let permit = admit_started(&ledger, 4, remove_workspace(4)).await;
    for (slot, absent) in [
        ("resolved", true),
        ("late", false),
        ("started", false),
        ("indeterminate", false),
    ] {
        assert_eq!(
            ledger
                .workspace_slot_absent(&permit, "workspace", slot)
                .await
                .unwrap()
                .unwrap(),
            absent,
            "{slot}"
        );
    }
}

#[tokio::test]
async fn workspace_slot_absence_requires_the_removal_that_closed_the_current_barrier() {
    use crate::mutation_ledger::{ring_tests::mutation, Descendants};

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    purge_child(&ledger, "slot", 1).await;
    let earlier = remove_workspace(2);
    let earlier_permit = admit_started(&ledger, 2, earlier.clone()).await;
    assert!(ledger
        .workspace_slot_absent(&earlier_permit, "workspace", "slot")
        .await
        .unwrap()
        .unwrap());

    let reactivate = Mutation {
        descendants: Descendants::ActivateOnSuccess,
        ..mutation(
            MutationScope::Workspace {
                workspace: "workspace".into(),
            },
            3,
            "initialize_workspace",
        )
    };
    let activation = admit_started(&ledger, 3, reactivate).await;
    complete_effect(
        &ledger,
        &activation,
        serde_json::json!({"effect": "initialize"}),
    )
    .await;
    purge_child(&ledger, "slot", 4).await;
    let current = remove_workspace(5);
    admit_started(&ledger, 5, current.clone()).await;
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    assert_eq!(
        ledger.admit_mutation(6, earlier).await.unwrap_err().code,
        "runtime_mutation_parent_superseded"
    );
    let takeover = admit_started(&ledger, 6, current).await;
    assert!(ledger
        .workspace_slot_absent(&takeover, "workspace", "slot")
        .await
        .unwrap()
        .unwrap());
}

#[tokio::test]
async fn bootstrap_and_batch_reexecute_only_with_a_new_boot_and_higher_fence() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};
    use layer3_adapter::wire::v4::MutationRefusal;

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let mut previous = Vec::new();
    for (fence, action) in [(1, "bootstrap"), (2, "restore_and_reopen_batch")] {
        let effect = mutation(MutationScope::Sandbox, fence, action);
        let permit = admit_started(&ledger, fence, effect.clone()).await;
        complete_effect(&ledger, &permit, serde_json::json!({"boot": "previous"})).await;
        previous.push((effect, permit));
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    let mut bootstrap = previous[0].0.clone();
    bootstrap.lifetime = MutationLifetime::Runtime {
        boot_id: "b".repeat(32),
    };
    assert_eq!(
        ledger
            .admit_mutation(2, bootstrap.clone())
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_runtime_changed"
    );
    for (fence, (mut effect, old)) in (3..).zip(previous) {
        effect.lifetime = MutationLifetime::Runtime {
            boot_id: "b".repeat(32),
        };
        let permit = ledger
            .admit_mutation(fence, effect.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            ledger.begin_mutation(&permit).await.unwrap().unwrap(),
            MutationEntry::New
        ));
        assert_eq!(
            ledger.begin_mutation(&old).await.unwrap().unwrap_err(),
            MutationRefusal::StaleFence {
                current_fence: fence
            }
        );
        let receipt = serde_json::json!({"boot": "successor"});
        complete_effect(&ledger, &permit, receipt.clone()).await;
        let replay = ledger.admit_mutation(fence, effect).await.unwrap().unwrap();
        assert!(matches!(
            ledger.begin_mutation(&replay).await.unwrap().unwrap(),
            MutationEntry::Settled(MutationOutcome::Completed { receipt: observed }) if observed == receipt
        ));
    }
}

#[tokio::test]
async fn workspace_activation_takeover_cannot_reopen_a_later_removals_barrier() {
    use crate::mutation_ledger::{ring_tests::mutation, Descendants};

    let activate = |fence| Mutation {
        descendants: Descendants::ActivateOnSuccess,
        ..mutation(
            MutationScope::Workspace {
                workspace: "workspace".into(),
            },
            fence,
            "initialize_workspace",
        )
    };
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let old = activate(1);
    let older = admit_started(&ledger, 1, old.clone()).await;
    let removal = remove_workspace(1);
    admit_started(&ledger, 1, removal.clone()).await;
    assert_eq!(
        ledger
            .publish_mutation::<()>(&older, || panic!("superseded initializer published"))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_parent_superseded"
    );
    assert_eq!(
        ledger
            .finish_mutation(
                &older,
                MutationOutcome::Completed {
                    receipt: serde_json::json!({})
                },
            )
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_parent_superseded"
    );
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    assert_eq!(
        ledger.admit_mutation(3, old).await.unwrap_err().code,
        "runtime_mutation_parent_superseded"
    );
    let current = admit_started(&ledger, 3, removal.clone()).await;
    complete_effect(&ledger, &current, serde_json::json!({})).await;
    let latest = admit_started(&ledger, 4, activate(4)).await;
    complete_effect(&ledger, &latest, serde_json::json!({})).await;
    assert_eq!(
        ledger.admit_mutation(5, removal).await.unwrap_err().code,
        "runtime_mutation_parent_superseded"
    );

    purge_child(&ledger, "child", 6).await;
    let next_removal = admit_started(&ledger, 7, remove_workspace(7)).await;
    assert!(ledger
        .workspace_slot_absent(&next_removal, "workspace", "child")
        .await
        .unwrap()
        .unwrap());
}

#[tokio::test]
async fn receiver_reexecution_preserves_unresolved_states_and_checks_reserve() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};

    for action in ["bootstrap", "restore_and_reopen_batch"] {
        let fixture = Fixture::new();
        let ledger = fixture.open(true).await;
        let mut effects = Vec::new();
        for state in 0..=4u64 {
            let fence = state + 1;
            let effect = mutation(MutationScope::Sandbox, fence, action);
            let permit = ledger
                .admit_mutation(fence, effect.clone())
                .await
                .unwrap()
                .unwrap();
            if state > 0 {
                ledger.begin_mutation(&permit).await.unwrap().unwrap();
            }
            let terminal = match state {
                2 => Some(MutationOutcome::Completed {
                    receipt: serde_json::json!({"previous": true}),
                }),
                3 => Some(MutationOutcome::Failed {
                    code: "failed".into(),
                    detail: "fixture".into(),
                }),
                4 => Some(MutationOutcome::Indeterminate {
                    code: "uncertain".into(),
                    detail: "fixture".into(),
                }),
                _ => None,
            };
            if let Some(terminal) = terminal {
                ledger
                    .finish_mutation(&permit, terminal)
                    .await
                    .unwrap()
                    .unwrap();
            }
            effects.push(effect);
        }
        ledger.close().await.unwrap();

        let ledger = fixture.open(false).await;
        let reserve = fixture.database().join("emergency.reserve");
        let reserved_bytes = std::fs::read(&reserve).unwrap();
        std::fs::write(&reserve, []).unwrap();
        let before = ledger.snapshot().await.unwrap();
        for (state, effect) in effects.iter().enumerate() {
            let mut rebind = effect.clone();
            rebind.lifetime = MutationLifetime::Runtime {
                boot_id: "b".repeat(32),
            };
            let error = ledger.admit_mutation(6, rebind).await.unwrap_err();
            if state == 4 {
                assert_eq!(error.code, "runtime_mutation_outcome_unknown", "{action}");
            } else {
                assert_eq!(
                    error.code, "mutation_ledger_storage_hold",
                    "{action}, state {state}"
                );
            }
        }
        assert_eq!(ledger.snapshot().await.unwrap(), before);
        std::fs::write(&reserve, reserved_bytes).unwrap();

        for (state, effect) in effects.into_iter().enumerate() {
            let mut rebind = effect.clone();
            rebind.lifetime = MutationLifetime::Runtime {
                boot_id: "b".repeat(32),
            };
            let fence = state as u64 + 6;
            if state == 4 {
                assert_eq!(
                    ledger.admit_mutation(fence, rebind).await.unwrap_err().code,
                    "runtime_mutation_outcome_unknown"
                );
                let original = ledger.admit_mutation(fence, effect).await.unwrap().unwrap();
                assert!(
                    matches!(ledger.begin_mutation(&original).await.unwrap().unwrap(),
                    MutationEntry::Settled(MutationOutcome::Indeterminate { code, .. })
                        if code == "uncertain")
                );
            } else {
                let accepted = ledger.admit_mutation(fence, rebind).await.unwrap().unwrap();
                let entry = ledger.begin_mutation(&accepted).await.unwrap().unwrap();
                assert!(
                    if state == 1 {
                        matches!(entry, MutationEntry::Started)
                    } else {
                        matches!(entry, MutationEntry::New)
                    },
                    "{action}, state {state}"
                );
                complete_effect(&ledger, &accepted, serde_json::json!({"successor": true})).await;
            }
        }
        ledger.close().await.unwrap();
    }
}

#[tokio::test]
async fn receiver_reexecution_keeps_256_distinct_terminal_receipts_across_rank_gaps() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = MutationScope::Sandbox;
    let oldest = mutation(scope.clone(), 1, "bootstrap");
    let latest = mutation(scope.clone(), 256, "bootstrap");
    for fence in 1..=256 {
        let permit =
            admit_started(&ledger, fence, mutation(scope.clone(), fence, "bootstrap")).await;
        let result = if fence % 2 == 1 {
            MutationOutcome::Failed {
                code: "failed".into(),
                detail: "fixture".into(),
            }
        } else {
            MutationOutcome::Completed {
                receipt: serde_json::json!({"fence": fence}),
            }
        };
        ledger
            .finish_mutation(&permit, result)
            .await
            .unwrap()
            .unwrap();
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    for fence in 257..=260u64 {
        let successor = Mutation {
            lifetime: MutationLifetime::Runtime {
                boot_id: format!("{fence:032x}"),
            },
            ..latest.clone()
        };
        let permit = admit_started(&ledger, fence, successor).await;
        complete_effect(&ledger, &permit, serde_json::json!({"fence": fence})).await;
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    let oldest = ledger.admit_mutation(260, oldest).await.unwrap().unwrap();
    assert!(matches!(
        ledger.begin_mutation(&oldest).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Failed { .. })
    ));
    let count: i64 = ledger
        .storage
        .call(|db| {
            db.query_row(
                "SELECT count(*) FROM mutation_receipts WHERE terminal_rank IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .map_err(|_| invalid())
        })
        .await
        .unwrap();
    assert_eq!(count, 256);
}

async fn capture(ledger: &Ledger) -> (Context, Vec<SourceRow>) {
    let mut context = None;
    let mut cursor = None;
    let mut rows = Vec::new();
    loop {
        let page = ledger.retirement_inventory(cursor).await.unwrap();
        context.get_or_insert(page.context);
        rows.extend(page.rows);
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    (context.unwrap(), rows)
}

async fn live(ledger: &Ledger, fixture: &Fixture) {
    for (i, (operation, receipt)) in lifecycle(&fixture.config, "source-check")
        .into_iter()
        .take(3)
        .enumerate()
    {
        ledger
            .admit(i as u64 + 1, vec![operation.clone()])
            .await
            .unwrap();
        let record = ledger.begin(operation).await.unwrap().record;
        ledger
            .finish(record.completed(&receipt).unwrap())
            .await
            .unwrap();
    }
}

fn digest(rows: &[SourceRow]) -> Vec<u8> {
    let mut digest = Sha256::new();
    for row in rows {
        row.hash_into(&mut digest);
    }
    digest.finalize().to_vec()
}

#[tokio::test]
async fn retirement_source_comparison_preserves_all_five_tables_and_exact_bytes() {
    let fixture = Fixture::new();
    let ledger = fixture.open_historical(true).await;
    live(&ledger, &fixture).await;
    ledger.storage.call(|db| {
        db.execute("UPDATE operations SET identity=CAST(CAST(identity AS TEXT)||' ' AS BLOB),record=CAST(CAST(record AS TEXT)||' ' AS BLOB)", []).unwrap();
        Ok(())
    }).await.unwrap();
    let (context, rows) = capture(&ledger).await;
    let kinds = rows
        .iter()
        .map(|r| r.ordering().0)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(kinds, [3, 4, 5, 6, 7].into());
    let before = ledger.snapshot().await.unwrap();
    let hash = digest(&rows);
    ledger
        .verify_retirement_sources(context.clone(), rows)
        .await
        .unwrap();
    assert_eq!(ledger.snapshot().await.unwrap(), before);
    let (after, rows) = capture(&ledger).await;
    assert!(after == context);
    assert_eq!(digest(&rows), hash);
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn retirement_source_comparison_refuses_raw_column_drift_without_revision_change() {
    for sql in [
        "UPDATE operations SET identity=CAST(CAST(identity AS TEXT)||' ' AS BLOB)",
        "UPDATE operations SET record=CAST(CAST(record AS TEXT)||' ' AS BLOB)",
        "UPDATE operations SET normal=1-normal",
        "UPDATE operations SET status=0,record=NULL",
        "UPDATE authority SET present=CAST(CAST(present AS TEXT)||' ' AS BLOB)",
        "UPDATE authority SET high_water=x'0000000000000009'",
        "UPDATE cleanup_budget SET available=1-available",
        "UPDATE scope_budget SET pending=pending+1",
        "UPDATE logical_processes SET cwd=cwd||'x'",
    ] {
        let fixture = Fixture::new();
        let ledger = fixture.open_historical(true).await;
        live(&ledger, &fixture).await;
        let (context, rows) = capture(&ledger).await;
        let config = fixture.config.clone();
        let expected = context.clone();
        let context = ledger
            .storage
            .call(move |db| {
                assert!(db.execute(sql, []).unwrap() > 0);
                // Page geometry may change when a raw record shrinks. Keep the
                // post-edit geometry so exact column checks must detect drift
                // even though identity, revision and counters did not change.
                let current = Context::read(db, &config)?;
                assert_eq!(current.store, expected.store);
                assert_eq!(current.generation, expected.generation);
                assert_eq!(current.accounting, expected.accounting);
                Ok(current)
            })
            .await
            .unwrap();
        assert!(
            ledger
                .verify_retirement_sources(context, rows)
                .await
                .is_err(),
            "{sql}"
        );
        ledger.close().await.unwrap();
    }
}

#[tokio::test]
async fn retirement_source_comparison_refuses_missing_rows_and_changed_context() {
    for sql in [
        "DELETE FROM operations",
        "DELETE FROM authority",
        "DELETE FROM cleanup_budget",
        "DELETE FROM scope_budget",
        "DELETE FROM logical_processes",
        "UPDATE accounting SET revision=revision+1",
        "UPDATE metadata SET store_id=randomblob(16)",
    ] {
        let fixture = Fixture::new();
        let ledger = fixture.open_historical(true).await;
        live(&ledger, &fixture).await;
        let (context, rows) = capture(&ledger).await;
        ledger
            .storage
            .call(move |db| {
                assert!(db.execute(sql, []).unwrap() > 0);
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            ledger
                .verify_retirement_sources(context, rows)
                .await
                .is_err(),
            "{sql}"
        );
        ledger.close().await.unwrap();
    }
}

#[tokio::test]
async fn retirement_source_comparison_refuses_empty_duplicate_unordered_and_oversized_pages() {
    let fixture = Fixture::new();
    let ledger = fixture.open_historical(true).await;
    live(&ledger, &fixture).await;
    let (context, rows) = capture(&ledger).await;
    let mut reversed = rows.clone();
    reversed.reverse();
    let mut oversized = rows.clone();
    for row in &mut oversized {
        if let SourceRow::Operation {
            record: Some(bytes),
            ..
        } = row
        {
            bytes.resize(BYTES, b' ');
        }
    }
    for invalid in [
        Vec::new(),
        vec![rows[0].clone(); 2],
        vec![rows[0].clone(); ROWS + 1],
        reversed,
        oversized,
    ] {
        assert!(ledger
            .verify_retirement_sources(context.clone(), invalid)
            .await
            .is_err());
    }
    ledger
        .verify_retirement_sources(context, rows)
        .await
        .unwrap();
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn retirement_source_comparison_rechecks_after_an_unrelated_admitted_effect() {
    let fixture = Fixture::new();
    let ledger = fixture.open_historical(true).await;
    live(&ledger, &fixture).await;
    let (context, rows) = capture(&ledger).await;
    ledger
        .verify_retirement_sources(context.clone(), rows.clone())
        .await
        .unwrap();
    let operation = lifecycle(&fixture.config, "different").remove(0).0;
    ledger.admit(1, vec![operation]).await.unwrap();
    assert!(ledger
        .verify_retirement_sources(context, rows)
        .await
        .is_err());
    let (context, rows) = capture(&ledger).await;
    ledger
        .verify_retirement_sources(context, rows)
        .await
        .unwrap();
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn retirement_source_query_failure_preserves_database_and_emergency_reserve() {
    for table in ["metadata", "operations"] {
        let fixture = Fixture::new();
        let ledger = fixture.open_historical(true).await;
        live(&ledger, &fixture).await;
        let (context, rows) = capture(&ledger).await;
        ledger
            .storage
            .call(move |db| {
                // Shadow the source on this connection, causing a real query
                // error without changing the durable schema or page geometry.
                db.execute_batch(&format!("CREATE TEMP TABLE {table} (unavailable INTEGER)"))
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        let database = fixture.database().join("ledger.sqlite3");
        let reserve = fixture.database().join("emergency.reserve");
        let before = std::fs::read(&database).unwrap();
        let reserve_before = std::fs::read(&reserve).unwrap();
        assert_eq!(
            ledger
                .verify_retirement_sources(context, rows.clone())
                .await
                .unwrap_err()
                .code,
            "mutation_ledger_invalid"
        );
        assert_eq!(std::fs::read(&database).unwrap(), before);
        assert_eq!(std::fs::read(&reserve).unwrap(), reserve_before);
        crate::ledger_storage::reserve::require(&fixture.database()).unwrap();
        ledger
            .storage
            .call(move |db| {
                db.execute_batch(&format!("DROP TABLE temp.{table}"))
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        let (context, after) = capture(&ledger).await;
        assert_eq!(digest(&after), digest(&rows));
        ledger
            .verify_retirement_sources(context, after)
            .await
            .unwrap();
        ledger.close().await.unwrap();
        fixture.open_historical(false).await.close().await.unwrap();
    }
}

#[tokio::test]
async fn bounded_retirement_evidence_binds_archive_bytes_after_receipt_eviction() {
    use crate::mutation_ledger::{
        ring_tests::mutation, MutationLifetime, MutationOutcome, MutationScope,
    };
    use layer3_adapter::{wire::v4::PurgeAgentSlotReceipt, AgentSlot};

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    // The ring and filesystem remain real. Separate fault tests exercise the
    // connection's production synchronization policy.
    ledger
        .storage
        .call(|db| {
            db.pragma_update(None, "synchronous", "OFF").unwrap();
            Ok(())
        })
        .await
        .unwrap();
    let scope = MutationScope::AgentSlot {
        workspace: "workspace".into(),
        slot: "sample".into(),
    };
    let request = |fence| crate::mutation_ledger::Mutation {
        lifetime: MutationLifetime::Home,
        ..mutation(scope.clone(), fence, "purge_agent_slot")
    };
    let complete = |n| PurgeAgentSlotReceipt {
        rt_op_id: request(n).rt_op_id,
        slot: AgentSlot::new("sample"),
    };
    let store = ledger.store_id().await.unwrap();
    let original = request(1);
    assert!(ledger
        .read_bounded_retirement_evidence(store.clone(), original.clone())
        .await
        .is_err());
    let mut archived = None;
    for n in 1..=257 {
        let permit = ledger.admit_mutation(n, request(n)).await.unwrap().unwrap();
        ledger.begin_mutation(&permit).await.unwrap().unwrap();
        ledger
            .finish_mutation(
                &permit,
                MutationOutcome::Completed {
                    receipt: serde_json::to_value(complete(n)).unwrap(),
                },
            )
            .await
            .unwrap()
            .unwrap();
        if n == 1 {
            let before = ledger.snapshot().await.unwrap();
            let proof = ledger
                .read_bounded_retirement_evidence(store.clone(), original.clone())
                .await
                .unwrap();
            assert_eq!(proof.receipt(), &complete(1));
            assert_eq!(
                proof.active_revision(),
                u64::try_from(before.revision).unwrap()
            );
            assert_eq!(ledger.snapshot().await.unwrap(), before);
            archived = Some((proof.active_revision(), proof.encode().unwrap()));
        }
    }
    assert!(ledger
        .read_bounded_retirement_evidence(store.clone(), original.clone())
        .await
        .is_err());
    let (revision, bytes) = archived.unwrap();
    assert!(u64::try_from(ledger.snapshot().await.unwrap().revision).unwrap() > revision);
    ledger.close().await.unwrap();

    let fingerprint = format!("{:x}", Sha256::digest(&bytes));
    let proof = BoundedRetirementEvidence::decode_verified(&bytes, &fingerprint, &store, &original)
        .unwrap();
    assert_eq!(proof.receipt(), &complete(1));
    assert_eq!(proof.active_revision(), revision);
    assert!(BoundedRetirementEvidence::decode_verified(
        &bytes,
        &fingerprint,
        "wrong-store",
        &original
    )
    .is_err());
    assert!(
        BoundedRetirementEvidence::decode_verified(&bytes, &fingerprint, &store, &request(2))
            .is_err()
    );
    let mut changed = bytes;
    changed.push(b' ');
    assert!(
        BoundedRetirementEvidence::decode_verified(&changed, &fingerprint, &store, &original)
            .is_err()
    );
}
