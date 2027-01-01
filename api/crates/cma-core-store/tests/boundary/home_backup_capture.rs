use cma_core_store::home_backups::{
    capture::{
        backup_fence, claim_filter, due_filter, plan_capture, plan_step, schedule_fence, take_over,
        takeover_filter,
    },
    capture_rules::home_backup_capture_period,
    expiry::lease_token,
};
use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupClaim, HomeBackupCustody, HomeBackupCut, HomeBackupError,
    HomeBackupFailure, HomeBackupHome, HomeBackupInFlight, HomeBackupLease, HomeBackupPhase,
    HomeBackupRetention, HomeBackupRetentionClass, HomeBackupSchedule, HomeBackupScheduleState,
    HomeBackupSource, HomeBackupState, HomeBackupStorage,
};
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-12-20T00:00:00Z";
const UNTIL: &str = "2026-12-20T00:01:00Z";
const HOLDER: &str = "worker-one:11111111-1111-4111-8111-111111111111";
const OTHER: &str = "worker-two:22222222-2222-4222-8222-222222222222";

fn date(value: &str) -> Document {
    doc! {"$dateFromString":{"dateString":value,"onError":null,"onNull":null}}
}

fn schedule() -> HomeBackupSchedule {
    HomeBackupSchedule {
        id: "sandbox-fixture".into(),
        home: HomeBackupHome {
            mode: "persistent".into(),
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            source_reference: Some("volume-fixture".into()),
        },
        state: HomeBackupScheduleState::Active,
        next_due_at: NOW.into(),
        last_ready_at: None,
        last_ready_backup_id: None,
        lease: Some(HomeBackupLease {
            holder: HOLDER.into(),
            token: lease_token("sandbox-fixture", HOLDER, 4, "claim-capture-schedule"),
            fence: 4,
            expires_at: UNTIL.into(),
        }),
        next_fence: 5,
        in_flight: None,
        revision: 9,
    }
}

fn request() -> HomeBackup {
    HomeBackup {
        id: "hb-sandbox-fixture-4".into(),
        sandbox_id: "sandbox-fixture".into(),
        epoch: 4,
        source: HomeBackupSource {
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            runtime_generation: 1,
            runtime_version: "fixture-image".into(),
            boot_id: "fixture-boot".into(),
        },
        cut: HomeBackupCut {
            requested_at: NOW.into(),
            source_creation_time: None,
            ready_at: None,
        },
        storage: HomeBackupStorage {
            snapshot_name: "capture-4".into(),
            snapshot_class: "retain-fixture".into(),
            source_reference: None,
            restore_size_bytes: None,
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: Some("key-fixture".into()),
            auth_key_ids: vec!["auth-one".into(), "auth-two".into()],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Short,
            expires_at: "2026-12-21T00:00:00Z".into(),
        },
        state: HomeBackupState::Requested,
        restore_pins: 0,
        lease: None,
        next_fence: 1,
        revision: 1,
        failure: None,
        erasure: None,
    }
}

fn running() -> HomeBackupClaim {
    let claim = HomeBackupClaim {
        schedule: schedule(),
        backup: None,
    };
    let planned = plan_capture(&claim, &request()).unwrap();
    let (schedule, backup) = planned.records();
    HomeBackupClaim {
        schedule: schedule.clone(),
        backup: Some(backup.clone()),
    }
}

fn ready(claim: &HomeBackupClaim) -> (HomeBackupSchedule, HomeBackup) {
    let mut backup = claim.backup.clone().unwrap();
    backup.state = HomeBackupState::Ready;
    backup.storage.source_reference = Some("handle-4".into());
    backup.cut.source_creation_time = Some("2026-12-20T00:00:10Z".into());
    backup.cut.ready_at = Some("2026-12-20T00:00:20Z".into());
    let mut schedule = claim.schedule.clone();
    schedule.in_flight = None;
    schedule.last_ready_at = backup.cut.ready_at.clone();
    schedule.last_ready_backup_id = Some(backup.id.clone());
    (schedule, backup)
}

fn creating(claim: &HomeBackupClaim) -> HomeBackupClaim {
    let mut next = claim.clone();
    next.backup.as_mut().unwrap().state = HomeBackupState::Creating;
    next
}

#[test]
fn backup_lease_token_replays_only_at_the_same_claim_authority() {
    let capture = "claim-backup-capture";
    let token = lease_token("backup-one", "worker-one", 1, capture);
    assert!(uuid::Uuid::parse_str(&token).is_ok());
    assert_eq!(token, lease_token("backup-one", "worker-one", 1, capture));
    for changed in [
        lease_token("backup-two", "worker-one", 1, capture),
        lease_token("backup-one", "worker-two", 1, capture),
        lease_token("backup-one", "worker-one", 2, capture),
        lease_token("backup-one", "worker-one", 1, "claim-backup-expiry"),
    ] {
        assert_ne!(token, changed);
    }
}

