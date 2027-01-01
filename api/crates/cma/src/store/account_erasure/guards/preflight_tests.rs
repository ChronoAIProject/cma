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
    assert!(matches!(
        sandbox_preflight(false, true, true, true),
        ArchiveHold
    ));
    assert!(matches!(
        sandbox_preflight(false, false, true, true),
        PhysicalHold
    ));
    assert!(matches!(
        sandbox_preflight(false, false, false, true),
        InspectLease { waiting: true }
    ));
    assert!(matches!(
        sandbox_preflight(false, false, false, false),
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
fn each_retained_legacy_key_suppresses_only_that_exact_candidate() {
    use super::preflight_rules::missing_legacy_key;
    let retained = ["first".to_owned(), "last".to_owned()];
    assert!(missing_legacy_key("First", &retained));
    assert!(!missing_legacy_key("first", &retained));
    assert!(!missing_legacy_key("last", &retained));
    assert!(missing_legacy_key("last", &[]));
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
    use super::preflight_rules::{preflight_progress, sandbox_preflight, SandboxPreflight};
    assert!(matches!(
        sandbox_preflight(true, false, false, false),
        SandboxPreflight::InspectLease { waiting: true }
    ));
    for result in [
        preflight_progress(true, false, &[], Some(true)),
        preflight_progress(false, false, &[String::from("pending")], None),
        preflight_progress(false, false, &[], Some(false)),
    ] {
        assert!(result.waiting && result.has_more);
    }
    let clear = preflight_progress(false, true, &[], Some(true));
    assert!(!clear.waiting && clear.has_more);
}

#[test]
fn pending_key_append_preserves_prior_order() {
    use super::preflight_rules::append_pending_keys;
    let mut retained = vec!["prior".to_owned()];
    append_pending_keys(&mut retained, &["first".to_owned(), "second".to_owned()]);
    assert_eq!(retained, ["prior", "first", "second"]);
}
