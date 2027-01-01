//! A refused inspection parks the operation of its owner, and an unknown commit is read back.
use super::{
    agent_inspection_park::{binding, lease},
    inspection_settlement::driver_error,
    mongo_peer::{found, Peer},
    retained_decisions,
    startup_parents::read_sandbox,
    store_errors::every_store_error,
};
use cma_core_store::{
    agent_inspection_park::{
        claim_in_session,
        parking::{rules::*, *},
        settlement::{
            confirm_consumed_park, AdmittedSession, ConsumingClaim, FenceAgent, OpenSession,
        },
        ClaimPark, ParkedClaim, ReadServerTime, FIELD,
    },
    sandbox_transactions::ApplyError,
    transaction_terminal::GuardedSession,
    work_publication::FenceError,
};
use cma_kit_mongo::{record_bson, transactions::CommitResolution};
use layer2_core::{
    agent_ownership::{OwnershipError, OwnershipToken},
    sandbox::{lifecycle::MajorOpKind, store::SandboxStoreError},
};
use layer3_adapter::owner_protocol::{OwnershipFailure, OwnershipFailureReason, OwnershipPhase};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::{Error, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
};
use std::{collections::VecDeque, sync::Mutex};

const PASSING: Option<&str> = Some(TRANSIENT_TRANSACTION_ERROR);
const UNKNOWN: Option<&str> = Some(UNKNOWN_TRANSACTION_COMMIT_RESULT);

#[test]
fn every_end_of_a_park_has_its_answer() {
    for (enabled, owned) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(parking_owned(enabled, owned), enabled && owned);
    }
    let end = |resolution| park_committed("park", resolution, |code: i32| code + 100);
    let stored = ParkedCommit::Stored("park");
    let unknown = ParkedCommit::Unknown {
        id: "park",
        error: 2,
    };
    assert_eq!(end(CommitResolution::Committed), Ok(Some(Some(stored))));
    assert_eq!(end(CommitResolution::Retry(1)), Ok(None));
    assert_eq!(end(CommitResolution::Unknown(2)), Ok(Some(Some(unknown))));
    assert_eq!(end(CommitResolution::Failed(3)), Err(103));

    let unsettled = || OwnershipError::Unavailable("unknown".into());
    let invalid = || OwnershipError::Invalid("row".into());
    for (owned, recorded, expected) in [
        (Ok(()), true, Ok(Some("park"))),
        (Ok(()), false, Err(unsettled())),
        (Err(OwnershipError::Stale), true, Ok(None)),
        (Err(OwnershipError::Stale), false, Ok(None)),
        (Err(invalid()), true, Err(invalid())),
        (Err(invalid()), false, Err(invalid())),
    ] {
        assert_eq!(unknown_park(owned, recorded, "park", unsettled), expected);
    }
}

#[test]
fn each_write_error_keeps_its_category() {
    for (name, error) in every_store_error() {
        let kept = FenceError::from(ApplyError::Domain(error.clone()));
        assert!(
            matches!(kept, FenceError::Domain(ref kept) if *kept == error),
            "{name}"
        );
    }
    let error = || driver_error(112, &["label"]);
    let kept = FenceError::from(ApplyError::Driver(error()));
    let same =
        |kept: &Error| kept.contains_label("label") && kept.to_string() == error().to_string();
    assert!(matches!(kept, FenceError::Driver(ref kept) if same(kept)));
}

/// What the application and its database answer, in this order. Later steps succeed.
struct Script {
    enabled: bool,
    owned: bool,
    fences: Vec<Result<(), SandboxStoreError>>,
    reads: Vec<Option<&'static str>>,
    commits: Vec<Option<&'static str>>,
    parent: bool,
    recorded: bool,
    check: Result<(), OwnershipError>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            enabled: true,
            owned: true,
            fences: vec![],
            reads: vec![],
            commits: vec![],
            parent: true,
            recorded: true,
            check: Ok(()),
        }
    }
}

struct Application {
    peer: Peer,
    fences: Mutex<VecDeque<Result<(), SandboxStoreError>>>,
    check: Result<(), OwnershipError>,
}

const STEPS: ParkSteps<Application> = ParkSteps {
    open: |store, owner| {
        assert_eq!(owner.instance_id, "worker");
        Box::pin(async move {
            let session = store.peer.client.start_session().await.unwrap();
            let session: AdmittedSession = (GuardedSession::new(session, false), None);
            Ok(session)
        })
    },
    fence: |store, owner, _| {
        assert_eq!(owner.epoch, 7);
        let fenced = store.fences.lock().unwrap().pop_front().unwrap_or(Ok(()));
        Box::pin(async move { fenced.map_err(FenceError::Domain) })
    },
    check: |store, owner| {
        assert_eq!(owner.epoch, 7);
        Box::pin(async move { store.check.clone() })
    },
    read_sandbox,
};

