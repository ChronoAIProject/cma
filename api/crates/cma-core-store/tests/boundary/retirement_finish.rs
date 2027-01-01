use std::time::{Duration, SystemTime};

use cma_core_store::operation_claims::folded_retirement::FoldedClaim;
use cma_core_store::sandbox_transactions::retirement_finish::rules::{
    later_first_event, later_parent_guard, merged_parent_guard, seal_path, seal_status_change,
    sealed_events, LastEvent, ParentGuard, SealPath, SealedEvents,
};
use cma_core_store::sandbox_transactions::retirement_finish::{
    parent_filter, DebtRef, DeferredParentWrite, ExpectedDebtGroup, ExpectedDebtGroups,
    RetirementEnd, RetirementFinishCalls, SealedDebts, SealedRetirement, UsageCalls,
};
use cma_core_store::sandbox_transactions::retirement_seal::{RetirementOutcome, RetirementReceipt};
use cma_core_store::sandbox_transactions::retirement_writes::{
    RetirementWriteBatch, WriteErrorClass,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent};
use layer2_core::{AgentId, CompensationDebtKind, OperationClaim, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    Client, Namespace,
};

use super::retained_decisions::sandbox;
use super::scripted_server::{bulk_written, server, Commands};

const DATABASE: &str = "retirement_finish_fixture";
const AT: &str = "2027-01-01T00:00:00Z";

/// Notes each step of another owner beside the commands of the server.
struct Owner(Commands);

impl Owner {
    fn step(&self, name: &str) {
        self.0.lock().unwrap().push(doc! { "step": name });
    }
}

fn queue(batch: &mut RetirementWriteBatch, collection: &str) {
    let rows = Namespace::new(DATABASE, collection);
    let row = doc! { "_id": format!("{collection}-row") };
    batch.push_insert(rows, row, WriteErrorClass::Default);
}

fn numbers(events: &[SandboxEvent]) -> Vec<u64> {
    events.iter().map(|event| event.seq).collect()
}

fn owes(kind: CompensationDebtKind) -> ExpectedDebtGroup {
    let debt = DebtRef {
        key: "debt-a".into(),
        kind,
        origin_fence: 3,
    };
    ExpectedDebtGroup::Debts { debts: vec![debt] }
}

fn owes_nothing(evidence_id: &str) -> ExpectedDebtGroup {
    ExpectedDebtGroup::NoEffect {
        evidence_id: evidence_id.into(),
    }
}

/// The inventory is the ID of the Agent that closes last. The settlement holds the same ID.
const CALLS: RetirementFinishCalls<Owner, &str, String, u8, Vec<u64>> = RetirementFinishCalls {
    close_agents: |owner, _, last, batch| {
        Box::pin(async move {
            owner.step("close agents");
            queue(batch, "agents");
            Ok((vec![AgentId((*last).into())], (*last).to_owned()))
        })
    },
    seal_debts: |owner, _, _, batch| {
        Box::pin(async move {
            owner.step("seal debts");
            queue(batch, "outbox_debts");
            Ok(SealedDebts {
                expected: ExpectedDebtGroups {
                    credential: owes_nothing("no-credential"),
                    channel: owes_nothing("no-channel"),
                    home: owes(CompensationDebtKind::HomeStorageRelease),
                },
                no_effect: vec![],
            })
        })
    },
    queue_settlement: |owner, _, open, at, batch| {
        Box::pin(async move {
            assert_eq!((open.as_str(), at), ("agt_last", AT));
            owner.step("queue settlement");
            queue(batch, "agent_commands");
            Ok(7)
        })
    },
    finish_settlement: |owner, _, open, at, budgets| {
        Box::pin(async move {
            assert_eq!((open.as_str(), at, budgets), ("agt_last", AT, 7));
            owner.step("finish settlement");
            Ok(())
        })
    },
    usage: UsageCalls {
        queue: |owner, _, (_, events), read, batch| {
            Box::pin(async move {
                assert_eq!(read, Some(None));
                owner.step("queue usage");
                queue(batch, "sandbox_usage");
                Ok((!events.is_empty()).then(|| numbers(events)))
            })
        },
        export: |owner, _, _, events| {
            Box::pin(async move {
                owner.step(&format!("export usage {events:?}"));
                Ok(())
            })
        },
        append: |owner, _, (row, events), read| {
            Box::pin(async move {
                assert_eq!((row.get_i64("last_seq").unwrap(), read), (8, Some(None)));
                owner.step(&format!("append usage {:?}", numbers(events)));
                Ok(retiring())
            })
        },
    },
};

