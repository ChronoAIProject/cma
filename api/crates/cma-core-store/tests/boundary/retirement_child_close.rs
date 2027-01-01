use cma_core_store::guarded::{planned_preemption, stored_fence};
use cma_core_store::sandbox_storage::retirement_child_close::rules::{
    column_names, retired_child, sides_agree, ChildColumns, RetiredChild,
};
use cma_core_store::sandbox_storage::retirement_child_close::{
    planned_agent_end, push_planned, retired_child_fields, ChildEnd, RetiredParent,
};
use cma_core_store::sandbox_transactions::retirement_writes::{
    PlannedWrite, RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::workspaces::{workspace_document, workspace_replacement_fields};
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, TypedFailure, Workspace, WorkspaceStatus, WorkspaceWorkLease,
    WorkspaceWorkState,
};
use layer2_core::WorkspaceId;
use mongodb::{
    bson::{doc, Document},
    options::{UpdateModifications, WriteModel},
    Client,
};

use super::scripted_server::{found, matched, server, Commands};
use super::workspace_removal_children::workspace;

const AT: &str = "2026-12-31T00:00:00Z";

#[test]
fn a_column_names_only_its_text() {
    assert!(column_names(Some("owner"), "owner"));
    for stored in [Some("other"), Some(""), None] {
        assert!(!column_names(stored, "owner"));
    }
}

#[test]
fn both_sides_agree_or_are_missing() {
    let same = |left: &u8, right: &u8| left == right;
    assert!(sides_agree((Some(&3), Some(&3)), same));
    assert!(sides_agree((None, None), same));
    for sides in [(Some(&3), Some(&4)), (None, Some(&3)), (Some(&3), None)] {
        assert!(!sides_agree(sides, same));
    }
}

fn lease() -> Document {
    doc! { "op_id": "fixture-retirement" }
}

/// The lease after the takeover with this fence.
fn taken(fence: i64) -> Document {
    doc! { "op_id": "fixture-retirement", "op_fence": fence }
}

fn end<'a>(workspace: &'a Workspace, lease: &'a Document) -> ChildEnd<'a> {
    let parent = RetiredParent {
        owner: workspace.owner.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
    };
    ChildEnd {
        parent,
        at: AT,
        lease,
    }
}

fn worktree(id: &str, fence: i64) -> Document {
    let parent = workspace();
    let (owner, sandbox) = (parent.owner.as_str(), parent.sandbox_id.as_str());
    doc! {
        "_id": id, "owner": owner, "status": "ready", "revision": 6_i64,
        "op_lease": { "op_fence": fence },
        "record": { "id": id, "owner": owner, "sandbox_id": sandbox, "status": "ready", "revision": 6_i64 },
    }
}

fn closed_worktree(fence: i64) -> Document {
    doc! {
        "status": "removed", "record.status": "removed", "revision": 7_i64,
        "record.revision": 7_i64, "op_lease": taken(fence),
    }
}

/// A Workspace that failed while a worker still held it.
fn busy_workspace() -> Workspace {
    let mut busy = workspace();
    busy.failed = Some(TypedFailure {
        class: "fixture".into(),
        detail: "fixture failure".into(),
    });
    busy.work.attempts = 3;
    busy.work.lease = Some(WorkspaceWorkLease {
        holder: "fixture-worker".into(),
        fence: 1,
        expires_at: "2026-09-05T00:02:00Z".into(),
    });
    busy
}

/// Answer every read of a collection with its rows, and every update with this many matched rows.
async fn store(
    worktrees: Vec<Document>,
    workspaces: Vec<Document>,
    updated: i32,
) -> (Client, CoreStore, Commands) {
    let (client, commands) = server(move |name, command| match name {
        "find" if command.get_str("find").unwrap() == "worktrees" => found(worktrees.clone()),
        "find" => found(workspaces.clone()),
        "update" => matched(updated),
        _ => doc! { "ok": 1 },
    })
    .await;
    let store = CoreStore::new(client.database("retirement_child_close_fixture"));
    (client, store, commands)
}

/// The name and the collection of every read and write.
fn traffic(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, collection) = command.iter().next().unwrap();
        ["find", "update"]
            .contains(&name.as_str())
            .then(|| format!("{name} {}", collection.as_str().unwrap()))
    });
    steps.collect()
}