fn refused(label: &str) -> Option<Document> {
    Some(doc! {
        "ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture failure",
        "errorLabels": [label],
    })
}

async fn park(script: Script) -> (Result<bool, SandboxStoreError>, Vec<String>) {
    let mut sandbox = retained_decisions::sandbox();
    let runtime = mongodb::bson::deserialize_from_document(binding()).unwrap();
    sandbox.runtime = Some(runtime);
    let parent = script.parent.then(|| {
        doc! {"_id": sandbox.id.as_str(), "revision": 3_i64, "record": record_bson(&sandbox).unwrap()}
    });
    let (reads, commits) = (
        Mutex::new(VecDeque::from(script.reads)),
        Mutex::new(VecDeque::from(script.commits)),
    );
    let recorded = script.recorded;
    let peer = Peer::start(move |command| {
        if command.contains_key("commitTransaction") {
            return commits
                .lock()
                .unwrap()
                .pop_front()
                .flatten()
                .and_then(refused);
        }
        match command.get_str("find").ok()? {
            "sandboxes" => match reads.lock().unwrap().pop_front().flatten() {
                Some(label) => refused(label),
                None => found(command, parent.iter().cloned().collect()),
            },
            _ => {
                let filter = command.get_document("filter").unwrap();
                let read_back = filter.contains_key(format!("{FIELD}.id"));
                let held = record_bson(&lease(MajorOpKind::StartAgent)).unwrap();
                let row = doc! {"_id": "agt_fixture", "op_lease": held};
                found(
                    command,
                    if read_back && !recorded {
                        vec![]
                    } else {
                        vec![row]
                    },
                )
            }
        }
    })
    .await;
    let claimed = retained_decisions::agent();
    let owner = OwnershipToken {
        agent_id: claimed.id.clone(),
        instance_id: "worker".into(),
        epoch: 7,
        protocol: 1,
    };
    let refused = RefusedInspection {
        owner: &owner,
        claimed: &claimed,
        lease: &lease(MajorOpKind::StartAgent),
        binding: sandbox.runtime.as_ref().unwrap(),
        failure: OwnershipFailure::new(
            OwnershipPhase::Challenge,
            OwnershipFailureReason::TransportUnavailable,
        ),
    };
    let store = Application {
        fences: Mutex::new(script.fences.into()),
        check: script.check,
        peer,
    };
    let application = script.owned.then_some((&store, &STEPS));
    let core = store.peer.store();
    let parked = park_refused_inspection(&core, script.enabled, application, &refused).await;
    let steps = store.peer.sent().into_iter().map(|command| {
        let (name, value) = command.iter().next().unwrap();
        value
            .as_str()
            .map_or(name.clone(), |on| format!("{name} {on}"))
    });
    (parked, steps.collect())
}

const WHOLE: [&str; 5] = [
    "find sandboxes",
    "find agents",
    "update sandboxes",
    "update agents",
    "commitTransaction",
];
const ABORTED: [&str; 2] = ["find sandboxes", "abortTransaction"];

#[tokio::test]
async fn a_refused_inspection_parks_its_own_operation() {
    assert_eq!(
        park(Script::default()).await,
        (Ok(true), WHOLE.map(String::from).into())
    );
    for (enabled, owned) in [(false, true), (true, false)] {
        let none = Script {
            enabled,
            owned,
            ..Script::default()
        };
        assert_eq!(park(none).await, (Ok(false), vec![]));
    }
    // A Sandbox that is gone, and an owner that lost its row, leave no park.
    let gone = Script {
        parent: false,
        ..Script::default()
    };
    let (parked, steps) = park(gone).await;
    assert_eq!(parked, Ok(false));
    assert_eq!(steps, ABORTED);
    let displaced = Script {
        fences: vec![Err(SandboxStoreError::Conflict)],
        ..Script::default()
    };
    assert_eq!(park(displaced).await.0, Ok(false));
}

#[tokio::test]
async fn only_a_passing_error_parks_again() {
    let (parked, steps) = park(Script {
        reads: vec![PASSING],
        commits: vec![PASSING],
        ..Script::default()
    })
    .await;
    assert_eq!(parked, Ok(true));
    assert_eq!(steps, [&ABORTED[..], &WHOLE, &WHOLE].concat());

    let (parked, steps) = park(Script {
        reads: vec![PASSING; 5],
        ..Script::default()
    })
    .await;
    let unsettled = "inspection park transaction did not settle";
    assert!(
        matches!(parked, Err(SandboxStoreError::Unavailable(ref text)) if text.contains(unsettled))
    );
    assert_eq!(steps, ABORTED.repeat(5));

    let other = [
        Script {
            reads: vec![Some("Other")],
            ..Script::default()
        },
        Script {
            commits: vec![Some("Other")],
            ..Script::default()
        },
    ];
    for script in other {
        let parked = park(script).await.0;
        assert!(
            matches!(parked, Err(SandboxStoreError::Unavailable(ref text)) if text.contains("fixture failure"))
        );
    }
    let refused = Script {
        fences: vec![Err(SandboxStoreError::Corrupt("owner row".into()))],
        ..Script::default()
    };
    let parked = park(refused).await.0;
    assert!(
        matches!(parked, Err(SandboxStoreError::Unavailable(ref text)) if text.contains("owner row"))
    );
}

