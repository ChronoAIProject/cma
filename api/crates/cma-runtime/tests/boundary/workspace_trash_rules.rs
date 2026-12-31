use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::workspace_trash_rules::*;

#[test]
fn reclaim_plan_contract() {
    use ReclaimPreparation::*;
    assert!(historical_parent_observed(Some(7)));
    assert!(!historical_parent_observed::<usize>(None));
    assert_eq!(
        reclaim_preparation(ReclaimPermit::AuthorizeThenIsolate),
        Ok([AuthorizeOriginal, IsolateAndAuthorize, SavePermit]),
    );
    assert_eq!(
        reclaim_preparation(ReclaimPermit::Isolate),
        Ok([Skip, IsolateAndAuthorize, SavePermit]),
    );
    assert_eq!(
        reclaim_preparation(ReclaimPermit::AuthorizeIsolated),
        Ok([AuthorizeOriginal, Skip, SavePermit]),
    );
    assert_eq!(
        reclaim_preparation(ReclaimPermit::Retain),
        Ok([Skip, Skip, Skip]),
    );
    assert_eq!(reclaim_preparation(ReclaimPermit::Refuse), Err(()));
}

#[test]
fn trash_name_contract() {
    assert_eq!(
        trash_entry(b".publish-x", true),
        TrashEntry::RecoverSharedMove
    );
    assert_eq!(trash_entry(b".sweep-x", false), TrashEntry::InspectPermit);
    assert_eq!(trash_entry(b".shared-x", true), TrashEntry::Hold);
    assert_eq!(trash_entry(b".predecessor-x", false), TrashEntry::Hold);
    assert_eq!(trash_entry(b".predecessor-x", true), TrashEntry::Historical);
    assert_eq!(trash_entry(b"~reclaim-x", false), TrashEntry::Isolated);
    assert_eq!(trash_entry(b"ready-x", true), TrashEntry::Ready);
    assert_eq!(trash_entry_name_offset(TrashEntry::Ready), Some(0));
    assert_eq!(trash_entry_name_offset(TrashEntry::Historical), Some(1));
    assert_eq!(trash_entry_name_offset(TrashEntry::Isolated), Some(9));
    assert_eq!(trash_entry_name_offset(TrashEntry::InspectPermit), None);
    assert!(isolated_trash_name(b"~reclaim-"));
    assert!(isolated_trash_name(b"~reclaim-abc"));
    assert!(!isolated_trash_name(b"~reclaim-abc/"));
    assert!(!isolated_trash_name(b"new/~reclaim-abc"));
    assert!(trash_digest_valid(
        b"0123456789aBcDeF0123456789aBcDeF0123456789aBcDeF0123456789aBcDeF"
    ));
    assert!(!trash_digest_valid(
        b"0123456789aBcDeF0123456789aBcDeF0123456789aBcDeF0123456789aBcDe"
    ));
    assert!(!trash_digest_valid(
        b"0123456789aBcDeF0123456789aBcDeF0123456789aBcDeF0123456789aBcDeG"
    ));
}