/// The collection, the filter and the changed fields of one planned write.
fn planned(write: &PlannedWrite) -> (String, Document, Document) {
    let rules = (write.check, write.error_class);
    assert_eq!(rules, (WriteCheck::MatchedOne, WriteErrorClass::Default));
    let WriteModel::UpdateOne(model) = &write.model else {
        panic!("a child is closed by one update");
    };
    assert_eq!(model.upsert, Some(false));
    let UpdateModifications::Document(update) = &model.update else {
        panic!("a child is closed by plain fields");
    };
    assert_eq!(update.len(), 1);
    let fields = update.get_document("$set").unwrap().clone();
    (model.namespace.coll.clone(), model.filter.clone(), fields)
}

fn still_open(id: &str, fence: Option<i64>) -> Document {
    doc! {
        "_id": id, "op_lease.op_fence": fence,
        "status": { "$nin": ["retired", "deleted", "removed"] },
    }
}

fn corrupt<T>(result: Result<T, ApplyError>) -> String {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) => detail,
        Err(error) => panic!("expected corrupt data, got {error:?}"),
        Ok(_) => panic!("expected corrupt data"),
    }
}

#[test]
fn only_an_exact_child_gets_the_next_revision() {
    fn child<'a>(record: &'a u8, owner: Option<&'a str>) -> ChildColumns<'a, u8> {
        ChildColumns {
            owner,
            record_owner: Some("owner"),
            sandbox: Some("sandbox"),
            id: (Some(&3), Some(record)),
            status: (Some(&1), Some(&1)),
            revision: (None, None),
        }
    }
    let same = <u8 as PartialEq>::eq;
    let owner = Some("owner");
    for (child, revision, end) in [
        (child(&3, owner), Ok(6), RetiredChild::Next(7)),
        (child(&3, owner), Ok(i64::MAX), RetiredChild::Overflow),
        (
            child(&3, owner),
            Err("text"),
            RetiredChild::Unreadable("text"),
        ),
        (child(&4, owner), Ok(6), RetiredChild::Disagrees),
        (child(&4, owner), Err("text"), RetiredChild::Disagrees),
        (child(&3, Some("other")), Ok(6), RetiredChild::Disagrees),
        (child(&3, None), Ok(6), RetiredChild::Disagrees),
    ] {
        assert_eq!(
            retired_child(child, revision, "owner", "sandbox", same),
            end
        );
    }
}

#[tokio::test]
async fn worktrees_close_before_their_workspaces() {
    let parent = workspace();
    let id = parent.id.as_str();
    let trees = vec![worktree("wtr_first", 4), worktree("wtr_second", 9)];
    let spaces = vec![workspace_document(&parent).unwrap()];
    let (client, core, commands) = store(trees.clone(), spaces.clone(), 1).await;
    let mut session = client.start_session().await.unwrap();
    let lease = lease();
    for read in [None, Some((trees, spaces))] {
        let sent = if read.is_some() { 0 } else { 2 };
        commands.lock().unwrap().clear();
        let mut batch = RetirementWriteBatch::default();
        let closed = core
            .plan_retired_children(&mut session, end(&parent, &lease), read, &mut batch)
            .await
            .unwrap();
        assert_eq!(closed, [WorkspaceId(id.into())]);
        assert_eq!(
            traffic(&commands),
            ["find worktrees", "find workspaces"][..sent]
        );
        let open =
            doc! { "sandbox_id": parent.sandbox_id.as_str(), "status": { "$ne": "removed" } };
        for command in commands.lock().unwrap().iter() {
            if command.contains_key("find") {
                assert_eq!(command.get_document("filter").unwrap(), &open);
            }
        }
        let writes: Vec<_> = batch.planned().iter().map(planned).collect();
        assert_eq!(writes.len(), 3);
        for (write, id, fence) in [(&writes[0], "wtr_first", 4), (&writes[1], "wtr_second", 9)] {
            assert_eq!(write.0, "worktrees");
            assert_eq!(write.1, still_open(id, Some(fence)));
            assert_eq!(write.2, closed_worktree(fence + 1));
        }
        assert_eq!(writes[2].0, "workspaces");
        assert_eq!(writes[2].1, still_open(id, None));
        assert_eq!(writes[2].2.get_document("op_lease").unwrap(), &taken(1));
    }
}