#[test]
fn a_capture_period_needs_two_times_and_a_later_end() {
    let noncanonical = Err(HomeBackupError::Invalid("noncanonical timestamp"));
    assert_eq!(home_backup_capture_period(Some(5), Some(6)), Ok(5));
    assert_eq!(
        home_backup_capture_period(Some(5), Some(5)),
        Err(HomeBackupError::Conflict)
    );
    assert_eq!(home_backup_capture_period(None, Some(6)), noncanonical);
    assert_eq!(home_backup_capture_period(Some(5), None), noncanonical);
}

#[test]
fn the_capture_filters_keep_their_exact_documents() {
    let ended = doc! {"$lte":[date("$lease.expires_at"),"$$NOW"]};
    let due = doc! {"$lte":[date("$next_due_at"),"$$NOW"]};
    let free = doc! {"$or":[{"$eq":["$lease",null]},ended.clone()]};
    assert_eq!(
        due_filter(UNTIL),
        doc! {"state":"active","$expr":{"$and":[due.clone(),free.clone()]}}
    );
    assert_eq!(
        claim_filter(&schedule(), UNTIL).unwrap(),
        doc! {"_id":"sandbox-fixture","revision":9_i64,"state":"active",
        "$expr":{"$and":[due,{"$gt":[date(UNTIL),"$$NOW"]},free.clone()]},"next_fence":5_i64}
    );
    assert_eq!(
        takeover_filter(&request(), UNTIL).unwrap(),
        doc! {"_id":"hb-sandbox-fixture-4","revision":1_i64,"$expr":free}
    );
    let live = doc! {"$and":[
        {"$gt":[date("$lease.expires_at"),date(NOW)]},
        {"$gt":[date("$lease.expires_at"),"$$NOW"]}
    ]};
    let claim = running();
    let lease = claim.schedule.lease.clone().unwrap();
    assert_eq!(
        schedule_fence(&claim.schedule, NOW).unwrap(),
        doc! {"lease.holder":HOLDER,"lease.token":&lease.token,"lease.fence":4_i64,"$expr":live.clone(),
        "_id":"sandbox-fixture","revision":10_i64,"state":"active"}
    );
    let backup = claim.backup.unwrap();
    let lease = backup.lease.clone().unwrap();
    assert_eq!(
        backup_fence(&backup, NOW).unwrap(),
        doc! {"lease.holder":HOLDER,"lease.token":&lease.token,"lease.fence":1_i64,"$expr":live,
        "_id":"hb-sandbox-fixture-4","revision":1_i64}
    );
    assert_eq!(
        schedule_fence(&schedule(), "yesterday"),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );
    assert_eq!(
        backup_fence(&request(), NOW),
        Err(HomeBackupError::Conflict)
    );
}

#[test]
fn an_unfinished_capture_changes_hands_only_after_its_lease() {
    let backup = running().backup.unwrap();
    let end =
        home_backup_capture_period(cma_types::seconds_from_rfc3339(UNTIL), Some(u64::MAX)).unwrap();
    let later = "2026-12-20T00:05:00Z";
    assert_eq!(
        take_over(&backup, "sandbox-fixture", end - 1, OTHER, later),
        Err(HomeBackupError::Conflict)
    );
    let next = take_over(&backup, "sandbox-fixture", end, OTHER, later).unwrap();
    let mut expected = backup.clone();
    expected.lease = Some(HomeBackupLease {
        holder: OTHER.into(),
        token: lease_token(&backup.id, OTHER, 2, "claim-backup-capture"),
        fence: 2,
        expires_at: later.into(),
    });
    expected.next_fence = 3;
    expected.revision = 2;
    assert_eq!(next, expected);
    assert_eq!(
        take_over(&backup, "another-sandbox", end, OTHER, later),
        Err(HomeBackupError::Conflict)
    );
    for state in [
        HomeBackupState::Ready,
        HomeBackupState::Expiring,
        HomeBackupState::Deleted,
        HomeBackupState::Failed,
    ] {
        let mut finished = backup.clone();
        finished.state = state;
        assert_eq!(
            take_over(&finished, "sandbox-fixture", end, OTHER, later),
            Err(HomeBackupError::Conflict)
        );
    }
}

