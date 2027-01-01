//! Every child of a Sandbox is read page by page, in key order and within two bounds.
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_capacity_recovery::lineage::{agents, workspaces},
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    sandbox_storage::agent_records::{agent_document, read_agent, AgentRowRepairs},
    workspaces::workspace_document,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, Workspace};
use layer2_core::{AgentId, WorkspaceId};
use mongodb::bson::{doc, Bson, Document};

const TOO_MANY: &str = "child enumeration exceeds its total count or BSON byte budget";

fn agent_rows(count: usize) -> Vec<Document> {
    let mut agent = super::retained_decisions::agent();
    let row = |index| {
        agent.id = AgentId(format!("child-{index:04}"));
        agent_document(&agent).unwrap()
    };
    (0..count).map(row).collect()
}

fn workspace_rows(count: usize) -> Vec<Document> {
    let mut workspace = super::workspace_removal_children::workspace();
    let row = |index| {
        workspace.id = WorkspaceId(format!("child-{index:04}"));
        workspace_document(&workspace).unwrap()
    };
    (0..count).map(row).collect()
}

/// Answer as the server does: rows after the last key, up to the limit of the query.
fn answering(rows: Vec<Document>) -> impl Fn(&Document) -> Option<Document> + Send + Sync {
    move |command| {
        let filter = command.get_document("filter").ok()?;
        let after = filter.get_document("_id").map(|key| key.get_str("$gt"));
        let start = after.map_or(0, |after| {
            let after = after.unwrap();
            1 + rows
                .iter()
                .position(|row| row.get_str("_id").unwrap() == after)
                .unwrap()
        });
        let limit = command.get_i64("limit").unwrap() as usize;
        found(command, rows[start..].iter().take(limit).cloned().collect())
    }
}

/// The reader of Agent rows without the two repairs that the application adds.
fn stored_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let repairs = AgentRowRepairs {
        bind_first_message: |_, _| Ok(()),
        settle_purged_first_message: |_, _| (),
    };
    read_agent(row, repairs)
}

async fn read_agents(peer: &Peer) -> Result<Vec<Agent>, TransactionLogError> {
    let sandbox = super::retained_decisions::agent().sandbox_id;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    agents(&peer.store(), &sandbox, &mut scope, stored_agent).await
}

async fn read_workspaces(peer: &Peer) -> Result<Vec<Workspace>, TransactionLogError> {
    let sandbox = super::retained_decisions::agent().sandbox_id;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    workspaces(&peer.store(), &sandbox, &mut scope).await
}

fn domain<T>(answer: Result<T, TransactionLogError>) -> SandboxStoreError {
    match answer {
        Err(TransactionLogError::Domain(error)) => error,
        Err(TransactionLogError::Driver(error)) => panic!("{error}"),
        Ok(_) => panic!("the set was accepted"),
    }
}

#[tokio::test]
async fn every_page_is_read_in_key_order() {
    let sandbox = super::retained_decisions::agent().sandbox_id.0;
    // A full page is always followed by another one, also when that one is empty.
    for (count, pages) in [(0, 1), (1, 1), (127, 1), (128, 2), (300, 3)] {
        let peer = Peer::start(answering(agent_rows(count))).await;
        let read = read_agents(&peer).await.unwrap();
        let ids: Vec<_> = read.iter().map(|agent| agent.id.0.clone()).collect();
        let stored: Vec<_> = (0..count)
            .map(|index| format!("child-{index:04}"))
            .collect();
        assert_eq!(ids, stored, "{count} rows");

        let sent = peer.sent();
        assert_eq!(sent.len(), pages, "{count} rows");
        for (page, command) in sent.iter().enumerate() {
            assert_eq!(command.get_str("find").unwrap(), "agents");
            assert_eq!(command.get_i64("limit").unwrap(), 128);
            assert_eq!(command.get_document("sort").unwrap(), &doc! {"_id": 1});
            assert_eq!(command.get("txnNumber"), sent[0].get("txnNumber"));
            let filter = command.get_document("filter").unwrap();
            assert_eq!(filter.get_str("sandbox_id").unwrap(), sandbox.as_str());
            let after = (page > 0).then(|| {
                let last = format!("child-{:04}", page * 128 - 1);
                Bson::Document(doc! {"$gt": last})
            });
            assert_eq!(filter.get("_id"), after.as_ref(), "page {page}");
        }
    }
}

#[tokio::test]
async fn a_set_over_its_bounds_is_refused() {
    let refused = SandboxStoreError::Unavailable(TOO_MANY.into());
    // The number of children: 512 is the last accepted set.
    let peer = Peer::start(answering(workspace_rows(512))).await;
    assert_eq!(read_workspaces(&peer).await.unwrap().len(), 512);
    assert!(peer
        .sent()
        .iter()
        .all(|command| command.get_str("find").unwrap() == "workspaces"));
    let peer = Peer::start(answering(workspace_rows(513))).await;
    assert_eq!(domain(read_workspaces(&peer).await), refused);

    // The bytes of all pages together: each page stays below the 4 MiB of the scope,
    // and 300 rows of 28 KiB exceed 8 MiB on the third page.
    let mut large = workspace_rows(300);
    for row in &mut large {
        row.insert("padding", "x".repeat(28 * 1024));
    }
    let peer = Peer::start(answering(large)).await;
    assert_eq!(domain(read_workspaces(&peer).await), refused);
    assert_eq!(peer.sent().len(), 3);
}

#[tokio::test]
async fn a_key_out_of_order_is_a_conflict() {
    let changed = |change: fn(&mut Vec<Document>)| {
        let mut rows = agent_rows(3);
        change(&mut rows);
        move |command: &Document| found(command, rows.clone())
    };
    let changes: [fn(&mut Vec<Document>); 4] = [
        |rows| rows.swap(0, 1),
        |rows| rows[1] = rows[0].clone(),
        |rows| drop(rows[1].remove("_id")),
        |rows| drop(rows[1].insert("_id", 7_i64)),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let peer = Peer::start(changed(change)).await;
        let refused = domain(read_agents(&peer).await);
        assert_eq!(refused, SandboxStoreError::Conflict, "change {at}");
    }
    // The rows are judged one by one: an unreadable first row is reported before a later bad key.
    let peer = Peer::start(changed(|rows| {
        rows[0].remove("record");
        rows[2].remove("_id");
    }))
    .await;
    let refused = domain(read_agents(&peer).await);
    assert_eq!(
        refused,
        SandboxStoreError::Corrupt("Agent record missing".into())
    );
    // A driver error stays a driver error.
    let peer = Peer::start(|command| {
        command
            .contains_key("find")
            .then(|| doc! {"ok": 0, "code": 8_000, "errmsg": "read refused"})
    })
    .await;
    assert!(matches!(
        read_agents(&peer).await,
        Err(TransactionLogError::Driver(error)) if error.to_string().contains("read refused")
    ));
}
