//! Exact pending-set recovery, including all proof and fallback checkouts.
use super::*;
use layer2_core::sandbox::PendingAgentApprovals;

mod fixture;
mod refusals;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_suffix_preserves_exact_requests_and_bounds_total_reads() {
    for history in [1_000, 10_000] {
        let f = Fixture::new(history)
            .await
            .prepare()
            .await
            .approvals(false, false)
            .await;
        telemetry::isolated_test(async {
            let before = f.reset_commands();
            let baseline = f.original_approvals().await;
            let baseline_checkouts = f.checkouts.load(Ordering::SeqCst) - before;
            let baseline_rows = telemetry::snapshot(AGENT_LOG)[2];
            let before = f.reset_commands();
            let bounded = f.store.pending_agent_approvals(&f.id).await.unwrap();
            let checkouts = f.checkouts.load(Ordering::SeqCst) - before;
            let rows = telemetry::snapshot(AGENT_LOG)[2] - baseline_rows;
            assert_eq!(bounded, baseline);
            assert_eq!(bounded.iter().map(|e| e.seq).collect::<Vec<_>>(),
                vec![history - 3, history, history - 1]);
            assert_eq!(checkouts, 4, "envelope, tail, extra-tail and bounded suffix");
            assert_eq!(rows, 201);
            assert!(checkouts < baseline_checkouts);
            f.assert_snapshot_reads();
            eprintln!("approval_suffix history={history} original_checkouts={baseline_checkouts} bounded_checkouts={checkouts} original_rows={baseline_rows} bounded_rows={rows}");
        }).await;
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_suffix_fallbacks_preserve_pending_requests() {
    for mode in [
        "long",
        "bytes",
        "switch_off",
        "cohort_off",
        "missing",
        "stale",
        "unsupported",
    ] {
        let mut f = Fixture::new(1_000)
            .await
            .prepare()
            .await
            .approvals(mode == "long", mode == "bytes")
            .await;
        let expected = f.original_approvals().await;
        match mode {
            "switch_off" => f.store = f.store.with_bounded_approval_reads(false),
            "cohort_off" => f.store.bounded_admission_agents.clear(),
            "missing" => {
                f.change_proof(doc! { "$unset": { INTEGRITY_FIELD: "" }})
                    .await
            }
            "stale" => {
                f.change_proof(doc! { "$inc": { "revision": 1_i64, "record.revision": 1_i64 }})
                    .await
            }
            "unsupported" => {
                f.change_proof(doc! { "$set": { "agent_log_integrity_v1.format": 2_i64 }})
                    .await
            }
            _ => {}
        }
        let before = f.reset_commands();
        assert_eq!(
            f.store.pending_agent_approvals(&f.id).await.unwrap(),
            expected,
            "{mode}"
        );
        f.assert_snapshot_reads();
        eprintln!(
            "approval_fallback mode={mode} checkouts={}",
            f.checkouts.load(Ordering::SeqCst) - before
        );
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_suffix_stays_in_the_captured_snapshot_after_resolution() {
    use cma_kit_mongo::session::start_snapshot_transaction;

    let f = Fixture::new(1_000)
        .await
        .prepare()
        .await
        .approvals(false, false)
        .await;
    let expected = f.store.pending_agent_approvals(&f.id).await.unwrap();
    let mut snapshot = f.client.start_session().snapshot(true).await.unwrap();
    f.store
        .agents
        .find_one(doc! { "_id": f.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .unwrap();
    let mut session = f.client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    f.reset_commands();
    let agent = f
        .store
        .notification_agent(&f.id, &mut session, false)
        .await
        .unwrap()
        .unwrap();
    let inbox_start = f
        .commands
        .lock()
        .unwrap()
        .iter()
        .find(|command| command.get_bool("startTransaction").unwrap_or(false))
        .cloned()
        .unwrap();
    assert!(command_uses_snapshot_read(&inbox_start));
    f.store
        .append_agent_log(
            &f.id,
            TWO_MINUTES.into(),
            AgentLogKind::ApprovalResolved {
                approval_id: "z".into(),
                decision: "denied".into(),
            },
        )
        .await
        .unwrap();
    f.reset_commands();
    let standalone = cma_core_store::conversation_pending_approvals::pending_approvals(
        f.store.logs(),
        &f.id,
        f.store.bounded_approval_reads,
        &mut snapshot,
        true,
    )
    .await
    .unwrap();
    assert_eq!(standalone, expected);
    let snapshot_agent = f
        .store
        .notification_agent(&f.id, &mut snapshot, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot_agent, agent);
    let snapshot_sandbox = f
        .store
        .notification_sandbox(&agent.sandbox_id, &mut snapshot, true)
        .await
        .unwrap()
        .unwrap();
    f.assert_snapshot_reads();

    f.reset_commands();
    let captured = f
        .store
        .notification_approvals(&f.id, &mut session)
        .await
        .unwrap();
    assert_eq!(captured, expected);
    let sandbox = f
        .store
        .notification_sandbox(&agent.sandbox_id, &mut session, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.id, f.id);
    assert_eq!(sandbox.id, agent.sandbox_id);
    assert_eq!(sandbox.owner, agent.owner);
    assert_eq!(sandbox, snapshot_sandbox);

    use cma_notifications::{service::NotificationLink, store::InboxAuthority};
    use mongodb::bson::Bson;
    let database = f.client.database(&f.name);
    let model = Arc::new(f.store.clone());
    let authority =
        crate::composition::notification_copy_authority_for_test(&database, Some(model));
    let approval = Bson::String("z".into());
    let copy = authority
        .automatic_copy(
            &agent.owner,
            "agent_approval_needed",
            agent.id.as_str(),
            &approval,
            &mut session,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(copy.1, Some(NotificationLink::Agent(agent.id.clone())));
    assert!(authority
        .automatic_copy(
            &SubjectId::new("different-owner"),
            "agent_approval_needed",
            agent.id.as_str(),
            &approval,
            &mut session
        )
        .await
        .unwrap()
        .is_none());
    assert!(authority
        .automatic_copy(
            &agent.owner,
            "agent_approval_needed",
            agent.id.as_str(),
            &Bson::String("missing".into()),
            &mut session
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        authority
            .automatic_copy(
                &sandbox.owner,
                "sandbox_runtime_update_finished",
                sandbox.id.as_str(),
                &Bson::Null,
                &mut session
            )
            .await
            .unwrap(),
        Some((
            format!("Sandbox {} finished updating.", sandbox.name),
            Some(NotificationLink::Sandbox(sandbox.id.clone()))
        ))
    );
    f.assert_read_only();
    {
        let commands = f.commands.lock().unwrap();
        let reads = commands
            .iter()
            .filter(|command| command.contains_key("find") || command.contains_key("getMore"));
        assert!(reads.clone().next().is_some());
        for read in reads {
            assert_eq!(
                read.get_document("lsid").unwrap(),
                inbox_start.get_document("lsid").unwrap()
            );
            assert_eq!(
                read.get_i64("txnNumber").unwrap(),
                inbox_start.get_i64("txnNumber").unwrap()
            );
            assert!(!read.get_bool("autocommit").unwrap());
            assert!(!read.contains_key("readConcern"));
        }
    }
    session.abort_transaction().await.unwrap();

    let current = f.store.pending_agent_approvals(&f.id).await.unwrap();
    assert_eq!(current, expected[..2]);
    let mut current_session = f.client.start_session().await.unwrap();
    start_snapshot_transaction(&mut current_session)
        .await
        .unwrap();
    assert!(authority
        .automatic_copy(
            &agent.owner,
            "agent_approval_needed",
            agent.id.as_str(),
            &approval,
            &mut current_session
        )
        .await
        .unwrap()
        .is_none());
    current_session.abort_transaction().await.unwrap();
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn small_and_completed_approval_histories_keep_empty_and_absent_semantics() {
    for history in [200, 1_000] {
        let mut f = Fixture::new(history).await.prepare().await;
        f.store = f.store.with_bounded_approval_reads(true);
        f.reset_commands();
        assert!(f
            .store
            .pending_agent_approvals(&f.id)
            .await
            .unwrap()
            .is_empty());
        f.assert_snapshot_reads();
        f.reset_commands();
        assert_eq!(
            f.store
                .pending_agent_approvals(&AgentId("agt_absent".into()))
                .await,
            Err(SandboxStoreError::NotFound)
        );
        f.assert_snapshot_reads();
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fleet_selection_and_restart_keep_the_approval_switch_independent() {
    let mut f = Fixture::new(1_000)
        .await
        .prepare()
        .await
        .approvals(false, false)
        .await;
    let expected = f.original_approvals().await;
    // Reopening discards process-local activation state, preserving only the
    // durable proof. Neither the fleet selector nor the title switch enables
    // approval suffix reads; selected but unprepared Agents still read fully.
    for (percent, enabled, title, trusted, rows) in [
        (100, false, true, true, 1_001),
        (100, true, false, true, 201),
        (0, true, true, true, 1_001),
        (100, true, true, false, 1_000),
    ] {
        f.store = MongoSandboxStore::open(&f.client, &f.name)
            .await
            .unwrap()
            .with_fleet_log_percentage(percent)
            .with_bounded_title_reads(title)
            .with_bounded_approval_reads(enabled);
        if !trusted {
            f.change_proof(doc! { "$unset": { INTEGRITY_FIELD: "" }})
                .await;
        }
        let before = f
            .store
            .agents
            .find_one(doc! { "_id": f.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        f.reset_commands();
        telemetry::isolated_test(async {
            assert_eq!(
                f.store.pending_agent_approvals(&f.id).await.unwrap(),
                expected
            );
            assert_eq!(telemetry::snapshot(AGENT_LOG)[2], rows);
        })
        .await;
        f.assert_snapshot_reads();
        assert_eq!(
            f.store
                .agents
                .find_one(doc! { "_id": f.id.as_str() })
                .await
                .unwrap()
                .unwrap(),
            before
        );
    }
    f.cleanup().await;
}
