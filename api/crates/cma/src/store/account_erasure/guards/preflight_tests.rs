use super::preflight_rules::{billing_reads, BillingReads};

#[test]
fn billing_reads_only_visit_linked_sandboxes_before_usage() {
    use BillingReads::{LinkedThenUsage, Skip, Usage};

    assert!(matches!(billing_reads(true, false), Skip));
    assert!(matches!(billing_reads(true, true), Skip));
    assert!(matches!(billing_reads(false, true), Usage));
    assert!(matches!(billing_reads(false, false), LinkedThenUsage));
}

#[test]
fn the_archive_hold_precedes_physical_residue_and_waiting() {
    use super::preflight_rules::{sandbox_preflight, SandboxPreflight};
    use SandboxPreflight::{ArchiveHold, InspectLease, PhysicalHold};
    assert!(matches!(sandbox_preflight(true, true, true), ArchiveHold));
    assert!(matches!(sandbox_preflight(false, true, true), PhysicalHold));
    assert!(matches!(
        sandbox_preflight(false, false, true),
        InspectLease { waiting: true }
    ));
    assert!(matches!(
        sandbox_preflight(false, false, false),
        InspectLease { waiting: false }
    ));
}

#[test]
fn only_a_legacy_sandbox_reads_unsealed_credentials() {
    use super::preflight_rules::{legacy_credentials, LegacyCredentialProbe};
    assert!(matches!(
        legacy_credentials(false),
        LegacyCredentialProbe::Read
    ));
    assert!(matches!(
        legacy_credentials(true),
        LegacyCredentialProbe::Skip
    ));
}

#[test]
fn selects_each_unrecorded_legacy_key() {
    use super::preflight_rules::select_legacy_keys;
    let retained = ["seen".to_owned()];
    assert_eq!(
        select_legacy_keys(Some("Seen"), Some("pending"), &["seen", "last"], &retained),
        [Some("Seen"), Some("pending"), None, Some("last")],
    );
    assert_eq!(
        select_legacy_keys(None, Some("only-new"), &[], &retained),
        [None, Some("only-new")],
    );
    assert_eq!(select_legacy_keys(None, None, &[], &[]), [None, None]);
}

#[test]
fn only_a_ready_sandbox_can_keep_its_exact_claim_filter() {
    use super::preflight_rules::{sandbox_delete_filter, SandboxDeleteFilter};
    use SandboxDeleteFilter::{Hold, RequireClaim, RequireUnclaimed};
    assert!(matches!(sandbox_delete_filter(true, Some(6)), Hold));
    assert!(matches!(
        sandbox_delete_filter(false, Some(6)),
        RequireClaim(6)
    ));
    assert!(matches!(
        sandbox_delete_filter::<u64>(false, None),
        RequireUnclaimed
    ));
}

#[test]
fn existing_preflight_work_survives_a_later_clear_observation() {
    use super::preflight_rules::{preflight_progress, PreflightObservation::*};
    for observations in [
        [SandboxUnfinished(true), PendingKeys(0), OwnerSettled(true)],
        [
            SandboxUnfinished(false),
            PendingKeys(0),
            OwnerSettled(false),
        ],
        [SandboxUnfinished(false), PendingKeys(1), OwnerSettled(true)],
    ] {
        let result = preflight_progress(false, false, &observations);
        assert!(result.waiting && result.has_more);
    }
    let empty = preflight_progress(false, false, &[]);
    assert!(!empty.waiting && !empty.has_more);
    let prior = preflight_progress(true, false, &[]);
    assert!(prior.waiting && prior.has_more);
    let continuation = preflight_progress(false, true, &[OwnerSettled(true)]);
    assert!(!continuation.waiting && continuation.has_more);
}

#[test]
fn pending_key_append_preserves_prior_order() {
    use super::preflight_rules::append_pending_keys;
    let mut retained = vec!["prior".to_owned()];
    append_pending_keys(&mut retained, &["first".to_owned(), "second".to_owned()]);
    assert_eq!(retained, ["prior", "first", "second"]);
}
