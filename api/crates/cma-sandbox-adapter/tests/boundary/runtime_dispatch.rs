use cma_sandbox_adapter::runtime_dispatch_policy::{
    dispatch_marker_matches, pre_dispatch_list, PreDispatchList,
};

#[test]
fn dispatch_inventory_preserves_original_precedence() {
    assert!(matches!(
        pre_dispatch_list(1, None, None),
        PreDispatchList::Conflict
    ));
    assert!(matches!(
        pre_dispatch_list(0, Some("another-page"), Some("81")),
        PreDispatchList::Conflict
    ));
    assert!(matches!(
        pre_dispatch_list(0, None, Some("")),
        PreDispatchList::VersionMissing
    ));
    assert!(matches!(
        pre_dispatch_list(0, Some(""), None),
        PreDispatchList::VersionMissing
    ));
    for cursor in [None, Some("")] {
        assert!(matches!(
            pre_dispatch_list(0, cursor, Some("81")),
            PreDispatchList::Observed("81")
        ));
    }
}

#[test]
fn dispatch_marker_binds_original_operation_and_request() {
    assert!(dispatch_marker_matches(
        "original",
        "original",
        Some("original")
    ));
    assert!(!dispatch_marker_matches("original", "original", None));
    assert!(!dispatch_marker_matches(
        "original",
        "original",
        Some("different")
    ));
    assert!(!dispatch_marker_matches(
        "original",
        "different",
        Some("original")
    ));
    assert!(!dispatch_marker_matches(
        "original",
        "different",
        Some("different")
    ));
}

#[test]
fn allocation_name_preserves_complete_list_and_uid_order() {
    use cma_sandbox_adapter::runtime_dispatch_policy::{
        allocation_name_observation, AllocationNameObservation::*,
    };

    assert!(matches!(
        allocation_name_observation(2, None, Some("original"), "original"),
        Incomplete
    ));
    assert!(matches!(
        allocation_name_observation(0, Some("another-page"), None, "original"),
        Incomplete
    ));
    assert!(matches!(
        allocation_name_observation(0, Some(""), None, "original"),
        Absent
    ));
    assert!(matches!(
        allocation_name_observation(1, None, Some("original"), "original"),
        OriginalPresent
    ));
    assert!(matches!(
        allocation_name_observation(1, None, Some("replacement"), "original"),
        Replaced
    ));
    assert!(matches!(
        allocation_name_observation(1, None, None, "original"),
        Replaced
    ));
}

#[test]
fn owned_pod_inventory_accepts_exact_limit() {
    use cma_sandbox_adapter::runtime_dispatch_policy::owned_pod_count;

    assert_eq!(owned_pod_count(0, 0), Some(0));
    assert_eq!(owned_pod_count(9_999, 1), Some(10_000));
    assert_eq!(owned_pod_count(10_000, 0), Some(10_000));
    assert_eq!(owned_pod_count(10_000, 1), None);
    assert_eq!(owned_pod_count(9_999, 2), None);
    assert_eq!(owned_pod_count(1, usize::MAX), None);
}

#[test]
fn pod_list_rejects_empty_and_changed_version() {
    use cma_sandbox_adapter::runtime_dispatch_policy::{pod_list_version, PodListVersion::*};

    assert!(matches!(pod_list_version(None, None), Missing));
    assert!(matches!(pod_list_version(Some("81"), Some("")), Missing));
    assert!(matches!(pod_list_version(None, Some("81")), Accepted("81")));
    assert!(matches!(
        pod_list_version(Some("81"), Some("81")),
        Accepted("81")
    ));
    assert!(matches!(pod_list_version(Some("81"), Some("82")), Changed));
}

#[test]
fn post_delete_read_preserves_distinct_outcomes() {
    use cma_sandbox_adapter::runtime_dispatch_policy::{runtime_delete_list, RuntimeDeleteList::*};

    assert!(matches!(
        runtime_delete_list(2, None, Some("old"), "old", None),
        Incomplete
    ));
    assert!(matches!(
        runtime_delete_list(1, Some("more"), Some("old"), "old", None),
        Incomplete
    ));
    assert!(matches!(
        runtime_delete_list(1, None, Some("old"), "old", None),
        OriginalPresent
    ));
    assert!(matches!(
        runtime_delete_list(1, None, Some("new"), "old", Some("4")),
        ObservePods("4")
    ));
    assert!(matches!(
        runtime_delete_list(1, None, None, "old", Some("4")),
        ObservePods("4")
    ));
    assert!(matches!(
        runtime_delete_list(0, None, None, "old", Some("")),
        VersionMissing
    ));
}