fn retiring() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Retiring;
    sandbox
}

fn receipt() -> RetirementReceipt {
    let sandbox = sandbox();
    RetirementReceipt {
        sandbox_id: sandbox.id,
        owner: sandbox.owner,
        op_id: "fixture-retirement".into(),
        op_fence: 3,
        accepted_at_ms: 1_790_000_000_000,
    }
}

/// The parent write that still waits, for a row whose last event has this number.
fn waiting(previous_seq: i64) -> DeferredParentWrite {
    DeferredParentWrite {
        owner: sandbox().owner,
        previous_status: SandboxStatus::Paused,
        admission_guard: doc! { "revision": 6_i64 },
        current_fence: Some(2),
        previous_seq,
        set_fields: doc! { "status": "retiring" },
        unset_fields: doc! { "rollback_image": "" },
        retiring_sandbox: retiring(),
    }
}

fn end(parent: Option<DeferredParentWrite>) -> RetirementEnd<&'static str> {
    let mut workspace_writes = RetirementWriteBatch::default();
    queue(&mut workspace_writes, "workspaces");
    RetirementEnd {
        deferred_parent: parent,
        previous_status: SandboxStatus::Paused,
        receipt: receipt(),
        now: AT.into(),
        preceding_pause: Some(Ok(doc! { "generation": 4_i64 })),
        preceding_replacement: None,
        closed_agents: vec![AgentId("agt_first".into())],
        removed_workspaces: vec![WorkspaceId("ws_a".into())],
        workspace_writes,
        usage: Some(None),
        inventory: "agt_last",
    }
}

/// Answer every write. Each update of a batch matches this many rows, and the seal finds this row.
async fn answers(updated: i32, sealed: Option<Document>) -> (Client, CoreStore, Owner) {
    let (client, commands) = server(move |name, command| match name {
        "bulkWrite" => bulk_written(command, updated),
        "findAndModify" => {
            let row = sealed.clone().map_or(Bson::Null, Bson::Document);
            doc! { "ok": 1, "value": row }
        }
        // An ordered insert is complete only when every row of it is confirmed.
        "insert" => {
            let rows = command.get_array("documents").unwrap().len() as i32;
            doc! { "ok": 1, "n": rows }
        }
        _ => doc! { "ok": 1 },
    })
    .await;
    let store = CoreStore::new(client.database(DATABASE));
    (client, store, Owner(commands))
}

fn sealed_row() -> Document {
    doc! { "_id": sandbox().id.as_str(), "document_schema_version": 1_i64, "last_seq": 8_i64 }
}

/// Run the seal with an operation claim, as the application does: boxed and in a transaction.
async fn seal(
    (client, store, owner): &(Client, CoreStore, Owner),
    end: RetirementEnd<&'static str>,
) -> Result<SealedRetirement, ApplyError> {
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let claim = OperationClaim::new(
        sandbox().owner,
        "retire",
        "key",
        [1; 32],
        SystemTime::UNIX_EPOCH,
        Duration::from_secs(1),
    );
    let folded = FoldedClaim {
        claim: &claim,
        encode_outcome: &|sandbox| Ok(sandbox.status.as_str().into()),
    };
    let sealing: BoxFuture<'_, _> =
        Box::pin(store.finish_retirement_seal(owner, &mut session, end, Some(&folded), &CALLS));
    sealing.await
}

/// The collection of each write of a batch, in its order.
fn batch(command: &Document) -> Vec<&str> {
    let names = command.get_array("nsInfo").unwrap();
    let writes = command.get_array("ops").unwrap().iter();
    let targets = writes.map(|write| {
        let (_, target) = write.as_document().unwrap().iter().next().unwrap();
        let target = target
            .as_i32()
            .map_or_else(|| target.as_i64().unwrap(), i64::from);
        let name = names[target as usize].as_document().unwrap();
        name.get_str("ns").unwrap().split_once('.').unwrap().1
    });
    targets.collect()
}