#[test]
fn a_new_capture_is_a_pristine_request_of_the_leased_schedule() {
    let claim = HomeBackupClaim {
        schedule: schedule(),
        backup: None,
    };
    let planned = plan_capture(&claim, &request()).unwrap();
    let (stored, backup) = planned.records();
    let mut expected = schedule();
    expected.revision = 10;
    expected.in_flight = Some(HomeBackupInFlight {
        backup_id: request().id,
        phase: HomeBackupPhase::Requested,
        started_at: NOW.into(),
    });
    assert_eq!(stored, &expected);
    let mut first = request();
    first.next_fence = 2;
    first.lease = Some(HomeBackupLease {
        holder: HOLDER.into(),
        token: lease_token(&first.id, HOLDER, 1, "claim-backup-capture"),
        fence: 1,
        expires_at: UNTIL.into(),
    });
    assert_eq!(backup, &first);

    let refused = |change: fn(&mut HomeBackupClaim, &mut HomeBackup)| {
        let (mut claim, mut backup) = (claim.clone(), request());
        change(&mut claim, &mut backup);
        plan_capture(&claim, &backup).err()
    };
    let conflict = Some(HomeBackupError::Conflict);
    assert_eq!(refused(|claim, _| claim.backup = Some(request())), conflict);
    assert_eq!(refused(|claim, _| claim.schedule.lease = None), conflict);
    assert_eq!(
        refused(|claim, _| claim.schedule.id = "other".into()),
        conflict
    );
    assert_eq!(
        refused(|claim, _| claim.schedule.lease.as_mut().unwrap().fence = 3),
        conflict
    );
    assert_eq!(
        refused(|claim, _| claim.schedule.home.home_identity = "other".into()),
        conflict
    );
    assert_eq!(refused(|_, backup| backup.revision = 2), conflict);
    assert_eq!(refused(|_, backup| backup.next_fence = 2), conflict);
    assert_eq!(
        refused(|claim, _| claim.schedule.revision = i64::MAX as u64),
        Some(HomeBackupError::Exhausted)
    );
}

#[test]
fn a_step_keeps_the_immutable_capture_intent() {
    let claim = running();
    let refused = |change: fn(&mut HomeBackupSchedule, &mut HomeBackup)| {
        let next = creating(&claim);
        let (mut schedule, mut backup) = (next.schedule, next.backup.unwrap());
        change(&mut schedule, &mut backup);
        plan_step(&claim, &schedule, &backup).err()
    };
    let conflict = Some(HomeBackupError::Conflict);
    assert_eq!(refused(|_, _| ()), None);
    assert_eq!(
        refused(|schedule, _| schedule.home.source_reference = None),
        conflict
    );
    assert_eq!(
        refused(|schedule, _| schedule.home.mode = "other".into()),
        conflict
    );
    assert_eq!(refused(|schedule, _| schedule.next_fence = 6), conflict);
    assert_eq!(
        refused(|schedule, _| schedule.state = HomeBackupScheduleState::Retiring),
        conflict
    );
    assert_eq!(
        refused(|_, backup| backup.source.boot_id = "other".into()),
        conflict
    );
    assert_eq!(
        refused(|_, backup| backup.custody.auth_key_ids.reverse()),
        conflict
    );
    assert_eq!(
        refused(|_, backup| backup.custody.encryption_key_version_id = None),
        conflict
    );
    assert_eq!(
        refused(|_, backup| backup.storage.snapshot_name = "other".into()),
        conflict
    );
    assert_eq!(
        refused(|_, backup| backup.state = HomeBackupState::Requested),
        conflict
    );
    assert_eq!(refused(|_, backup| backup.restore_pins = 1), conflict);
    assert_eq!(refused(|_, backup| backup.next_fence = 3), conflict);
    let without_backup = HomeBackupClaim {
        schedule: schedule(),
        backup: None,
    };
    assert_eq!(
        plan_step(&without_backup, &schedule(), &request()).err(),
        conflict
    );
}

#[test]
fn only_a_ready_backup_moves_the_ready_pointer() {
    let claim = creating(&running());
    let mut next = claim.clone();
    next.schedule.last_ready_backup_id = Some("hb-sandbox-fixture-4".into());
    next.schedule.last_ready_at = Some("2026-12-20T00:00:20Z".into());
    assert_eq!(
        plan_step(&claim, &next.schedule, next.backup.as_ref().unwrap()).err(),
        Some(HomeBackupError::Conflict)
    );
    let requested = running();
    let (schedule, backup) = ready(&requested);
    assert_eq!(
        plan_step(&requested, &schedule, &backup).err(),
        Some(HomeBackupError::Conflict)
    );
    assert!(plan_step(&claim, &schedule, &backup).is_ok());
}

