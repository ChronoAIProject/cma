use cma_core_store::home_backups::{
    expiry::{check_claim_times, claim_filter, expiry_filter, lease_token, plan_deletion},
    expiry_rules::{home_backup_claim_times_allowed, home_backup_erasure_parent_allowed},
};
use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupCut, HomeBackupDeletionObservation, HomeBackupError,
    HomeBackupLease, HomeBackupRetention, HomeBackupRetentionClass, HomeBackupScheduleState,
    HomeBackupSource, HomeBackupState, HomeBackupStorage,
};
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-12-20T00:00:00Z";
const UNTIL: &str = "2026-12-20T00:01:00Z";
const HOLDER: &str = "worker-one:11111111-1111-4111-8111-111111111111";

fn date(value: &str) -> Document {
    doc! {"$dateFromString":{"dateString":value,"onError":null,"onNull":null}}
}

fn expiring() -> HomeBackup {
    HomeBackup {
        id: "hb-sandbox-fixture-1".into(),
        sandbox_id: "sandbox-fixture".into(),
        epoch: 1,
        source: HomeBackupSource {
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            runtime_generation: 1,
            runtime_version: "fixture-image".into(),
            boot_id: "fixture-boot".into(),
        },
        cut: HomeBackupCut {
            requested_at: "2026-11-16T00:00:00Z".into(),
            source_creation_time: Some("2026-11-16T00:01:00Z".into()),
            ready_at: Some("2026-11-16T00:02:00Z".into()),
        },
        storage: HomeBackupStorage {
            snapshot_name: "capture-1".into(),
            snapshot_class: "retain-fixture".into(),
            source_reference: Some("retained-copy".into()),
            restore_size_bytes: Some(1),
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: Some("key-version-fixture".into()),
            auth_key_ids: vec!["auth-version-fixture".into()],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Daily,
            expires_at: "2026-12-16T00:00:00Z".into(),
        },
        state: HomeBackupState::Expiring,
        restore_pins: 0,
        lease: Some(HomeBackupLease {
            holder: HOLDER.into(),
            token: lease_token("hb-sandbox-fixture-1", HOLDER, 4, "claim-backup-expiry"),
            fence: 4,
            expires_at: UNTIL.into(),
        }),
        next_fence: 5,
        revision: 7,
        failure: None,
        erasure: None,
    }
}

fn absence() -> HomeBackupDeletionObservation {
    HomeBackupDeletionObservation {
        snapshot_name: "capture-1".into(),
        source_reference: Some("retained-copy".into()),
        absent: true,
        observed_at: NOW.into(),
        receipt: "independent-absence-fixture".into(),
    }
}

#[test]
fn a_claim_needs_two_canonical_times() {
    assert_eq!(check_claim_times(NOW, UNTIL), Ok(()));
    for (now, until) in [("yesterday", UNTIL), (NOW, "tomorrow"), ("", "")] {
        assert_eq!(
            check_claim_times(now, until),
            Err(HomeBackupError::Invalid("noncanonical timestamp"))
        );
    }
    assert!(home_backup_claim_times_allowed(Some(0), Some(0)));
    assert!(!home_backup_claim_times_allowed(None, Some(0)));
    assert!(!home_backup_claim_times_allowed(Some(0), None));
}

#[test]
fn the_filters_keep_their_exact_documents() {
    let available = doc! {"$and":[
        {"$gt":[date(UNTIL),"$$NOW"]},
        {"$gt":[date(UNTIL),date(NOW)]},
        {"$or":[{"$eq":["$lease",null]},{"$and":[
            {"$lte":[date("$lease.expires_at"),"$$NOW"]},
            {"$lte":[date("$lease.expires_at"),date(NOW)]}
        ]}]}
    ]};
    let claim = doc! {"restore_pins":0,"$expr":available.clone()};
    assert_eq!(claim_filter(NOW, UNTIL), claim);
    let expiry = doc! {"restore_pins":0,"$expr":available,"$or":[
        {"state":"expiring"},
        {"state":{"$in":["ready","failed"]},"$expr":{"$and":[
            {"$lte":[date("$retention.expires_at"),"$$NOW"]},
            {"$lte":[date("$retention.expires_at"),date(NOW)]}
        ]}}
    ]};
    assert_eq!(expiry_filter(NOW, UNTIL), expiry);
}

#[test]
fn a_deletion_needs_its_running_lease_and_evidence() {
    let claimed = expiring();
    let token = claimed.lease.as_ref().unwrap().token.clone();
    let planned = plan_deletion(&claimed, &absence(), NOW).unwrap();
    assert_eq!(
        planned.filter(),
        &doc! {
            "state":"expiring","restore_pins":0,
            "lease.holder":HOLDER,"lease.token":token,"lease.fence":4_i64,
            "$expr":{"$and":[
                {"$gt":[date("$lease.expires_at"),"$$NOW"]},
                {"$gt":[date("$lease.expires_at"),date(NOW)]},
                {"$lte":[date(NOW),"$$NOW"]}
            ]},
            "_id":"hb-sandbox-fixture-1","revision":7_i64,"next_fence":5_i64
        }
    );
    // The database clock is compared with the observation, the caller's clock with the lease.
    let later = "2026-12-20T00:00:30Z";
    let planned = plan_deletion(&claimed, &absence(), later).unwrap();
    assert_eq!(
        planned.filter().get_document("$expr").unwrap(),
        &doc! {"$and":[
            {"$gt":[date("$lease.expires_at"),"$$NOW"]},
            {"$gt":[date("$lease.expires_at"),date(later)]},
            {"$lte":[date(NOW),"$$NOW"]}
        ]}
    );
    let still_there = HomeBackupDeletionObservation {
        absent: false,
        ..absence()
    };
    assert_eq!(
        plan_deletion(&claimed, &still_there, NOW).err(),
        Some(HomeBackupError::Conflict)
    );
    assert_eq!(
        plan_deletion(&claimed, &absence(), UNTIL).err(),
        Some(HomeBackupError::Conflict)
    );
}

#[test]
fn only_an_idle_erasing_schedule_permits_erasure() {
    use HomeBackupScheduleState::{Active, Closed, Erasing, Restoring, Retiring};
    assert!(home_backup_erasure_parent_allowed(Erasing, false, false));
    assert!(!home_backup_erasure_parent_allowed(Erasing, true, false));
    assert!(!home_backup_erasure_parent_allowed(Erasing, false, true));
    for state in [Active, Retiring, Restoring, Closed] {
        assert!(!home_backup_erasure_parent_allowed(state, false, false));
    }
}

#[test]
fn a_lease_token_replays_only_at_the_same_claim() {
    let action = "claim-backup-expiry";
    let token = lease_token("backup-one", "worker-one", 1, action);
    assert!(uuid::Uuid::parse_str(&token).is_ok());
    assert_eq!(token, lease_token("backup-one", "worker-one", 1, action));
    for changed in [
        lease_token("backup-two", "worker-one", 1, action),
        lease_token("backup-one", "worker-two", 1, action),
        lease_token("backup-one", "worker-one", 2, action),
        lease_token("backup-one", "worker-one", 1, "claim-backup-capture"),
    ] {
        assert_ne!(token, changed);
    }
}
