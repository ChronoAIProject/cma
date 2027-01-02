//! The parents of a new Agent advance only from the state that its admission has read.
use super::mongo_peer::Peer;
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_admission_parents::{advance_sandbox, advance_workspace},
    work_lease_update::{replacement, OWN_RUNTIME_VERSIONS},
    work_schema::envelope::query,
    workspaces::workspace_replacement_fields,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, Workspace};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};

fn workspaces() -> (Workspace, Workspace) {
    let previous = super::workspace_removal_children::workspace();
    let mut next = previous.clone();
    next.next_worktree_number += 1;
    next.revision += 1;
    (previous, next)
}

fn sandboxes() -> (Sandbox, Sandbox) {
    let previous = super::retained_decisions::sandbox();
    let mut next = previous.clone();
    next.revision += 1;
    (previous, next)
}

/// The application writes its own Sandbox rows; here the revision is enough.
fn fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    Ok(doc! {"revision": sandbox.revision as i64})
}

fn refused(_: &Sandbox) -> Result<Document, SandboxStoreError> {
    Err(SandboxStoreError::Corrupt("sandbox fixture".into()))
}

/// Answer the updates in turn with these numbers of matched rows.
async fn matching(counts: &'static [i32]) -> Peer {
    let next = std::sync::atomic::AtomicUsize::new(0);
    Peer::start(move |command| {
        command.get_str("update").ok()?;
        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(doc! {"ok": 1, "n": counts[at], "nModified": counts[at]})
    })
    .await
}

/// The one update of a command, as its filter and its change.
fn update(command: &Document, collection: &str) -> (Document, Bson) {
    assert_eq!(command.get_str("update").unwrap(), collection);
    let updates = command.get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    let update = updates[0].as_document().unwrap();
    (
        update.get_document("q").unwrap().clone(),
        update.get("u").unwrap().clone(),
    )
}

fn domain(answer: Result<(), ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        Err(ApplyError::Driver(error)) => panic!("{error}"),
        Err(ApplyError::AgentDuplicate) => panic!("no Agent is inserted here"),
        Ok(()) => panic!("the parent advanced"),
    }
}

#[tokio::test]
async fn a_workspace_is_replaced_at_its_revision_and_number() {
    let (previous, next) = workspaces();
    for (counts, accepted) in [(&[1], true), (&[0], false), (&[2], false)] {
        let peer = matching(counts).await;
        let mut session = peer.client.start_session().await.unwrap();
        let answer = advance_workspace(&peer.store(), &previous, &next, &mut session).await;
        if accepted {
            assert!(answer.is_ok());
        } else {
            assert_eq!(domain(answer), SandboxStoreError::Conflict, "{counts:?}");
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains_key("lsid"));
        let (filter, change) = update(&sent[0], "workspaces");
        assert_eq!(
            filter,
            query(doc! {
                "_id": previous.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
                "revision": previous.revision as i64,
                "next_worktree_number": previous.next_worktree_number as i64,
            })
        );
        let fields = workspace_replacement_fields(&next).unwrap();
        let expected = replacement(fields, OWN_RUNTIME_VERSIONS);
        assert_eq!(change, serialize_to_bson(&expected).unwrap());
    }
}

#[tokio::test]
async fn a_sandbox_is_replaced_under_its_admission_fence() {
    let (previous, next) = sandboxes();
    for (counts, writes, accepted) in [(&[1, 1], 2, true), (&[0, 1], 1, false), (&[1, 0], 2, false)]
    {
        let peer = matching(counts).await;
        let mut session = peer.client.start_session().await.unwrap();
        let answer = advance_sandbox(&peer.store(), &previous, &next, fields, &mut session).await;
        if accepted {
            assert!(answer.is_ok());
        } else {
            assert_eq!(domain(answer), SandboxStoreError::Conflict, "{counts:?}");
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), writes, "{counts:?}");
        let expected = replacement(fields(&next).unwrap(), OWN_RUNTIME_VERSIONS);
        let changes = [
            Bson::Document(doc! {"$inc": {"workspace_admission_fence": 1_i64}}),
            serialize_to_bson(&expected).unwrap(),
        ];
        for (command, expected) in sent.iter().zip(changes) {
            assert_eq!(command.get("lsid"), sent[0].get("lsid"));
            let (filter, change) = update(command, "sandboxes");
            assert_eq!(change, expected);
            let mut unchanged = query(doc! {
                "_id": previous.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
                "native_retirement_action_v1": {"$exists": false},
                "revision": previous.revision as i64,
            });
            unchanged.insert("ledger_maintenance", doc! {"$exists": false});
            assert_eq!(filter, unchanged);
        }
    }
    let peer = matching(&[]).await;
    let mut session = peer.client.start_session().await.unwrap();
    let answer = advance_sandbox(&peer.store(), &previous, &next, refused, &mut session).await;
    assert_eq!(domain(answer), refused(&next).unwrap_err());
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn a_number_that_no_row_can_hold_is_a_conflict() {
    let peer = matching(&[]).await;
    let mut session = peer.client.start_session().await.unwrap();
    let (previous, next) = workspaces();
    let mut revision = previous.clone();
    revision.revision = u64::MAX;
    let mut number = previous;
    number.next_worktree_number = u64::MAX;
    for previous in [revision, number] {
        let answer = advance_workspace(&peer.store(), &previous, &next, &mut session).await;
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
    }
    let (mut previous, next) = sandboxes();
    previous.revision = u64::MAX;
    // The filter is judged before the fields of the application.
    let answer = advance_sandbox(&peer.store(), &previous, &next, refused, &mut session).await;
    assert_eq!(domain(answer), SandboxStoreError::Conflict);
    assert!(peer.sent().is_empty());
}
