use std::io::Write;
use std::process::Command;

use super::ring_tests::{admit_started, complete_effect};
use super::tests::{close, Fixture};
use super::*;
use crate::mutation_journal::HistoricalAgentRemoval;
use crate::mutation_journal::Status;
use cma_runtime_wire::agent::AgentSlot;

fn receipt() -> HistoricalAgentRemoval {
    HistoricalAgentRemoval {
        operation_id: close().operation_id,
        request_sha256: close().request_sha256,
        agent_id: AgentSlot::new("agent"),
    }
}
fn child(fixture: &Fixture, stage: &str) -> i32 {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "mutation_ledger::crash_tests::crash_child",
            "--ignored",
            "--nocapture",
        ])
        .env("CMA_LEDGER_TEST_ROOT", fixture.database().parent().unwrap())
        .env("CMA_LEDGER_TEST_STAGE", stage)
        .output()
        .unwrap();
    let code = output.status.code().unwrap();
    assert!(
        code == 86 || code == 87,
        "child failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    code
}

#[test]
#[ignore = "invoked only by the bounded ledger crash parent"]
fn crash_child() {
    let root =
        std::path::PathBuf::from(std::env::var_os("CMA_LEDGER_TEST_ROOT").expect("test root"));
    let stage = std::env::var("CMA_LEDGER_TEST_STAGE").expect("test stage");
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let config=RuntimeConfig::for_test(root.join("home"));
        let result=Ledger::open(root.join("ledger"),config,false,32_768).await;
        if stage=="lock" {
            assert_eq!(result.err().unwrap().code,"mutation_ledger_writer_held");
            std::process::exit(87);
        }
        let ledger=result.unwrap();
        if stage=="hot-journal" {
            ledger.storage.call::<()>(|db| {
                db.pragma_update(None,"cache_size",1).unwrap();
                db.execute_batch("BEGIN IMMEDIATE; UPDATE accounting SET revision=revision+1000; CREATE TABLE uncommitted (bytes BLOB); INSERT INTO uncommitted VALUES (zeroblob(262144));").unwrap();
                // Exit without unwinding transaction, connection or writer lock.
                std::process::exit(86);
            }).await.unwrap();
        }
        let entry=ledger.begin(close()).await.unwrap();
        if stage=="started" {std::process::exit(86);}
        let mut marker=std::fs::OpenOptions::new().write(true).create_new(true).open(root.join("effect")).unwrap();
        marker.write_all(b"one effect").unwrap();
        marker.sync_all().unwrap();
        if stage=="effect" {std::process::exit(86);}
        ledger.finish(entry.record.completed(&receipt()).unwrap()).await.unwrap();
        std::process::exit(86);
    });
}

#[tokio::test]
async fn a_second_process_is_excluded_and_dead_writer_hot_journal_recovers() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    ledger.admit(1, vec![close()]).await.unwrap();
    let before = ledger.snapshot().await.unwrap();
    assert_eq!(child(&fixture, "lock"), 87);
    ledger.close().await.unwrap();
    assert_eq!(child(&fixture, "hot-journal"), 86);
    let journal = fixture.database().join("ledger.sqlite3-journal");
    assert!(journal.metadata().unwrap().len() > 0);
    let ledger = fixture.open(false).await;
    let after = ledger.snapshot().await.unwrap();
    assert_eq!(after, before); // Neither accounting nor uncommitted table survived.
    assert!(!ledger.admitted(close()).await.unwrap());
    ledger.begin(close()).await.unwrap();
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn abrupt_exit_at_started_effect_and_terminal_boundaries_preserves_exact_state() {
    for stage in ["started", "effect", "terminal"] {
        let fixture = Fixture::new();
        let ledger = fixture.open(true).await;
        ledger.admit(1, vec![close()]).await.unwrap();
        ledger.close().await.unwrap();
        assert_eq!(child(&fixture, stage), 86);
        let marker = fixture.database().parent().unwrap().join("effect");
        assert_eq!(marker.exists(), stage != "started");
        let ledger = fixture.open(false).await;
        let entry = ledger.begin(close()).await.unwrap();
        assert!(!entry.new);
        if stage == "terminal" {
            assert_eq!(entry.record.status(), Status::Completed);
            assert_eq!(
                entry.record.receipt::<HistoricalAgentRemoval>().unwrap(),
                receipt()
            );
        } else {
            assert_eq!(entry.record.status(), Status::Started);
            assert_eq!(
                ledger.started_page(0, String::new()).await.unwrap().len(),
                1
            );
        }
        if marker.exists() {
            assert_eq!(std::fs::read(marker).unwrap(), b"one effect");
        }
        ledger.close().await.unwrap();
    }
}

#[tokio::test]
async fn workspace_slot_absence_requires_the_latest_exact_purge_after_reopen() {
    use crate::mutation_ledger::{
        ring_tests::mutation, Descendants, Mutation, MutationLifetime, MutationOutcome,
        MutationScope,
    };
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::{MutationRefusal, PurgeAgentSlotReceipt};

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

async fn purge_child(ledger: &Ledger, slot: &str, fence: u64) {
    use crate::mutation_ledger::{ring_tests::mutation, MutationLifetime};
    use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;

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
        slot: cma_runtime_wire::agent::AgentSlot::new(slot),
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
