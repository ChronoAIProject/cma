use std::time::Duration;

use cma_core_store::sandbox_transactions::retirement_publication::rules::{
    pool_claim_step, PoolClaimObserved, PoolClaimStep,
};
use cma_core_store::sandbox_transactions::retirement_publication::RetirementPublicationCalls;
use cma_core_store::sandbox_transactions::retirement_seal::{RetireTarget, RetirementPublication};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxEventKind;
use mongodb::{
    bson::{doc, serialize_to_document, Bson, Document},
    Client,
};

use super::retained_decisions::sandbox;
use super::scripted_server::{found, matched, server, Commands};

const NOW: i64 = 1_790_000_000_000;
const RETENTION: Duration = Duration::from_millis(500);

/// What the owners answer. Every step is noted beside the commands of the server.
struct Owner {
    commands: Commands,
    debts_closed: bool,
}

impl Owner {
    fn step(&self, name: String) {
        self.commands.lock().unwrap().push(doc! { "step": name });
    }
}

const CALLS: RetirementPublicationCalls<Owner, u64> = RetirementPublicationCalls {
    read_sandbox: |row| {
        let mut read = sandbox();
        read.purge_after = row.get_str("purge_after").ok().map(str::to_owned);
        Ok(read)
    },
    read_seal: |parent, target, lease| {
        assert_eq!(
            parent.row.get_str("_id").unwrap(),
            target.sandbox_id.as_str()
        );
        Ok(lease.op_fence)
    },
    debts_closed: |owner, _, seal, write_fence| {
        Box::pin(async move {
            owner.step(format!("debts of {seal} under {write_fence}"));
            Ok(owner.debts_closed)
        })
    },
    pool_claim_settled: |owner, _, row| {
        Box::pin(async move {
            owner.step(format!("claim {}", row.get_str("_id").unwrap()));
            Ok(row.get_bool("settled").unwrap())
        })
    },
    archive_pending: |row| Ok(row.contains_key("archive_waits")),
    settled_home_fields: |_, id| Ok(doc! { "home_of": id.as_str() }),
    time: |now, moved| Ok(format!("{now}+{}", moved.as_millis())),
    append_event: |owner, _, id, at, kind| {
        Box::pin(async move {
            assert_eq!(id, &sandbox().id);
            let retired = SandboxEventKind::StatusChanged {
                from: SandboxStatus::Retiring,
                to: SandboxStatus::Retired,
            };
            assert_eq!(kind, retired);
            owner.step(format!("event at {at}"));
            Ok(())
        })
    },
};

fn row(status: &str, extra: Document) -> Document {
    let lease = ActiveOpLease::successor(
        None,
        "retire-a".into(),
        MajorOpKind::RetireSandbox,
        "member-a".into(),
        NOW,
    );
    let mut row = doc! {
        "_id": sandbox().id.as_str(),
        "status": status,
        "revision": 6_i64,
        "op_lease": serialize_to_document(&lease.unwrap()).unwrap(),
    };
    row.extend(extra);
    row
}

fn claim(id: &str, settled: bool) -> Document {
    doc! { "_id": id, "settled": settled }
}

struct Fixture {
    client: Client,
    store: CoreStore,
    owner: Owner,
}

/// A stored parent, the pool claims of its Sandbox, and the rows that the last write finds.
async fn fixture(parent: Option<Document>, claims: Vec<Document>, written: i32) -> Fixture {
    let (client, commands) = server(move |name, command| match name {
        "find" if command.get_str(name).unwrap() == "outbox_debts" => found(claims.clone()),
        "find" => found(parent.clone()),
        "update" => matched(written),
        _ => doc! { "ok": 1 },
    })
    .await;
    Fixture {
        store: CoreStore::new(client.database("retirement_publication_fixture")),
        client,
        owner: Owner {
            commands,
            debts_closed: true,
        },
    }
}

