use super::super::{
    agent_log_legacy_proof::LentStore,
    played_server::{page, take, Server},
};
use cma_core_store::{
    agent_log_codec::log_document, agent_log_storage::recovery::exact_recovery_head,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{AgentLogEntry, AgentLogKind},
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

/// Each read of the log: its filter and whether it asks only for the identity.
/// Every one names the session of the caller.
fn reads(server: &Server, session: &ClientSession) -> Vec<(Document, bool)> {
    let read = |command: Document| {
        assert_eq!(command.get_str("find").unwrap(), "agent_log");
        assert_eq!(command.get_document("lsid").unwrap(), session.id());
        let projection = command.get_document("projection").ok();
        let only_id = projection == Some(&doc! { "_id": 1_i32 });
        assert!(only_id || projection.is_none(), "{projection:?}");
        (command.get_document("filter").unwrap().clone(), only_id)
    };
    take(server).into_iter().map(read).collect()
}

fn supply(server: &Server, rows: impl IntoIterator<Item = Option<Document>>) {
    for row in rows {
        let rows = page(row.into_iter().collect());
        server.lock().unwrap().find("agent_log", rows);
    }
}

fn log_row(agent: &str, seq: u64) -> Document {
    log_document(&AgentLogEntry {
        agent_id: AgentId(agent.into()),
        seq,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind: AgentLogKind::Deleted,
    })
    .unwrap()
}

#[tokio::test]
async fn terminal_recovery_preserves_the_read_order_and_filters() {
    let (store, server) = LentStore::played(true).await;
    let mut session = store.session().await;
    let agent = AgentId("agt_fixture".into());
    let aggregate = doc! {};

    assert!(!exact_recovery_head(
        store.logs(),
        &agent,
        7,
        &doc! { "agent_log_integrity_quarantine_v1": true },
        &mut session
    )
    .await
    .unwrap());
    assert!(reads(&server, &session).is_empty());

    supply(&server, [None]);
    assert!(
        exact_recovery_head(store.logs(), &agent, 0, &aggregate, &mut session)
            .await
            .unwrap()
    );
    assert_eq!(
        reads(&server, &session),
        [(doc! {"agent_id": "agt_fixture"}, true)]
    );

    let tail = doc! {"_id": "agt_fixture:00000000000000000007"};
    let successor = doc! {"agent_id": "agt_fixture", "seq": {"$gt": 7_i64}};
    for (row, expected) in [(None, true), (Some(log_row("agt_fixture", 8)), false)] {
        supply(&server, [Some(log_row("agt_fixture", 7)), row]);
        assert_eq!(
            exact_recovery_head(store.logs(), &agent, 7, &aggregate, &mut session)
                .await
                .unwrap(),
            expected
        );
        assert_eq!(
            reads(&server, &session),
            [(tail.clone(), false), (successor.clone(), true),]
        );
    }

    let mut quarantined = log_row("agt_fixture", 7);
    quarantined.insert("agent_log_integrity_quarantine_v1", true);
    for invalid in [
        None,
        Some(log_row("agt_other", 7)),
        Some(log_row("agt_fixture", 6)),
        Some(quarantined),
    ] {
        supply(&server, [invalid]);
        assert!(
            !exact_recovery_head(store.logs(), &agent, 7, &aggregate, &mut session)
                .await
                .unwrap()
        );
        assert_eq!(reads(&server, &session), [(tail.clone(), false)]);
    }

    let malformed = doc! {"_id": "agt_fixture:00000000000000000007"};
    let expected = cma_core_store::agent_log_codec::read_entry(&malformed)
        .unwrap_err()
        .to_string();
    supply(&server, [Some(malformed)]);
    assert!(matches!(
        exact_recovery_head(store.logs(), &agent, 7, &aggregate, &mut session).await,
        Err(cma_core_store::agent_log_segments::TransactionLogError::Domain(error))
            if error.to_string() == expected
    ));
    assert_eq!(reads(&server, &session), [(tail, false)]);
}