/// Every step and every write in the order in which they happened.
fn traffic(owner: &Owner) -> Vec<String> {
    let commands = owner.0.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, value) = command.iter().next().unwrap();
        match name.as_str() {
            "step" => Some(value.as_str().unwrap().to_owned()),
            "bulkWrite" => Some(format!("batch {}", batch(command).join(" "))),
            "findAndModify" | "insert" | "update" | "find" => {
                Some(format!("{name} {}", value.as_str().unwrap()))
            }
            _ => None,
        }
    });
    steps.collect()
}

fn command(owner: &Owner, name: &str) -> Document {
    let commands = owner.0.lock().unwrap();
    let sent = commands.iter().find(|command| command.contains_key(name));
    sent.unwrap().clone()
}

/// The number and the kind of each stored event.
fn stored_events<'a>(rows: impl Iterator<Item = &'a Document>) -> Vec<(i64, String)> {
    let events = rows.map(|row| {
        let event = row.get_document("record").unwrap();
        assert_eq!(event.get_str("appended_at").unwrap(), AT);
        let kind = event.get_document("kind").unwrap();
        let named = ["agent_id", "workspace_id", "to"];
        let named = named.iter().find_map(|name| kind.get_str(name).ok());
        (row.get_i64("seq").unwrap(), named.unwrap().to_owned())
    });
    events.collect()
}

fn all_events() -> Vec<(i64, String)> {
    let events = [
        (5, "agt_first"),
        (6, "agt_last"),
        (7, "ws_a"),
        (8, "retiring"),
    ];
    events.map(|(seq, name)| (seq, name.to_owned())).into()
}

/// What the parent stores beside its own change.
fn assert_sealed(fields: &Document) {
    let seal = fields.get_document("retirement_seal").unwrap();
    let stored = seal.get_document("receipt").unwrap();
    assert_eq!(stored.get_str("op_id").unwrap(), "fixture-retirement");
    assert_eq!(stored.get_i64("op_fence").unwrap(), 3);
    assert_eq!(
        seal.get_document("preceding_pause").unwrap(),
        &doc! { "generation": 4_i64 }
    );
    assert!(!seal.contains_key("preceding_replacement"));
    let debts = fields.get_document("retirement_expected_debt_groups");
    let debts = debts.unwrap();
    assert_eq!(
        debts.get_document("channel").unwrap(),
        &doc! { "disposition": "no_effect", "evidence_id": "no-channel" }
    );
    let home = debts.get_document("home").unwrap();
    assert_eq!(home.get_array("debts").unwrap().len(), 1);
    assert_eq!(
        fields.get_array("retirement_no_effect_proofs").unwrap(),
        &vec![]
    );
}

/// The parent, its children and its answer are one ordered batch, in the order of their locks.
#[tokio::test]
async fn a_waiting_parent_is_sealed_in_one_batch() {
    let fixture = answers(1, None).await;
    let sealed = seal(&fixture, end(Some(waiting(4)))).await.unwrap();
    assert_eq!(sealed.outcome, RetirementOutcome::Sealed(receipt()));
    assert_eq!(sealed.sandbox, retiring());
    assert_eq!(sealed.claim_outcome.as_deref(), Some(&b"retiring"[..]));
    let steps = [
        "close agents",
        "seal debts",
        "queue usage",
        "queue settlement",
        "batch sandbox_admissions sandboxes agents workspaces outbox_debts sandbox_events \
         sandbox_events sandbox_events sandbox_events sandbox_usage agent_commands \
         operation_claims",
        "finish settlement",
        "export usage [5, 6, 7, 8]",
    ];
    assert_eq!(traffic(&fixture.2), steps);

    let sent = command(&fixture.2, "bulkWrite");
    assert!(sent.get_bool("ordered").unwrap());
    let writes = sent.get_array("ops").unwrap().iter();
    let writes: Vec<_> = writes.map(|write| write.as_document().unwrap()).collect();
    assert_eq!(
        writes[0].get_document("filter").unwrap(),
        &doc! { "_id": sandbox().owner.as_str() }
    );
    assert!(writes[0].get_bool("upsert").unwrap());
    let owner_fence = writes[0].get_document("updateMods").unwrap();
    assert_eq!(
        owner_fence.get_document("$inc").unwrap(),
        &doc! { "fence": 1_i64 }
    );

    let parent = writes[1];
    let (guard, first) = merged_parent_guard(Some(2), SandboxStatus::Paused, 4, 4).unwrap();
    assert_eq!(first, 5);
    let filter = parent_filter(&sandbox().id, &guard, doc! { "revision": 6_i64 }).unwrap();
    assert_eq!(parent.get_document("filter").unwrap(), &filter);
    let change = parent.get_document("updateMods").unwrap();
    assert_eq!(
        change.get_document("$inc").unwrap(),
        &doc! { "last_seq": 4_i64 }
    );
    assert_eq!(
        change.get_document("$unset").unwrap(),
        &doc! { "rollback_image": "" }
    );
    let fields = change.get_document("$set").unwrap();
    assert_eq!(fields.get_str("status").unwrap(), "retiring");
    assert_sealed(fields);
    let events = writes[5..9].iter();
    let events = events.map(|write| write.get_document("document").unwrap());
    assert_eq!(stored_events(events), all_events());
}