#[tokio::test]
async fn an_unknown_park_is_read_back_with_its_owner() {
    let unknown = |recorded, check| Script {
        commits: vec![UNKNOWN; 16],
        recorded,
        check,
        ..Script::default()
    };
    let (parked, steps) = park(unknown(true, Ok(()))).await;
    assert_eq!(parked, Ok(true));
    assert_eq!(steps.last().unwrap(), "find agents");
    assert_eq!(
        steps.iter().filter(|step| *step == "update agents").count(),
        1
    );
    let (parked, _) = park(unknown(true, Err(OwnershipError::Stale))).await;
    assert_eq!(parked, Ok(false));
    let (parked, _) = park(unknown(false, Ok(()))).await;
    let text = "inspection park commit remained unknown: ";
    assert!(
        matches!(parked, Err(SandboxStoreError::Unavailable(ref error)) if error.contains(text))
    );
    let (parked, _) = park(unknown(true, Err(OwnershipError::IncompatibleProtocol))).await;
    assert!(
        matches!(parked, Err(SandboxStoreError::Unavailable(ref error)) if !error.contains(text))
    );
}

#[tokio::test]
async fn only_a_scheduled_probe_reads_the_server_time() {
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let current = retained_decisions::agent();
    let mut parent = retained_decisions::sandbox();
    let runtime = mongodb::bson::deserialize_from_document(binding()).unwrap();
    parent.runtime = Some(runtime);
    let held = lease(MajorOpKind::StartAgent);
    let successor = held.take_over("successor".into(), 400_000).unwrap();
    let park = doc! {
        "version": 1_i64, "id": "park", "operation": &held.op_id, "binding": binding(),
        "fence": held.op_fence as i64, "originating_fence": held.originating_fence() as i64,
        "generation": 1_i64,
    };
    let mut probing = park.clone();
    probing.insert("probe_at", DateTime::from_millis(50));
    type Clock = (Mutex<usize>, Option<i64>);
    for (park, now, reads, retried) in [
        (&park, Some(50), 0, false),
        (&probing, Some(50), 1, true),
        (&probing, Some(49), 1, false),
        (&probing, None, 1, false),
    ] {
        let row = doc! {FIELD: park.clone(), "op_lease": record_bson(&held).unwrap()};
        let claim = ParkedClaim {
            row: &row,
            current: &current,
            parent: &parent,
            successor: &successor,
        };
        let clock: Clock = (Mutex::new(0), now);
        let time: ReadServerTime<Clock> = |clock, id, _| {
            assert_eq!(id.as_str(), "agt_fixture");
            *clock.0.lock().unwrap() += 1;
            Box::pin(async move { Ok(clock.1.map(DateTime::from_millis)) })
        };
        let claim = claim_in_session(true, &claim, (&clock, time), &mut session).await;
        match claim.unwrap() {
            ClaimPark::Retry(_) => assert!(retried),
            ClaimPark::Hold => assert!(!retried),
            ClaimPark::Proceed => panic!("the park belongs to this claim"),
        }
        assert_eq!(*clock.0.lock().unwrap(), reads);
    }
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn a_process_without_parks_confirms_nothing() {
    const OPEN: OpenSession<()> = |_, _| panic!("no session is opened");
    const FENCE: FenceAgent<()> = |_, _, _| panic!("no Agent is fenced");
    let peer = Peer::start(|_| None).await;
    let claimed = retained_decisions::agent();
    let runtime = mongodb::bson::deserialize_from_document(binding()).unwrap();
    let claim = ConsumingClaim {
        claimed: &claimed,
        lease: &lease(MajorOpKind::StartAgent),
        binding: &runtime,
    };
    for (parking, expected) in [
        ((false, true), Ok(())),
        ((true, false), Ok(())),
        // Outside of an execution nobody owns the claim.
        ((true, true), Err(SandboxStoreError::Conflict)),
    ] {
        let application = (&(), OPEN, FENCE);
        let confirmed = confirm_consumed_park(&peer.store(), parking, application, &claim).await;
        assert_eq!(confirmed, expected);
    }
    assert!(peer.sent().is_empty());
}
