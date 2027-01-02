use layer3_adapter::provider::retained_receiver_rules::{exact_owned_pod, replacement_observation};

#[test]
fn absence_requires_the_exact_suspended_member() {
    use layer3_adapter::provider::retained_receiver_rules::suspended_predecessor_member;
    let accepts = |uid, home, revision, mode| {
        suspended_predecessor_member("member", "home", "rev", uid, home, revision, mode)
    };
    assert!(accepts(
        Some("member"),
        "home",
        Some("rev"),
        Some("Suspended")
    ));
    assert!(!accepts(
        Some("other"),
        "home",
        Some("rev"),
        Some("Suspended")
    ));
    assert!(!accepts(
        Some("member"),
        "other",
        Some("rev"),
        Some("Suspended")
    ));
    assert!(!accepts(
        Some("member"),
        "home",
        Some("old"),
        Some("Suspended")
    ));
    assert!(!accepts(
        Some("member"),
        "home",
        Some("rev"),
        Some("Running")
    ));
    assert!(!accepts(Some("member"), "home", None, Some("Suspended")));
}

#[test]
fn inventory_counts_a_captured_uid_or_any_member_owner() {
    use layer3_adapter::provider::retained_receiver_rules::{pod_cohort_member, PodCohortMember};
    let classify = |namespace, uid, owners: &[&str]| {
        pod_cohort_member(namespace, "space", uid, Some("old"), "member", owners)
    };
    assert_eq!(
        classify(Some("space"), Some("old"), &[]),
        PodCohortMember::Include
    );
    assert_eq!(
        classify(Some("space"), Some("new"), &["other", "member"]),
        PodCohortMember::Include
    );
    assert_eq!(
        classify(Some("space"), Some("new"), &["other"]),
        PodCohortMember::Ignore
    );
    assert_eq!(
        classify(Some("other"), Some("old"), &[]),
        PodCohortMember::Invalid
    );
    assert_eq!(classify(None, Some("old"), &[]), PodCohortMember::Invalid);
    assert_eq!(
        classify(Some("space"), None, &["member"]),
        PodCohortMember::Invalid
    );
    assert_eq!(
        classify(Some("space"), Some(""), &[]),
        PodCohortMember::Invalid
    );
}

#[test]
fn replacement_requires_a_single_owned_pod() {
    assert!(exact_owned_pod(&[], None));
    assert!(!exact_owned_pod(&["alternate-name-pod"], None));
    assert!(exact_owned_pod(&["successor"], Some("successor")));
    assert!(!exact_owned_pod(&["predecessor"], Some("successor")));
    assert!(!exact_owned_pod(
        &["successor", "predecessor"],
        Some("successor")
    ));
    assert!(!exact_owned_pod(&[], Some("successor")));
}

#[test]
fn replacement_requires_the_same_member_and_pod() {
    assert!(replacement_observation(4, 5, "rev", "rev", "pod", "pod"));
    assert!(!replacement_observation(4, 4, "rev", "rev", "pod", "pod"));
    assert!(!replacement_observation(0, 5, "rev", "rev", "pod", "pod"));
    assert!(!replacement_observation(4, 5, "rev", "other", "pod", "pod"));
    assert!(!replacement_observation(4, 5, "rev", "rev", "pod", "other"));
    assert!(!replacement_observation(4, 5, "", "", "pod", "pod"));
}
