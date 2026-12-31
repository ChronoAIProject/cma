use cma_core_store::home_backups::retirement_rules::{
    home_backup_retirement_home_matches, home_backup_retirement_seed_allowed,
    HomeBackupRetirementHome, HomeBackupRetirementSeed,
};

#[test]
fn retirement_seed_must_be_pristine() {
    let seed = HomeBackupRetirementSeed {
        active: true,
        revision: 1,
        next_fence: 1,
        has_lease: false,
        has_in_flight: false,
        has_last_ready_at: false,
        has_last_ready_backup_id: false,
    };
    assert!(home_backup_retirement_seed_allowed(seed));
    for candidate in [
        HomeBackupRetirementSeed {
            active: false,
            ..seed
        },
        HomeBackupRetirementSeed {
            revision: 2,
            ..seed
        },
        HomeBackupRetirementSeed {
            next_fence: 2,
            ..seed
        },
        HomeBackupRetirementSeed {
            has_lease: true,
            ..seed
        },
        HomeBackupRetirementSeed {
            has_in_flight: true,
            ..seed
        },
        HomeBackupRetirementSeed {
            has_last_ready_at: true,
            ..seed
        },
        HomeBackupRetirementSeed {
            has_last_ready_backup_id: true,
            ..seed
        },
    ] {
        assert!(!home_backup_retirement_seed_allowed(candidate));
    }
}

#[test]
fn retirement_requires_the_same_retained_home() {
    let home = HomeBackupRetirementHome {
        mode: "native_vct_empty_v1",
        source_id: "volume-fixture",
        identity: "home-fixture",
        reference: Some("original-reference"),
    };
    assert!(home_backup_retirement_home_matches(home, home));
    for candidate in [
        HomeBackupRetirementHome {
            mode: "legacy_snapshot",
            ..home
        },
        HomeBackupRetirementHome {
            source_id: "another-volume",
            ..home
        },
        HomeBackupRetirementHome {
            identity: "another-home",
            ..home
        },
        HomeBackupRetirementHome {
            reference: None,
            ..home
        },
        HomeBackupRetirementHome {
            reference: Some("other-reference"),
            ..home
        },
    ] {
        assert!(!home_backup_retirement_home_matches(candidate, home));
    }
    let legacy = HomeBackupRetirementHome {
        reference: None,
        ..home
    };
    assert!(home_backup_retirement_home_matches(legacy, legacy));
}