#[test]
fn a_running_step_keeps_both_leases_and_its_place() {
    let claim = running();
    let next = creating(&claim);
    let backup = next.backup.as_ref().unwrap();
    let planned = plan_step(&claim, &next.schedule, backup).unwrap();
    let (stored_schedule, stored_backup) = planned.records();
    assert_eq!(stored_schedule.lease, claim.schedule.lease);
    assert_eq!(stored_schedule.revision, claim.schedule.revision + 1);
    assert_eq!(stored_backup.lease, claim.backup.as_ref().unwrap().lease);
    assert_eq!(stored_backup.revision, 2);

    let mut moved = next.schedule.clone();
    moved.lease.as_mut().unwrap().fence = 3;
    let mut taken = backup.clone();
    taken.lease.as_mut().unwrap().holder = OTHER.into();
    let mut elsewhere = next.schedule.clone();
    elsewhere.in_flight.as_mut().unwrap().backup_id = "hb-sandbox-fixture-3".into();
    for (schedule, backup) in [
        (&moved, backup),
        (&next.schedule, &taken),
        (&elsewhere, backup),
    ] {
        assert_eq!(
            plan_step(&claim, schedule, backup).err(),
            Some(HomeBackupError::Conflict)
        );
    }
}

#[test]
fn a_finished_step_releases_both_leases() {
    let claim = creating(&running());
    let (schedule, backup) = ready(&claim);
    let planned = plan_step(&claim, &schedule, &backup).unwrap();
    let (stored_schedule, stored_backup) = planned.records();
    assert_eq!(stored_schedule.lease, None);
    assert_eq!(stored_backup.lease, None);
    assert_eq!(stored_backup.revision, 2);

    let mut busy = schedule.clone();
    busy.in_flight = claim.schedule.in_flight.clone();
    assert_eq!(
        plan_step(&claim, &busy, &backup).err(),
        Some(HomeBackupError::Conflict)
    );
    let mut late = schedule.clone();
    late.last_ready_at = Some("2026-12-20T00:00:21Z".into());
    assert_eq!(
        plan_step(&claim, &late, &backup).err(),
        Some(HomeBackupError::Conflict)
    );
    let mut spent = claim.clone();
    spent.backup.as_mut().unwrap().revision = i64::MAX as u64;
    assert_eq!(
        plan_step(&spent, &busy, &backup).err(),
        Some(HomeBackupError::Exhausted)
    );
    let mut renamed = backup.clone();
    renamed.storage.snapshot_name = "another-capture".into();
    assert_eq!(
        plan_step(&spent, &busy, &renamed).err(),
        Some(HomeBackupError::Conflict)
    );
}

#[tokio::test]
async fn only_a_ready_step_reads_and_fixes_the_history() {
    use super::mongo_peer::{batch, Peer};

    let replaced = || doc! {"ok": 1, "n": 1, "nModified": 1};
    let started = running();
    let mut next = creating(&started);
    next.schedule.in_flight = started.schedule.in_flight.clone();
    let claim = creating(&started);
    let (done, backup) = ready(&claim);
    let mut failed = claim.backup.clone().unwrap();
    failed.state = HomeBackupState::Failed;
    failed.failure = Some(HomeBackupFailure::CopyTimedOut);
    let mut released = claim.schedule.clone();
    released.in_flight = None;
    let steps = [
        (
            plan_step(&started, &next.schedule, &next.backup.unwrap()),
            false,
        ),
        (plan_step(&claim, &released, &failed), false),
        (plan_step(&claim, &done, &backup), true),
    ];
    for (planned, writes_history) in steps {
        let mut replies = vec![replaced(), replaced()];
        if writes_history {
            replies.insert(1, batch("backups", []));
        }
        let peer = Peer::start(replies).await;
        let database = peer.client.database("peer");
        let mut session = peer.client.start_session().await.unwrap();
        planned
            .unwrap()
            .publish(
                &database.collection("schedules"),
                &database.collection("backups"),
                NOW,
                &mut session,
            )
            .await
            .unwrap();
        // The history is read between the two fenced writes, on the same session.
        let commands = peer.commands();
        let names: Vec<_> = commands
            .iter()
            .map(|command| {
                let name = command.keys().next().unwrap();
                (name.as_str(), command.get_str(name).unwrap())
            })
            .collect();
        if writes_history {
            assert_eq!(
                names,
                [
                    ("update", "schedules"),
                    ("find", "backups"),
                    ("update", "backups")
                ]
            );
        } else {
            assert_eq!(names, [("update", "schedules"), ("update", "backups")]);
        }
        assert!(commands
            .iter()
            .all(|command| command.get("lsid") == commands[0].get("lsid")));
        assert!(commands[0].contains_key("lsid"));
    }
}