/// A recovered retirement has recorded its change of status already.
#[tokio::test]
async fn a_recovered_retirement_records_only_its_children() {
    let fixture = answers(1, None).await;
    let mut parent = waiting(4);
    parent.previous_status = SandboxStatus::Retiring;
    let mut end = end(Some(parent));
    end.previous_status = SandboxStatus::Retiring;
    seal(&fixture, end).await.unwrap();
    let sent = command(&fixture.2, "bulkWrite");
    let targets = batch(&sent);
    let events = targets.iter().filter(|name| **name == "sandbox_events");
    assert_eq!(events.count(), 3);
    let steps = traffic(&fixture.2);
    assert_eq!(steps.last().unwrap(), "export usage [5, 6, 7]");
}

#[tokio::test]
async fn a_parent_that_moved_on_takes_no_seal() {
    // The number has no room for the events. Nothing is sent.
    let full = answers(1, None).await;
    let refused = seal(&full, end(Some(waiting(i64::MAX - 3)))).await;
    assert_conflict(refused);
    assert_eq!(traffic(&full.2), ["close agents", "seal debts"]);

    // No row matches the guard. Nothing follows the batch.
    let moved = answers(0, None).await;
    assert_conflict(seal(&moved, end(Some(waiting(4)))).await);
    let steps = traffic(&moved.2);
    assert!(steps
        .last()
        .unwrap()
        .starts_with("batch sandbox_admissions sandboxes"));

    // The same after the children of a parent that is retiring already.
    let gone = answers(1, None).await;
    assert_conflict(seal(&gone, end(None)).await);
    assert_eq!(traffic(&gone.2).last().unwrap(), "findAndModify sandboxes");
}

fn assert_conflict(refused: Result<SealedRetirement, ApplyError>) {
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}

#[tokio::test]
async fn a_parent_that_retires_already_is_sealed_after_its_children() {
    let fixture = answers(1, Some(sealed_row())).await;
    let sealed = seal(&fixture, end(None)).await.unwrap();
    assert_eq!(sealed.outcome, RetirementOutcome::Sealed(receipt()));
    assert_eq!(sealed.claim_outcome.as_deref(), Some(&b"retiring"[..]));
    let steps = [
        "close agents",
        "seal debts",
        "batch agents workspaces outbox_debts",
        "queue settlement",
        "batch agent_commands",
        "finish settlement",
        "findAndModify sandboxes",
        "insert sandbox_events",
        "append usage [5, 6, 7, 8]",
        "insert operation_claims",
    ];
    assert_eq!(traffic(&fixture.2), steps);

    let write = command(&fixture.2, "findAndModify");
    assert_eq!(write.get_str("comment").unwrap(), "lifecycle.transition");
    assert!(write.get_bool("new").unwrap());
    let guard = later_parent_guard(3, 4).unwrap();
    let filter = parent_filter(&sandbox().id, &guard, Document::new()).unwrap();
    assert_eq!(write.get_document("query").unwrap(), &filter);
    let change = write.get_document("update").unwrap();
    assert_eq!(
        change.get_document("$inc").unwrap(),
        &doc! { "last_seq": 4_i64 }
    );
    assert_sealed(change.get_document("$set").unwrap());
    let events = command(&fixture.2, "insert");
    let events = events.get_array("documents").unwrap().iter();
    let events = events.map(|row| row.as_document().unwrap());
    assert_eq!(stored_events(events), all_events());
}