impl Fixture {
    async fn publish(&self, write_fence: u64) -> Result<RetirementPublication, ApplyError> {
        let sandbox = sandbox();
        let target = RetireTarget {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "retire-a",
            write_fence,
        };
        let mut session = self.client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let times = (NOW, RETENTION);
        let publishing =
            self.store
                .publish_retirement(&self.owner, &mut session, &target, times, &CALLS);
        Box::pin(publishing).await
    }

    /// Every step, read and write in the order in which they happened.
    fn traffic(&self) -> Vec<String> {
        let commands = self.owner.commands.lock().unwrap();
        let steps = commands.iter().filter_map(|command| {
            let (name, value) = command.iter().next().unwrap();
            match name.as_str() {
                "step" => Some(value.as_str().unwrap().to_owned()),
                "find" | "update" => Some(format!("{name} {}", value.as_str().unwrap())),
                _ => None,
            }
        });
        steps.collect()
    }

    fn sent(&self, name: &str, collection: &str) -> Document {
        let commands = self.owner.commands.lock().unwrap();
        let sent = commands
            .iter()
            .find(|sent| sent.get_str(name).is_ok_and(|named| named == collection));
        sent.unwrap().clone()
    }
}

const PARENT: [&str; 2] = ["find sandboxes", "find sandboxes"];

fn after_parent(steps: &[&str]) -> Vec<String> {
    let all = PARENT.iter().chain(steps);
    all.map(|step| (*step).to_owned()).collect()
}

#[tokio::test]
async fn a_sealed_retirement_is_published_after_its_last_check() {
    let claims = vec![claim("a", true), claim("b", true)];
    let sealed = fixture(Some(row("retiring", doc! {})), claims, 1).await;
    let published = sealed.publish(1).await.unwrap();
    let purge_after = format!("{NOW}+500");
    let retired = RetirementPublication::Retired {
        purge_after: purge_after.clone(),
    };
    assert_eq!(published, retired);
    let event = format!("event at {NOW}+0");
    let steps = after_parent(&[
        "debts of 1 under 1",
        "find outbox_debts",
        "claim a",
        "claim b",
        "update sandboxes",
        &event,
    ]);
    assert_eq!(sealed.traffic(), steps);

    let claims = sealed.sent("find", "outbox_debts");
    let sandbox = sandbox();
    let expected = doc! {
        "sandbox_id": sandbox.id.as_str(),
        "owner_id": sandbox.owner.as_str(),
        "kind": "pool_claim_cleanup",
    };
    assert_eq!(claims.get_document("filter").unwrap(), &expected);

    let update = sealed.sent("update", "sandboxes");
    let updates = update.get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    let write = updates[0].as_document().unwrap();
    let guard = write.get_document("q").unwrap();
    assert_eq!(guard.get_str("_id").unwrap(), sandbox.id.as_str());
    assert_eq!(guard.get_i64("op_lease.op_fence").unwrap(), 1);
    let conditions = guard.get_array("$and").unwrap();
    let status = doc! { "status": "retiring" };
    assert_eq!(conditions[0].as_document().unwrap(), &status);
    let change = write.get_document("u").unwrap();
    let fields = change.get_document("$set").unwrap();
    let at = format!("{NOW}+0");
    for (name, value) in [
        ("status", "retired"),
        ("retired_at", at.as_str()),
        ("record.retired_at", at.as_str()),
        ("purge_after", purge_after.as_str()),
        ("record.purge_after", purge_after.as_str()),
        ("home_of", sandbox.id.as_str()),
    ] {
        assert_eq!(fields.get_str(name).unwrap(), value, "{name}");
    }
    assert_eq!(fields.get_i64("revision").unwrap(), 7);
    assert_eq!(fields.get("runtime_version"), Some(&Bson::Null));
    assert!(!fields.get_bool("record.credential.delivered").unwrap());
    let debts = fields.get_array("record.credential.revoke_debt").unwrap();
    assert!(debts.is_empty());
    let removed: Vec<_> = change.get_document("$unset").unwrap().keys().collect();
    let runtime = [
        "record.runtime",
        "record.lifecycle.runtime_provision",
        "record.lifecycle.suspended_runtime",
        "record.credential.current",
        "record.credential.pending",
    ];
    assert_eq!(removed, runtime);
}

