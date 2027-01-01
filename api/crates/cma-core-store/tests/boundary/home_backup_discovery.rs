use cma_core_store::home_backups::discovery::{home_mode_name, page_filter, ready_filter};
use cma_core_store::home_backups::discovery_rules::*;
use cma_core_store::home_backups::retirement_rules::HomeBackupRetirementHome;
use cma_sandbox_domain::home_backup::{
    HomeBackupHome, HomeBackupSchedule, HomeBackupScheduleState,
};
use cma_sandbox_domain::status::SandboxStatus;
use layer3_adapter::HomeVolumeMode;
use mongodb::bson::{doc, Document};

const NOW: &str = "2027-01-01T00:00:00Z";

fn schedule() -> HomeBackupSchedule {
    HomeBackupSchedule {
        id: "sbx_one".into(),
        home: HomeBackupHome {
            mode: "native_vct_empty_v1".into(),
            home_source_id: "volume-one".into(),
            home_identity: "identity-one".into(),
            source_reference: Some("home-one".into()),
        },
        state: HomeBackupScheduleState::Active,
        next_due_at: NOW.into(),
        last_ready_at: None,
        last_ready_backup_id: None,
        lease: None,
        next_fence: 1,
        in_flight: None,
        revision: 1,
    }
}

#[test]
fn the_queries_keep_their_exact_documents() {
    assert_eq!(page_filter(None), Document::new());
    assert_eq!(
        page_filter(Some("sbx_one")),
        doc! {"_id": {"$gt": "sbx_one"}}
    );
    assert_eq!(
        ready_filter(&schedule(), home_backup_retained(NOW)),
        doc! {
            "sandbox_id": "sbx_one",
            "state": "ready",
            "source.pvc_uid": "volume-one",
            "source.home_identity": "identity-one",
            "$expr": {"$gt": [
                {"$dateFromString": {"dateString": "$retention.expires_at", "onError": null, "onNull": null}},
                {"$dateFromString": {"dateString": NOW}},
            ]},
        }
    );
}

#[test]
fn every_home_mode_keeps_its_stored_name() {
    for (mode, name) in [
        (HomeVolumeMode::LegacySnapshot, "legacy_snapshot"),
        (HomeVolumeMode::NativeVctEmptyV1, "native_vct_empty_v1"),
        (
            HomeVolumeMode::NativeVctFullHomeV2,
            "native_vct_full_home_v2",
        ),
    ] {
        assert_eq!(home_mode_name(mode), name);
        assert_eq!(serde_json::to_value(mode).unwrap(), name);
    }
}

#[test]
fn a_page_asks_for_one_row_up_to_the_maximum() {
    assert!(!home_backup_discovery_page_allowed(0, 200));
    assert!(home_backup_discovery_page_allowed(1, 200));
    assert!(home_backup_discovery_page_allowed(200, 200));
    assert!(!home_backup_discovery_page_allowed(201, 200));
}

#[test]
fn one_row_beyond_the_page_is_read() {
    assert_eq!(home_backup_discovery_read_limit(1), 2);
    assert_eq!(home_backup_discovery_read_limit(200), 201);
}

#[test]
fn only_the_extra_row_continues_the_discovery() {
    let rows = |read, limit| {
        let rows = home_backup_discovery_rows(read, limit);
        (rows.kept, rows.continues)
    };
    assert_eq!(rows(0, 2), (0, false));
    assert_eq!(rows(2, 2), (2, false));
    assert_eq!(rows(3, 2), (2, true));
}

#[test]
fn a_released_or_missing_home_is_not_covered() {
    assert!(home_backup_home_covered(Some(false)));
    assert!(!home_backup_home_covered(Some(true)));
    assert!(!home_backup_home_covered(None));
}

#[test]
fn only_a_native_home_is_scheduled_until_its_sandbox_retires() {
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        let ends = matches!(status, SandboxStatus::Retiring | SandboxStatus::Retired);
        let expected = if ends {
            HomeBackupScheduleStep::Retire
        } else {
            HomeBackupScheduleStep::Ensure
        };
        assert_eq!(home_backup_schedule_step(true, status), expected);
        assert_eq!(
            home_backup_schedule_step(false, status),
            HomeBackupScheduleStep::Observe
        );
    }
}

#[test]
fn a_schedule_of_another_home_is_foreign() {
    let attached = HomeBackupRetirementHome {
        mode: "native_vct_empty_v1",
        source_id: "volume-one",
        identity: "identity-one",
        reference: Some("home-one"),
    };
    let found = |stored| home_backup_stored_schedule(stored, attached);
    assert_eq!(found(None), HomeBackupStoredSchedule::Missing);
    assert_eq!(found(Some(attached)), HomeBackupStoredSchedule::Present);
    for other in [
        HomeBackupRetirementHome {
            mode: "legacy_snapshot",
            ..attached
        },
        HomeBackupRetirementHome {
            source_id: "volume-two",
            ..attached
        },
        HomeBackupRetirementHome {
            identity: "identity-two",
            ..attached
        },
        HomeBackupRetirementHome {
            reference: None,
            ..attached
        },
    ] {
        assert_eq!(found(Some(other)), HomeBackupStoredSchedule::Foreign);
    }
}

#[test]
fn a_ready_backup_counts_while_its_retention_runs() {
    let test = home_backup_retained(NOW);
    assert_eq!(
        (test.operator, test.time, test.clock),
        ("$gt", "$retention.expires_at", Some(NOW))
    );
}