#[test]
fn reclaim_permit_contract() {
    assert!(workspace_trash_inventory_owner(
        TrashInventoryLocation::Temporary,
        b"a",
        b"a"
    ));
    assert!(!workspace_trash_inventory_owner(
        TrashInventoryLocation::Temporary,
        b"a",
        b"b"
    ));
    assert!(matches!(
        trash_permit_inspection(None),
        TrashPermitInspection::Keep
    ));
    assert!(matches!(
        trash_permit_inspection(Some("~reclaim-entry")),
        TrashPermitInspection::Inspect("~reclaim-entry")
    ));
    assert!(matches!(
        trash_permit_inspection(Some("~reclaim-entry/a")),
        TrashPermitInspection::Refuse
    ));
    assert_eq!(
        trash_permit_cleanup(IsolatedPathObservation::Present),
        TrashPermitCleanup::Retain
    );
    assert_eq!(
        trash_permit_cleanup(IsolatedPathObservation::Absent),
        TrashPermitCleanup::Remove
    );
    assert_eq!(
        trash_isolation_target(TrashEntry::Isolated),
        TrashIsolationTarget::Existing
    );
    assert_eq!(
        trash_isolation_target(TrashEntry::Ready),
        TrashIsolationTarget::Derived
    );
    assert_eq!(
        trash_isolation_target(TrashEntry::Hold),
        TrashIsolationTarget::Refuse
    );
    assert!(matches!(
        trash_historical_source(Some(7u64)),
        TrashHistoricalSource::SyncParent(7)
    ));
    assert!(matches!(
        trash_historical_source::<u64>(None),
        TrashHistoricalSource::Keep
    ));
    let isolated = b"~reclaim-record";
    assert_eq!(
        reclaim_permit(TrashEntry::Isolated, Some(isolated), isolated),
        ReclaimPermit::Retain
    );
    assert_eq!(
        reclaim_permit(TrashEntry::Isolated, Some(b"other"), isolated),
        ReclaimPermit::Refuse
    );
    assert_eq!(
        reclaim_permit(TrashEntry::Ready, Some(isolated), isolated),
        ReclaimPermit::Refuse
    );
    assert_eq!(
        reclaim_permit(TrashEntry::Ready, None, isolated),
        ReclaimPermit::AuthorizeThenIsolate
    );
    assert_eq!(
        reclaim_permit(TrashEntry::Historical, None, isolated),
        ReclaimPermit::Isolate
    );
    assert_eq!(
        reclaim_permit(TrashEntry::Isolated, None, isolated),
        ReclaimPermit::AuthorizeIsolated
    );
    assert!(saved_trash_name_matches(Some(isolated), isolated));
    assert!(!saved_trash_name_matches(Some(b"other"), isolated));
    assert!(!saved_trash_name_matches(None, isolated));
    let bound = [
        PathPart::Root,
        PathPart::Normal(b"trash"),
        PathPart::Normal(b".sweep-id"),
    ];
    let foreign = [
        PathPart::Root,
        PathPart::Normal(b"other"),
        PathPart::Normal(b".sweep-id"),
    ];
    assert!(trash_permit_path_matches(&bound, &bound));
    assert!(!trash_permit_path_matches(&bound, &foreign));
    assert!(!trash_permit_path_matches(&bound, &bound[..2]));
    assert_eq!(trash_authority(true, false), TrashAuthority::Qualified);
    assert_eq!(trash_authority(true, true), TrashAuthority::Qualified);
    assert_eq!(
        trash_authority(false, true),
        TrashAuthority::ObserveHistorical
    );
    assert_eq!(trash_authority(false, false), TrashAuthority::Refuse);
}

#[test]
fn trash_identity_contract() {
    assert!(trash_directory_identity(true, (1, 2), (1, 2)));
    assert!(!trash_directory_identity(false, (1, 2), (1, 2)));
    assert!(!trash_directory_identity(true, (2, 2), (1, 2)));
    assert!(!trash_directory_identity(true, (1, 3), (1, 2)));
    assert!(trash_mount_identity(8, 8));
    assert!(!trash_mount_identity(8, 9));
}

#[test]
fn trash_filename_splits_rightmost_separator_and_keeps_log_operation() {
    use cma_runtime::workspace_trash_rules::{trash_last_separator, trash_log_operation};

    assert_eq!(trash_last_separator("α-old-e-1".as_bytes()), Some(8));
    assert_eq!(trash_last_separator(b"no_separator"), None);
    assert_eq!(trash_last_separator(b"--"), Some(1));
    let workspace = format!("workspace-{}-old-operation", "a".repeat(64));
    assert_eq!(&workspace[trash_log_operation(workspace.as_bytes())..], "old-operation");
    let artifact = "~artifact-old-operation";
    assert_eq!(&artifact[trash_log_operation(artifact.as_bytes())..], "old-operation");
    let malformed = format!("workspace-{}-{}-op", "a".repeat(31), "a".repeat(32));
    assert_eq!(trash_log_operation(malformed.as_bytes()), 0);
}

#[test]
fn trash_sweep_contract() {
    assert!(trash_sweep_has_budget(7, 8));
    assert!(!trash_sweep_has_budget(8, 8));
    assert!(!trash_sweep_has_budget(0, 0));
    assert_eq!(trash_sweep_count(1, 3, true), 2);
    assert_eq!(trash_sweep_count(1, 3, false), 1);
    assert!(!trash_sweeper_stops(Ok::<(), u8>(()), false));
    assert!(trash_sweeper_stops(Ok::<(), u8>(()), true));
    assert!(trash_sweeper_stops(Err(7u8), false));
}

#[test]
fn trash_reclaim_effect_contract() {
    use TrashReclaimEffect::*;
    assert_eq!(trash_cleanup_component(Some("α-operation")), Ok("α-operation"));
    assert_eq!(trash_cleanup_component(None), Err(()));
    assert_eq!(
        trash_reclaim_effects("root", "isolated", "permit", (7, 9), 5),
        [
            SyncPermitParent("root"),
            ValidateTree("isolated", 7, 5),
            RecheckEntry("isolated", 7, 9, 5),
            RemoveTree("isolated"),
            RemovePermit("permit"),
        ]
    );
}
