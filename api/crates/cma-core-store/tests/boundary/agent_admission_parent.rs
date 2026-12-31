//! The Sandbox above a new Agent advances once, and a paused one is revived first.
use super::{
    agent_admission::request,
    agent_startup_application::{append_event, record_saved},
    agent_startup_projection::{expected, steps, StartedStore},
    agent_startup_reservation::reserving,
    scripted_server::{accepted, found, matched, server, Commands},
};
use cma_core_store::{
    agent_admission::parent::{rules::*, ChildParent, ChildRevival},
    agent_admission_errors::ApplyError,
    agent_log_segments::{log_store::SegmentLogStore, transaction_scope::TransactionScope},
    sandbox_storage::event_records::event_document,
    sandbox_transactions, CoreStore,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        store::SandboxStoreError, Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

fn parent(status: SandboxStatus) -> Sandbox {
    let mut sandbox = reserving().claim.sandbox;
    sandbox.status = status;
    sandbox.retired_at = None;
    sandbox
}

fn fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    Ok(doc! {"revision": sandbox.revision as i64})
}

fn member(_: &StartedStore, sandbox: &SandboxId) -> Option<String> {
    assert_eq!(sandbox.as_str(), "sbx_lifecycle");
    Some("member".into())
}

fn nobody(_: &StartedStore, _: &SandboxId) -> Option<String> {
    None
}

type Revived = Result<(Sandbox, ActiveOpLease), sandbox_transactions::ApplyError>;

fn revive<'a>(
    store: &'a StartedStore,
    _: &'a mut ClientSession,
    current: &'a Sandbox,
    revival: ChildRevival<'a>,
) -> BoxFuture<'a, Revived> {
    store.base.effect(match revival.owner_epoch {
        0 => "revive at 0",
        4 => "revive at 4",
        epoch => panic!("epoch {epoch}"),
    });
    assert_eq!(revival.owner_member, "member");
    assert_eq!(revival.at, request().event_at);
    assert_eq!(revival.cause, SandboxReviveCause::AgentCreation);
    let mut next = current.clone();
    next.status = SandboxStatus::Reviving;
    next.revision += 1;
    let (id, kind) = (revival.operation_id.to_owned(), MajorOpKind::ReviveSandbox);
    let lease = ActiveOpLease::successor(None, id, kind, "member".into(), 1000).unwrap();
    Box::pin(std::future::ready(Ok((next, lease))))
}

fn refused<'a>(
    _: &'a StartedStore,
    _: &'a mut ClientSession,
    _: &'a Sandbox,
    _: ChildRevival<'a>,
) -> BoxFuture<'a, Revived> {
    let error = sandbox_transactions::ApplyError::Domain(SandboxStoreError::Duplicate);
    Box::pin(std::future::ready(Err(error)))
}

/// What the server holds of the Sandbox and of the event that its revival appended.
#[derive(Clone)]
struct Held {
    row: Option<Document>,
    event: Option<SandboxEvent>,
    matched: i32,
}

fn held(owner_epoch: impl Into<Bson>) -> Held {
    let event = SandboxEvent {
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        seq: 9,
        appended_at: request().event_at,
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        },
    };
    Held {
        row: Some(doc! {"owner_epoch": owner_epoch.into(), "last_seq": 8_i64}),
        event: Some(event),
        matched: 1,
    }
}

struct Advanced {
    answer: Result<(Sandbox, Option<SandboxEvent>), SandboxStoreError>,
    effects: Vec<&'static str>,
    commands: Commands,
}