#[tokio::test]
async fn a_row_without_a_readable_fence_is_closed_at_once() {
    let parent = workspace();
    let lease = lease();
    let mut damaged = worktree("wtr_damaged", 4);
    damaged.insert("op_lease", doc! { "op_fence": "4" });
    for updated in [1, 0] {
        // The row was read before the transaction. Its fence is readable now.
        let current = vec![worktree("wtr_damaged", 6)];
        let (client, core, commands) = store(current, vec![], updated).await;
        let mut session = client.start_session().await.unwrap();
        let read = (vec![damaged.clone(), worktree("wtr_other", 1)], vec![]);
        let mut batch = RetirementWriteBatch::default();
        let closed = core
            .plan_retired_children(&mut session, end(&parent, &lease), Some(read), &mut batch)
            .await;
        let steps = traffic(&commands);
        assert_eq!(steps[..2], ["find worktrees", "update worktrees"]);
        let queued: Vec<_> = batch.planned().iter().map(planned).collect();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].1, still_open("wtr_other", Some(1)));
        if updated == 0 {
            let lost = matches!(closed, Err(ApplyError::Domain(SandboxStoreError::Conflict)));
            assert!(lost, "{closed:?}");
            continue;
        }
        assert!(closed.unwrap().is_empty());
        let commands = commands.lock().unwrap();
        let sent = commands.iter().find(|sent| sent.contains_key("update"));
        let update = &sent.unwrap().get_array("updates").unwrap()[0];
        let update = update.as_document().unwrap();
        assert_eq!(
            update.get_document("q").unwrap(),
            &still_open("wtr_damaged", Some(6))
        );
        let fields = update.get_document("u").unwrap();
        assert_eq!(fields.get_document("$set").unwrap(), &closed_worktree(7));
    }
}