#[test]
fn late_original_pod_owner_keeps_the_allocation_live() {
    use cma_sandbox_adapter::runtime_dispatch_policy::contains_original_pod_owner;

    assert!(contains_original_pod_owner(
        ["other", "original"].into_iter(),
        "original"
    ));
    assert!(!contains_original_pod_owner(
        ["other", "rebound"].into_iter(),
        "original"
    ));
    assert!(!contains_original_pod_owner([].into_iter(), "original"));
}

#[test]
fn allocation_scope_checks_original_coordinates_and_selector() {
    use cma_sandbox_adapter::runtime_dispatch_policy::allocation_scope_matches;

    let at_limit = "a".repeat(253);
    let over_limit = "a".repeat(254);
    for (name, expected) in [
        ("agent.a-2", true),
        (&at_limit, true),
        (&over_limit, false),
        ("agent,2", false),
        ("agent=A", false),
        ("agent/A", false),
        ("ä", false),
        ("A", false),
    ] {
        assert_eq!(
            allocation_scope_matches(Some("scope"), "scope", ("ns", "ns"), name, name),
            expected
        );
    }
    assert!(!allocation_scope_matches(
        Some("other"),
        "scope",
        ("ns", "ns"),
        "a",
        "a"
    ));
    assert!(!allocation_scope_matches(
        None,
        "scope",
        ("ns", "ns"),
        "a",
        "a"
    ));
    assert!(!allocation_scope_matches(
        Some("scope"),
        "scope",
        ("other", "ns"),
        "a",
        "a"
    ));
    assert!(!allocation_scope_matches(
        Some("scope"),
        "scope",
        ("ns", "ns"),
        "b",
        "a"
    ));
}

#[test]
fn bound_runtime_matches_all_original_incarnation_fields() {
    use cma_sandbox_adapter::runtime_dispatch_policy::{
        bound_runtime_incarnation_matches, RetainedIncarnation,
    };

    let original = || RetainedIncarnation {
        scope: "scope",
        namespace: "ns",
        name: "runtime",
        uid: "uid",
        generation: 2,
        identity_digest: "digest",
    };
    assert!(bound_runtime_incarnation_matches(original(), original()));
    for changed in [
        RetainedIncarnation {
            scope: "other",
            ..original()
        },
        RetainedIncarnation {
            namespace: "other",
            ..original()
        },
        RetainedIncarnation {
            name: "other",
            ..original()
        },
        RetainedIncarnation {
            uid: "other",
            ..original()
        },
        RetainedIncarnation {
            generation: 3,
            ..original()
        },
        RetainedIncarnation {
            identity_digest: "other",
            ..original()
        },
    ] {
        assert!(!bound_runtime_incarnation_matches(changed, original()));
    }
}

#[test]
fn dispatch_metadata_requires_every_exact_value() {
    use cma_sandbox_adapter::runtime_dispatch_policy::dispatch_metadata_matches;
    assert!(dispatch_metadata_matches(std::iter::empty()));
    assert!(dispatch_metadata_matches(
        [("one", Some("one")), ("", Some(""))].into_iter()
    ));
    assert!(!dispatch_metadata_matches(
        [("one", Some("one")), ("two", Some("other"))].into_iter()
    ));
    assert!(!dispatch_metadata_matches(
        [("one", Some("one")), ("two", None)].into_iter()
    ));
}

#[test]
fn strict_allocation_absence_requires_a_nonzero_identifier() {
    use cma_sandbox_adapter::runtime_dispatch_policy::allocation_absence_version_allowed;
    for valid in ["23", "012", "version with spaces", &"x".repeat(512)] {
        assert!(allocation_absence_version_allowed(valid));
    }
    for invalid in ["0", "", " 23", "23 ", "23\u{7f}", &"x".repeat(513)] {
        assert!(!allocation_absence_version_allowed(invalid));
    }
}
