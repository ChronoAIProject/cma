use super::batch_rules::{abort_removal, confirmed_removal, row_membership, RowMembership};
use cma_kit_mongo::transactions::CommitResolution;

#[test]
fn protection_is_bypassed_only_for_personally_authored_rows() {
    use RowMembership::{Excluded, Included, ReadSelector};
    for collection in ["agent_message_feedback", "agent_suggestions"] {
        assert!(matches!(
            row_membership(collection, true, true, None),
            ReadSelector
        ));
        assert!(matches!(
            row_membership(collection, true, true, Some(true)),
            Included
        ));
        assert!(matches!(
            row_membership(collection, true, true, Some(false)),
            Excluded
        ));
        assert!(matches!(
            row_membership(collection, false, true, Some(true)),
            Excluded
        ));
    }
    assert!(matches!(
        row_membership("agents", true, true, Some(true)),
        Excluded
    ));
    assert!(matches!(
        row_membership("agents", false, false, Some(true)),
        Included
    ));
}

#[test]
fn companion_erasure_publishes_only_the_acknowledged_delete_count() {
    use CommitResolution::{Committed, Failed, Retry, Unknown};
    assert_eq!(confirmed_removal::<(), _>(Committed, 9), Some(9));
    assert_eq!(confirmed_removal::<(), _>(Committed, 0), Some(0));
    assert_eq!(confirmed_removal(Unknown(()), 9), None);
    assert_eq!(confirmed_removal(Retry(()), 9), None);
    assert_eq!(confirmed_removal(Failed(()), 9), None);
}

#[test]
fn an_identity_update_uses_only_the_fresh_row_and_preserves_its_count() {
    use super::batch_rules::{redaction_input, Redaction, RedactionInput};
    use RedactionInput::{ReadFresh, Stop, Use};
    assert!(matches!(
        redaction_input(Redaction::Updated, 1, None),
        ReadFresh
    ));
    assert!(matches!(
        redaction_input(Redaction::Updated, 1, Some(None)),
        Stop
    ));
    assert!(matches!(
        redaction_input(Redaction::Updated, 1, Some(Some(2))),
        Use {
            row: 2,
            already_counted: true
        }
    ));
    assert!(matches!(
        redaction_input(Redaction::Conflict, 1, Some(Some(2))),
        Stop
    ));
    assert!(matches!(redaction_input(Redaction::Waiting, 1, None), Stop));
    assert!(matches!(
        redaction_input(Redaction::Unchanged, 1, Some(Some(2))),
        Use {
            row: 1,
            already_counted: false
        }
    ));
}

#[test]
fn only_the_six_profile_collections_use_the_profile_route() {
    use super::batch_rules::redact_as_profile;
    for collection in [
        "agent_profiles",
        "workspace_profiles",
        "sandbox_profiles",
        "agent_profile_revisions",
        "workspace_profile_revisions",
        "sandbox_profile_revisions",
    ] {
        assert!(redact_as_profile(collection), "{collection}");
    }
    assert!(!redact_as_profile("agent_profile_revision"));
    assert!(!redact_as_profile("agent_log"));
}

#[test]
fn redaction_counts_once_and_carries_each_retry_and_drain_result() {
    use super::batch_rules::{redaction_effect, Redaction, RedactionEffect};
    use RedactionEffect::{CountDeleted, CountRedacted, None, RestartDrain, Retry, Wait};
    assert!(matches!(
        redaction_effect(Redaction::Updated, false),
        CountRedacted
    ));
    assert!(matches!(redaction_effect(Redaction::Updated, true), None));
    assert!(matches!(
        redaction_effect(Redaction::Unchanged, false),
        None
    ));
    assert!(matches!(
        redaction_effect(Redaction::Deleted, true),
        CountDeleted
    ));
    assert!(matches!(
        redaction_effect(Redaction::Conflict, false),
        Retry
    ));
    assert!(matches!(redaction_effect(Redaction::Waiting, false), Wait));
    assert!(matches!(
        redaction_effect(Redaction::DrainRequired, true),
        RestartDrain
    ));
}

#[test]
fn the_removal_route_selects_each_exact_filter_and_side_effect() {
    use super::batch_rules::{removal_route, RemovalFilter, RemovalWrite};

    for (collection, filter) in [
        ("agent_read_observers_v1", RemovalFilter::UnretainedObserver),
        ("sandboxes", RemovalFilter::Sandbox),
        ("sandbox_usage_events", RemovalFilter::Usage),
        ("sandbox_billing_state", RemovalFilter::Billing),
        ("agent_log", RemovalFilter::Identifiers),
    ] {
        assert_eq!(
            std::mem::discriminant(&removal_route(collection, false, false).filter),
            std::mem::discriminant(&filter),
            "{collection}"
        );
    }
    assert!(matches!(
        removal_route("sandboxes", false, false).write,
        RemovalWrite::Sandbox
    ));
    assert!(matches!(
        removal_route("agent_log", false, false).write,
        RemovalWrite::SourceLog
    ));
    assert!(matches!(
        removal_route("guild_shares", false, false).write,
        RemovalWrite::GuildShare
    ));
    assert!(matches!(
        removal_route("users", true, false).write,
        RemovalWrite::RetainConsents
    ));
    assert!(matches!(
        removal_route("users", false, false).write,
        RemovalWrite::Many
    ));
    assert!(matches!(
        removal_route("users", true, true).write,
        RemovalWrite::Noop
    ));
    assert!(removal_route("sandbox_usage_report_rows", true, false).invalidate_reports);
    assert!(removal_route("sandbox_usage_report_charts", true, false).invalidate_reports);
    assert!(!removal_route("sandbox_usage_report_jobs", true, false).invalidate_reports);
}

#[test]
fn a_short_or_long_delete_checks_remaining_rows_and_only_counts_its_actual_result() {
    use super::batch_rules::removed_page;
    let exact = removed_page(4, 4, None);
    assert_eq!(exact.count, Some(4));
    assert!(!exact.read_remaining);
    for (removed, count) in [(0, None), (3, Some(3)), (5, Some(5))] {
        let unchecked = removed_page(removed, 4, None);
        assert_eq!(unchecked.count, count);
        assert!(unchecked.read_remaining);
        assert!(!unchecked.retry);
        assert!(!removed_page(removed, 4, Some(0)).retry);
        assert!(removed_page(removed, 4, Some(1)).retry);
    }
}

#[test]
fn a_remaining_hold_uses_only_its_attributed_owner() {
    use super::batch_rules::{remaining_row, RemainingRow};
    use RemainingRow::{Block, Continue, ReadOwner};
    assert!(matches!(
        remaining_row(None::<u64>, Some(Some("other"))),
        Continue
    ));
    assert!(matches!(
        remaining_row::<_, &str>(Some(7), None),
        ReadOwner(7)
    ));
    assert!(matches!(
        remaining_row::<_, &str>(Some(7), Some(None)),
        Continue
    ));
    assert!(matches!(
        remaining_row(Some(7), Some(Some("owner"))),
        Block {
            owner: "owner",
            reason: 7
        }
    ));
}

#[test]
fn execution_removal_preserves_the_staging_and_commit_results() {
    use cma_kit_mongo::transactions::CommitResolution::*;

    let counts = std::collections::BTreeMap::from([("effects", 4_u64), ("members", 7)]);
    assert!(abort_removal(&Err::<(), _>("staging error")));
    assert!(!abort_removal(&Ok::<_, &str>(&counts)));
    assert_eq!(
        confirmed_removal::<(), _>(Committed, &counts),
        Some(&counts)
    );
    assert_eq!(confirmed_removal(Unknown(()), &counts), None);
}