#[test]
fn a_parent_filter_names_the_whole_guard() {
    let id = sandbox().id;
    let filter = |last_event| {
        let guard = ParentGuard {
            fence: Some(3),
            status: SandboxStatus::Retiring,
            last_event,
        };
        parent_filter(&id, &guard, doc! { "revision": 6_i64 }).unwrap()
    };
    let exact = filter(LastEvent::Exactly(4));
    assert_eq!(exact.get_str("_id").unwrap(), id.as_str());
    assert_eq!(exact.get_i64("op_lease.op_fence").unwrap(), 3);
    let conditions = exact.get_array("$and").unwrap();
    let conditions: Vec<_> = conditions
        .iter()
        .map(|part| part.as_document().unwrap())
        .collect();
    assert_eq!(conditions[0], &doc! { "status": "retiring" });
    let admission = conditions.last().unwrap();
    assert_eq!(admission.get_i64("revision").unwrap(), 6);
    assert!(admission.contains_key("document_schema_version"));
    let number = |filter: &Document| {
        let conditions = filter.get_array("$and").unwrap();
        let admission = conditions.last().unwrap().as_document().unwrap();
        admission.get_document("last_seq").unwrap().clone()
    };
    assert_eq!(
        number(&exact),
        doc! { "$eq": 4_i64, "$type": ["int", "long"] }
    );
    let between = LastEvent::Between { least: 0, most: 9 };
    assert_eq!(
        number(&filter(between)),
        doc! { "$type": ["int", "long"], "$gte": 0_i64, "$lte": 9_i64 }
    );
}

#[test]
fn closed_children_come_before_the_change_of_status() {
    let events = sealed_events(
        vec!["agent-a", "agent-b"],
        vec!["workspace"],
        Some("status"),
    );
    let kinds = vec!["agent-a", "agent-b", "workspace", "status"];
    assert_eq!(events, Some(SealedEvents { children: 3, kinds }));
    let kinds = vec!["agent-a", "workspace"];
    assert_eq!(
        sealed_events(vec!["agent-a"], vec!["workspace"], None),
        Some(SealedEvents { children: 2, kinds })
    );
}

#[test]
fn only_a_new_retirement_changes_its_status() {
    let changed = Some((SandboxStatus::Paused, SandboxStatus::Retiring));
    assert_eq!(seal_status_change(SandboxStatus::Paused), changed);
    assert_eq!(seal_status_change(SandboxStatus::Retiring), None);
}

#[test]
fn a_waiting_parent_takes_its_seal_along() {
    assert_eq!(seal_path(Some("parent")), SealPath::WithParent("parent"));
    assert_eq!(seal_path::<&str>(None), SealPath::AfterChildren);
}

#[test]
fn a_waiting_parent_keeps_its_number_and_has_room() {
    let guard = |last, events| merged_parent_guard(Some(2), SandboxStatus::Paused, last, events);
    let (kept, first) = guard(4, 3).unwrap();
    let expected = ParentGuard {
        fence: Some(2),
        status: SandboxStatus::Paused,
        last_event: LastEvent::Exactly(4),
    };
    assert_eq!((kept, first), (expected, 5));
    assert_eq!(guard(i64::MAX - 3, 3).unwrap().1, i64::MAX as u64 - 2);
    assert_eq!(guard(i64::MAX, 0).unwrap().1, i64::MAX as u64 + 1);
    assert!(guard(i64::MAX - 2, 3).is_none());
    assert!(guard(-1, 3).is_none() && guard(4, -1).is_none());
}

#[test]
fn a_retiring_parent_must_hold_the_fence_of_the_receipt() {
    let guard = later_parent_guard(3, 4).unwrap();
    assert_eq!(
        guard,
        ParentGuard {
            fence: Some(3),
            status: SandboxStatus::Retiring,
            last_event: LastEvent::Between {
                least: 0,
                most: i64::MAX - 4,
            },
        }
    );
    assert_eq!(later_parent_guard(3, -1), None);
}

#[test]
fn the_change_of_status_takes_the_last_number() {
    assert_eq!(later_first_event(8, 3), Some(5));
    assert_eq!(later_first_event(1, 0), Some(1));
    assert_eq!(later_first_event(3, 3), None);
    assert_eq!(later_first_event(2, 3), None);
}
