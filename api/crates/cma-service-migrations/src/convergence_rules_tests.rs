use super::*;

#[test]
fn convergence_keeps_the_correct_custody() {
    assert_eq!(
        convergence_action("credential_rotating"),
        ConvergenceAction::KeepActive
    );
    assert_eq!(
        convergence_action("reviving"),
        ConvergenceAction::ReturnPaused
    );
    assert_eq!(
        convergence_action("provisioning"),
        ConvergenceAction::FailProvisioning
    );
    assert_eq!(
        convergence_work(ConvergenceAction::KeepActive),
        ConvergenceWork {
            status: "active",
            clear_operation: false,
            release_owner_slot: false
        },
    );
    assert_eq!(
        convergence_work(ConvergenceAction::ReturnPaused),
        ConvergenceWork {
            status: "paused",
            clear_operation: true,
            release_owner_slot: false
        },
    );
    assert_eq!(
        convergence_work(ConvergenceAction::FailProvisioning),
        ConvergenceWork {
            status: "failed",
            clear_operation: true,
            release_owner_slot: true
        },
    );
    assert_eq!(suspended_runtime(Some(&3), false), None);
    assert_eq!(suspended_runtime(Some(&3), true), Some(&3));
    assert_eq!(suspended_runtime::<u8>(None, true), None);
    assert_eq!(
        paused_recovery_unset(Some(&3)),
        Some("record.lifecycle.home_recovery.resume_pause")
    );
    assert_eq!(paused_recovery_unset::<u8>(None), None);
    assert!(matches!(
        convergence_shard(Some(7)),
        ConvergenceShard::Preserve(7)
    ));
    assert!(matches!(
        convergence_shard::<u8>(None),
        ConvergenceShard::DeriveFromId
    ));
}

#[test]
fn convergence_rejects_wrong_identity_and_counts() {
    assert!(convergence_identity("id", "owner", "id", "owner"));
    assert!(!convergence_identity("id", "owner", "id", "other"));
    assert!(!convergence_identity("id", "owner", "other", "owner"));
    assert_eq!(convergence_counters(5, 5, 9), Some((6, 10)));
    assert_eq!(convergence_counters(5, 4, 9), None);
    assert_eq!(convergence_counters(0, 0, 9), None);
    assert_eq!(convergence_counters(5, 5, 0), None);
    assert_eq!(convergence_counters(i64::MAX, i64::MAX, 9), None);
    assert_eq!(convergence_counters(5, 5, i64::MAX), None);
    assert!(!convergence_write_confirmed(0));
    assert!(convergence_write_confirmed(1));
    assert!(!convergence_write_confirmed(2));
}

#[test]
fn convergence_projects_typed_fields() {
    assert_eq!(convergence_nonempty(None), None);
    assert_eq!(convergence_nonempty(Some("")), None);
    assert_eq!(convergence_nonempty(Some(" ")), Some(" "));
    assert_eq!(
        convergence_integer(StoredConvergenceInteger::Narrow(-21)),
        Some(-21)
    );
    assert_eq!(
        convergence_integer(StoredConvergenceInteger::Wide(4_294_967_296)),
        Some(4_294_967_296)
    );
    assert_eq!(convergence_integer(StoredConvergenceInteger::Invalid), None);
    assert_eq!(
        convergence_document(ConvergenceDocument::<u8>::Absent),
        Ok(None)
    );
    assert_eq!(
        convergence_document(ConvergenceDocument::Present(91u8)),
        Ok(Some(91))
    );
    assert_eq!(
        convergence_document(ConvergenceDocument::<u8>::Invalid),
        Err("invalid legacy sandbox record")
    );
}

#[test]
fn no_ready_cutover_with_unfinished_revive() {
    assert!(requires_predecessor_inventory(false));
    assert!(!requires_predecessor_inventory(true));
    assert!(needs_revive_bootstrap(Some("bootstrap"), "bootstrap", true));
    assert!(!needs_revive_bootstrap(Some("other"), "bootstrap", true));
    assert!(needs_revive_bootstrap(None, "bootstrap", false));
    assert!(!needs_revive_bootstrap(None, "bootstrap", true));
    assert!(revive_drained(0));
    assert!(!revive_drained(1));
    assert_eq!(revive_row_identifier(Some(17u8)), Ok(17u8));
    assert_eq!(revive_row_identifier::<u8>(None), Err(()));
}