async fn advance(
    held: Held,
    current: &Sandbox,
    change: impl FnOnce(&mut ChildParent<'_, StartedStore>),
) -> Advanced {
    let (client, commands) = server(move |name, command| {
        let on = command.get_str(name).unwrap_or_default();
        match (name, on) {
            ("find", "sandboxes") => found(held.row.clone()),
            ("find", "sandbox_events") => found(
                held.event
                    .as_ref()
                    .map(|event| event_document(event).unwrap()),
            ),
            ("find", _) => found(None),
            ("update", _) => matched(held.matched),
            _ => accepted(),
        }
    })
    .await;
    let core = CoreStore::new(client.database("cma"));
    let store = StartedStore::on(client);
    let mut session = store.client().start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let mut parent = ChildParent {
        store: &store,
        core: &core,
        replacement_fields: fields,
        member,
        revive,
        append_event,
        record_saved,
    };
    change(&mut parent);
    let workspace = reserving().claim.workspace;
    let cause = SandboxReviveCause::AgentCreation;
    let answer = parent
        .advance(&request(), current, &workspace, cause, &mut scope)
        .await;
    Advanced {
        answer: answer.map_err(|error| match error {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => panic!("{error}"),
            ApplyError::AgentDuplicate => panic!("no Agent is inserted here"),
        }),
        effects: store.base.effects(),
        commands,
    }
}

#[tokio::test]
async fn only_a_paused_sandbox_is_revived_for_its_child() {
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Reviving,
        SandboxStatus::Retired,
    ] {
        assert_eq!(parent_step(status), ParentStep::Raise);
    }
    assert_eq!(parent_step(SandboxStatus::Paused), ParentStep::Revive);

    // An active Sandbox is raised under its admission fence, and its usage follows.
    let active = parent(SandboxStatus::Active);
    let raised = advance(held(4_i64), &active, |parent| {
        parent.member = |_, _| panic!("no member is asked for an active Sandbox");
    })
    .await;
    let (next, event) = raised.answer.unwrap();
    assert_eq!(
        (next.status, next.revision),
        (active.status, active.revision + 1)
    );
    assert_eq!(next.last_activity_at, request().event_at);
    assert_eq!(event, None);
    assert_eq!(raised.effects, ["usage"]);
    let writes = [("update", "sandboxes"), ("update", "sandboxes")];
    assert_eq!(steps(&raised.commands), expected(&writes));

    // A paused one is read, revived by its application, and then keeps the activity.
    let paused = parent(SandboxStatus::Paused);
    let own = held(4_i64);
    let revived = advance(own.clone(), &paused, |_| ()).await;
    let (next, event) = revived.answer.unwrap();
    assert_eq!(next.status, SandboxStatus::Reviving);
    assert_eq!(next.last_activity_at, request().event_at);
    assert_eq!(event, own.event);
    assert_eq!(revived.effects, ["revive at 4"]);
    let all = [
        ("find", "sandboxes"),
        ("update", "sandboxes"),
        ("find", "sandbox_events"),
    ];
    assert_eq!(steps(&revived.commands), expected(&all));

    // Without a member nothing is read, and a refused revival writes nothing.
    let unplaced = advance(held(4_i64), &paused, |parent| parent.member = nobody).await;
    let unavailable = SandboxStoreError::Unavailable("Sandbox placement unavailable".into());
    assert_eq!(unplaced.answer.unwrap_err(), unavailable);
    assert!(steps(&unplaced.commands).is_empty());
    let kept = advance(held(4_i64), &paused, |parent| parent.revive = refused).await;
    assert_eq!(kept.answer.unwrap_err(), SandboxStoreError::Duplicate);
    assert_eq!(steps(&kept.commands), expected(&all[..1]));

    // The event must be the one that this revival appended at the next position.
    let foreign = |change: fn(&mut Held)| {
        let mut foreign = own.clone();
        change(&mut foreign);
        foreign
    };
    let sequence = SandboxStoreError::SequenceConflict;
    for (held, error, reads) in [
        (
            foreign(|held| held.row = None),
            SandboxStoreError::Conflict,
            1,
        ),
        (
            foreign(|held| held.matched = 0),
            SandboxStoreError::Conflict,
            2,
        ),
        (
            foreign(|held| {
                held.row.as_mut().unwrap().insert("last_seq", i64::MAX);
            }),
            sequence.clone(),
            1,
        ),
        (
            foreign(|held| {
                held.row.as_mut().unwrap().remove("last_seq");
            }),
            sequence.clone(),
            1,
        ),
        (foreign(|held| held.event = None), sequence.clone(), 3),
        (
            foreign(|held| held.event.as_mut().unwrap().appended_at = "other".into()),
            sequence.clone(),
            3,
        ),
        (
            foreign(|held| {
                held.event.as_mut().unwrap().kind = SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Active,
                    to: SandboxStatus::Reviving,
                };
            }),
            sequence,
            3,
        ),
    ] {
        let refused = advance(held, &paused, |_| ()).await;
        assert_eq!(refused.answer.unwrap_err(), error);
        assert_eq!(steps(&refused.commands), expected(&all[..reads]));
    }
}

#[tokio::test]
async fn a_revival_starts_at_the_stored_owner_epoch() {
    assert_eq!(child_revival_epoch(StoredEpoch::Absent), Some(0));
    assert_eq!(child_revival_epoch(StoredEpoch::Number(1)), Some(1));
    let last = StoredEpoch::Number(i64::MAX);
    assert_eq!(child_revival_epoch(last), Some(i64::MAX as u64));
    for damaged in [
        StoredEpoch::Number(0),
        StoredEpoch::Number(-1),
        StoredEpoch::Other,
    ] {
        assert_eq!(child_revival_epoch(damaged), None);
    }

    let paused = parent(SandboxStatus::Paused);
    for (stored, effect) in [
        (Bson::Int32(4), Some("revive at 4")),
        (Bson::Int64(4), Some("revive at 4")),
        (Bson::Null, Some("revive at 0")),
        (Bson::Int64(0), None),
        (Bson::Int32(-4), None),
        (Bson::Double(4.0), None),
        (Bson::String("4".into()), None),
    ] {
        let advanced = advance(held(stored), &paused, |_| ()).await;
        assert_eq!(advanced.effects.first().copied(), effect);
        match effect {
            Some(_) => assert!(advanced.answer.is_ok()),
            None => assert_eq!(advanced.answer.unwrap_err(), SandboxStoreError::Conflict),
        }
    }
    let mut unowned = held(Bson::Null);
    unowned.row.as_mut().unwrap().remove("owner_epoch");
    let advanced = advance(unowned, &paused, |_| ()).await;
    assert_eq!(advanced.effects, ["revive at 0"]);
}
