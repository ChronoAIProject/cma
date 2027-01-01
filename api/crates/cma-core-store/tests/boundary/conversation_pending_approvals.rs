use cma_core_store::{
    agent_log_codec::log_document,
    conversation_pending_approvals::{
        pending_approvals, pending_with,
        rules::{suffix, Suffix},
        waiting_approvals, ApprovalHead,
    },
};
use layer2_core::{
    ids::WorkspaceId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
};

use super::{
    agent_log_legacy_proof::{agent_at, steps, LentStore},
    played_server::{page, refused, take},
    title_claims::first_turn,
};

#[test]
fn only_certified_long_history_uses_the_exact_suffix_budget() {
    assert_eq!(
        suffix(true, false, true, 201),
        Some(Suffix {
            after: 1,
            through: 201,
            bytes: 4_194_304
        })
    );
    assert_eq!(suffix(true, true, false, 200), None);
    assert_eq!(suffix(false, true, true, 201), None);
    assert_eq!(suffix(true, false, false, 201), None);
}

#[tokio::test]
async fn failed_suffix_reset_runs_the_full_snapshot_in_order() {
    let head = ApprovalHead {
        bounded_reads: true,
        verified_prefix: true,
        segmented: false,
        last: 301,
    };
    let mut calls = Vec::new();
    let pending = pending_with(
        &mut calls,
        head,
        |calls, plan| async move {
            assert_eq!(
                (plan.after, plan.through, plan.bytes),
                (101, 301, 4_194_304)
            );
            calls.push("suffix");
            Ok::<_, &str>((calls, None))
        },
        |calls, through| async move {
            assert_eq!(through, 301);
            calls.push("prefix");
            Ok(vec![7])
        },
    )
    .await
    .unwrap();
    assert_eq!(calls, ["suffix", "prefix"]);
    assert_eq!(pending, [7]);

    let pending = pending_with(
        &mut (),
        head,
        |port, _| async move { Ok::<_, &str>((port, Some(Vec::<u64>::new()))) },
        |_, _| async { panic!("a proved empty result needs no prefix read") },
    )
    .await
    .unwrap();
    assert!(pending.is_empty());

    let refused = pending_with(
        &mut (),
        head,
        |_, _| async { Err::<(_, Option<Vec<u64>>), _>("suffix unavailable") },
        |_, _| async { panic!("a database error stops the snapshot read") },
    )
    .await;
    assert_eq!(refused, Err("suffix unavailable"));
}

#[tokio::test]
async fn waiting_approvals_are_read_from_the_whole_log() {
    const HEAD: &str = "find agents out";
    const LOG: &str = "find agent_log out";
    let agent = agent_at(7);
    let approval = |seq, kind| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind,
    };
    let requested = |seq, id: &str| {
        let kind = AgentLogKind::ApprovalRequested {
            approval_id: id.into(),
            action: None,
            detail: None,
            runtime_locator: None,
        };
        approval(seq, kind)
    };
    let answered = AgentLogKind::ApprovalResolved {
        approval_id: "one".into(),
        decision: "denied".into(),
    };
    let with = |tail: [&AgentLogEntry; 2]| {
        let mut log = first_turn(&agent);
        log.extend(tail.map(|entry| log_document(entry).unwrap()));
        log
    };
    let (one, two) = (requested(6, "one"), requested(7, "two"));
    let both = with([&one, &two]);
    let none = with([&one, &approval(7, answered)]);

    let (store, server) = LentStore::played(true).await;
    let mut session = store.session().await;
    let mut read = async |rows: Vec<Document>, log: Document, bounded| {
        {
            let mut server = server.lock().unwrap();
            server.finds.clear();
            server.find("agents", page(rows));
            server.find("agent_log", log);
        }
        let pending = pending_approvals(store.logs(), &agent.id, bounded, &mut session, true).await;
        (pending, steps(&server))
    };
    let row = doc! {"last": 7_i64, "document_schema_version": 1_i64};
    // A short log is read whole, also where long logs are read from their end.
    for bounded in [false, true] {
        let (pending, asked) = read(vec![row.clone()], page(both.clone()), bounded).await;
        assert_eq!(pending.unwrap(), [one.clone(), two.clone()]);
        assert_eq!(asked, [HEAD, LOG]);
    }
    let (pending, _) = read(vec![row.clone()], page(none), false).await;
    assert!(pending.unwrap().is_empty());

    // A missing Agent, a gap and a foreign creation keep their own errors. Nothing is repaired.
    let (missing, asked) = read(vec![], page(both.clone()), false).await;
    assert_eq!(missing, Err(SandboxStoreError::NotFound));
    assert_eq!(asked, [HEAD]);
    let (gap, asked) = read(vec![row.clone()], page(both[1..].to_vec()), false).await;
    assert_eq!(gap, Err(SandboxStoreError::SequenceConflict));
    assert_eq!(asked, [HEAD, LOG]);
    let mut elsewhere = agent.clone();
    elsewhere.workspace_id = WorkspaceId("another-workspace".into());
    let (foreign, _) = read(vec![row.clone()], page(first_turn(&elsewhere)), false).await;
    assert!(matches!(foreign, Err(SandboxStoreError::Corrupt(_))));
    let (unread, _) = read(vec![row.clone()], refused(), false).await;
    assert!(matches!(unread, Err(SandboxStoreError::Unavailable(_))));

    // Notice approvals borrow the inbox transaction, including its read concern.
    let mut inbox = store.session().await;
    inbox
        .start_transaction()
        .read_concern(ReadConcern::majority())
        .await
        .unwrap();
    {
        let mut server = server.lock().unwrap();
        server.finds.clear();
        server.find("agents", page(vec![row.clone()]));
        server.find("agent_log", page(both.clone()));
    }
    let pending = pending_approvals(store.logs(), &agent.id, false, &mut inbox, false).await;
    assert_eq!(pending.unwrap(), [one.clone(), two.clone()]);
    let asked = take(&server);
    let [agent_read, log_read] = asked.as_slice() else {
        panic!("expected the Agent and approval queries, got {asked:?}");
    };
    assert_eq!(agent_read.get_str("find").unwrap(), "agents");
    assert_eq!(log_read.get_str("find").unwrap(), "agent_log");
    assert!(agent_read.get_bool("startTransaction").unwrap());
    assert_eq!(
        agent_read
            .get_document("readConcern")
            .unwrap()
            .get_str("level")
            .unwrap(),
        "majority"
    );
    assert!(!log_read.contains_key("readConcern"));
    assert_eq!(
        agent_read.get_document("lsid").unwrap(),
        log_read.get_document("lsid").unwrap()
    );
    assert_eq!(
        agent_read.get_i64("txnNumber").unwrap(),
        log_read.get_i64("txnNumber").unwrap()
    );
    assert!(!agent_read.get_bool("autocommit").unwrap());
    assert!(!log_read.get_bool("autocommit").unwrap());
    inbox.abort_transaction().await.unwrap();
    take(&server);

    // Without a session of the caller, both reads share one new snapshot.
    {
        let mut server = server.lock().unwrap();
        server.finds.clear();
        server.find("agents", page(vec![row]));
        server.find("agent_log", page(both));
    }
    let pending = waiting_approvals(store.logs(), &agent.id, false).await;
    assert_eq!(pending.unwrap(), [one, two]);
    let asked = take(&server);
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].get("lsid"), asked[1].get("lsid"));
    for command in &asked {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
    }
}