#[tokio::test]
async fn a_publication_waits_for_every_condition() {
    let retiring = || Some(row("retiring", doc! {}));
    let mut owing = fixture(retiring(), vec![], 1).await;
    owing.owner.debts_closed = false;
    let pending = owing.publish(1).await.unwrap();
    assert_eq!(pending, RetirementPublication::Pending);
    assert_eq!(owing.traffic(), after_parent(&["debts of 1 under 1"]));

    // The third claim is not checked any more.
    let claims = vec![claim("a", true), claim("b", false), claim("c", true)];
    let cleaning = fixture(retiring(), claims, 1).await;
    let pending = cleaning.publish(1).await.unwrap();
    assert_eq!(pending, RetirementPublication::Pending);
    let steps = [
        "debts of 1 under 1",
        "find outbox_debts",
        "claim a",
        "claim b",
    ];
    assert_eq!(cleaning.traffic(), after_parent(&steps));

    let waiting = row("retiring", doc! { "archive_waits": true });
    let archiving = fixture(Some(waiting), vec![], 1).await;
    let pending = archiving.publish(1).await.unwrap();
    assert_eq!(pending, RetirementPublication::Pending);
    let steps = ["debts of 1 under 1", "find outbox_debts"];
    assert_eq!(archiving.traffic(), after_parent(&steps));
}

#[tokio::test]
async fn a_retired_sandbox_answers_with_its_deadline() {
    let deadline = doc! { "purge_after": "2027-02-01T00:00:00Z" };
    let retired = fixture(Some(row("retired", deadline)), vec![], 1).await;
    let answer = retired.publish(1).await.unwrap();
    let expected = RetirementPublication::Retired {
        purge_after: "2027-02-01T00:00:00Z".into(),
    };
    assert_eq!(answer, expected);
    assert_eq!(retired.traffic(), PARENT);

    let undated = fixture(Some(row("retired", doc! {})), vec![], 1).await;
    let refused = undated.publish(1).await;
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text)))
            if text == "retirement deadline is missing"
    ));
}

#[tokio::test]
async fn a_lost_retirement_is_not_published() {
    let missing = fixture(None, vec![], 1).await;
    let answer = missing.publish(1).await.unwrap();
    assert_eq!(answer, RetirementPublication::Superseded);
    assert_eq!(missing.traffic(), ["find sandboxes"]);

    // The stored fence is the first one.
    let moved = fixture(Some(row("retiring", doc! {})), vec![], 1).await;
    for write_fence in [0, 2] {
        let answer = moved.publish(write_fence).await.unwrap();
        assert_eq!(answer, RetirementPublication::StaleFence);
    }
    assert!(!moved.traffic().iter().any(|step| step.starts_with("debts")));

    let active = fixture(Some(row("active", doc! {})), vec![], 1).await;
    let answer = active.publish(1).await.unwrap();
    assert_eq!(answer, RetirementPublication::Superseded);

    // The last write finds no row under its guard. No event follows.
    let refused = fixture(Some(row("retiring", doc! {})), vec![], 0).await;
    let answer = refused.publish(1).await.unwrap();
    assert_eq!(answer, RetirementPublication::Superseded);
    let written = refused.traffic();
    assert!(written.contains(&"update sandboxes".to_owned()));
    assert!(!written.iter().any(|step| step.starts_with("event")));
}

#[test]
fn a_pool_claim_is_checked_before_the_next_is_read() {
    let step = |observed| pool_claim_step::<&str>(observed);
    let found = PoolClaimObserved::Next(Some("claim"));
    assert_eq!(step(found), PoolClaimStep::Check("claim"));
    assert_eq!(step(PoolClaimObserved::Next(None)), PoolClaimStep::Closed);
    assert_eq!(
        step(PoolClaimObserved::Settled(true)),
        PoolClaimStep::ReadNext
    );
    assert_eq!(
        step(PoolClaimObserved::Settled(false)),
        PoolClaimStep::Pending
    );
}