#[tokio::test]
async fn a_closed_workspace_keeps_no_work() {
    let busy = busy_workspace();
    let lease = lease();
    let (client, core, commands) = store(vec![], vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let mut batch = RetirementWriteBatch::default();
    let read = (vec![], vec![workspace_document(&busy).unwrap()]);
    core.plan_retired_children(&mut session, end(&busy, &lease), Some(read), &mut batch)
        .await
        .unwrap();
    assert!(traffic(&commands).is_empty());

    let mut closed = busy.clone();
    closed.revision += 1;
    closed.status = WorkspaceStatus::Removed;
    closed.removed_at = Some(AT.into());
    closed.failed = None;
    closed.work = WorkspaceWorkState::new(AT.into());
    let mut expected = workspace_replacement_fields(&closed).unwrap();
    assert!(!expected.contains_key("op_lease"));
    expected.insert("op_lease", taken(1));
    let (_, filter, fields) = planned(&batch.planned()[0]);
    assert_eq!(filter, still_open(busy.id.as_str(), None));
    assert_eq!(fields, expected);
}

/// None of these children may reach a write.
#[tokio::test]
async fn a_child_of_another_sandbox_is_refused() {
    let parent = workspace();
    let lease = lease();
    let end = end(&parent, &lease);
    let mut children = Vec::new();
    for (field, value) in [
        ("owner", "sub_other"),
        ("_id", "wtr_other"),
        ("status", "failed"),
    ] {
        let mut child = worktree("wtr_first", 4);
        child.insert(field, value);
        children.push((child, "retirement child lineage disagrees"));
    }
    for (field, value) in [
        ("owner", "sub_other"),
        ("sandbox_id", "sbx_other"),
        ("id", "wtr_other"),
        ("status", "failed"),
    ] {
        let mut child = worktree("wtr_first", 4);
        let record = child.get_document_mut("record").unwrap();
        record.insert(field, value);
        children.push((child, "retirement child lineage disagrees"));
    }
    let mut moved = worktree("wtr_first", 4);
    moved.insert("revision", 7_i64);
    children.push((moved, "retirement child lineage disagrees"));
    let mut last = worktree("wtr_first", 4);
    last.insert("revision", i64::MAX);
    let record = last.get_document_mut("record").unwrap();
    record.insert("revision", i64::MAX);
    children.push((last, "retirement child revision overflow"));

    let (client, core, commands) = store(vec![], vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    for (child, refusal) in children {
        let refused = retired_child_fields(&child, end.parent, "removed");
        assert_eq!(corrupt(refused), refusal, "{child}");
        let mut batch = RetirementWriteBatch::default();
        let read = Some((vec![child], vec![]));
        let refused = core
            .plan_retired_children(&mut session, end, read, &mut batch)
            .await;
        assert_eq!(corrupt(refused), refusal);
        assert!(batch.planned().is_empty());
    }
    // A revision of the narrow width, and a row without a record, keep the error of the BSON reader.
    let mut narrow = worktree("wtr_first", 4);
    narrow.insert("revision", 6_i32);
    let record = narrow.get_document_mut("record").unwrap();
    record.insert("revision", 6_i32);
    let error = narrow.get_i64("revision").unwrap_err().to_string();
    assert_eq!(
        corrupt(retired_child_fields(&narrow, end.parent, "removed")),
        error
    );
    let error = doc! {}.get_document("record").unwrap_err().to_string();
    assert_eq!(
        corrupt(retired_child_fields(&doc! {}, end.parent, "removed")),
        error
    );
    assert!(traffic(&commands).is_empty());
}

#[test]
fn an_agent_closes_with_its_settled_operation() {
    let mut agent = super::retained_decisions::agent();
    agent.revision = 8;
    let fields = doc! { "status": "deleted" };
    for (fence, next) in [(Some(4), 5_i64), (None, 1)] {
        let planned = planned_agent_end(&agent, fence, &lease(), fields.clone()).unwrap();
        assert_eq!(planned.fence, next as u64);
        assert_eq!(planned.filter, still_open(agent.id.as_str(), fence));
        let settled = doc! {
            "operation_id": "fixture-retirement", "op_fence": next, "observation_generation": 8_i64,
        };
        let expected = doc! { "$set": {
            "status": "deleted", "op_lease": taken(next), "agent_settled_operation": settled,
        } };
        assert_eq!(planned.update, expected);
    }
    let last = planned_agent_end(&agent, Some(i64::MAX), &lease(), fields.clone());
    assert_eq!(corrupt(last), "op_fence exceeds the BSON integer range");
    corrupt(planned_agent_end(&agent, None, &doc! {}, fields.clone()));
    agent.revision = i64::MAX as u64 + 1;
    let beyond = planned_agent_end(&agent, None, &lease(), fields);
    assert_eq!(
        corrupt(beyond),
        "Agent retirement revision exceeds the BSON integer range"
    );
}

/// The Core Store binds the final statuses that the kit excludes.
#[tokio::test]
async fn a_planned_takeover_stays_as_the_kit_planned_it() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let rows = client.database("fixture").collection::<Document>("rows");
    let row = doc! { "op_lease": { "op_fence": 2_i32 } };
    let fence = stored_fence(&row).unwrap();
    assert_eq!(fence, Some(2));
    let change = doc! { "$set": { "n": 1 } };
    let takeover = planned_preemption("row", fence, lease(), change).unwrap();
    assert_eq!(takeover.fence, 3);
    let mut batch = RetirementWriteBatch::default();
    push_planned(&mut batch, &rows, takeover);
    let (collection, filter, fields) = planned(&batch.planned()[0]);
    assert_eq!(collection, "rows");
    assert_eq!(filter, still_open("row", Some(2)));
    assert_eq!(fields, doc! { "n": 1, "op_lease": taken(3) });
}

/// The application runs this write inside boxed futures that move between threads.
#[tokio::test]
async fn the_plan_may_move_between_threads() {
    let parent = workspace();
    let lease = lease();
    let (client, core, _) = store(vec![], vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let mut batch = RetirementWriteBatch::default();
    let plan: BoxFuture<'_, _> =
        Box::pin(core.plan_retired_children(&mut session, end(&parent, &lease), None, &mut batch));
    assert!(plan.await.unwrap().is_empty());
    assert!(batch.planned().is_empty());
}
