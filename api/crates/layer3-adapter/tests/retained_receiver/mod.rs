use layer3_adapter::provider::retained_receiver_rules::{exact_owned_pod, replacement_observation};

#[test]
fn inventory_preserves_all_members_or_refuses_the_whole_sample() {
    use layer3_adapter::provider::retained_receiver_rules::{
        retained_pod_inventory, RetainedPodObservation,
    };
    let successor = RetainedPodObservation {
        namespace: Some("space"),
        uid: Some("successor"),
        owners: &["other", "member"],
    };
    let other = RetainedPodObservation {
        namespace: Some("space"),
        uid: Some("other"),
        owners: &[],
    };
    let captured = RetainedPodObservation {
        namespace: Some("space"),
        uid: Some("old"),
        owners: &[],
    };
    assert_eq!(
        retained_pod_inventory(
            &[successor, other, captured],
            "space",
            Some("old"),
            "member"
        ),
        Some(vec!["successor", "old"])
    );
    for damaged in [
        RetainedPodObservation {
            namespace: None,
            ..other
        },
        RetainedPodObservation { uid: None, ..other },
        RetainedPodObservation {
            uid: Some(""),
            ..other
        },
    ] {
        assert_eq!(
            retained_pod_inventory(
                &[successor, damaged, captured],
                "space",
                Some("old"),
                "member"
            ),
            None
        );
    }
}

#[test]
fn verified_status_names_the_running_boot() {
    use layer3_adapter::provider::retained_receiver_rules::retained_runtime_boot;
    assert!(retained_runtime_boot(
        "member", "boot", "member", "boot", true
    ));
    assert!(!retained_runtime_boot(
        "member", "boot", "other", "boot", true
    ));
    assert!(!retained_runtime_boot(
        "member", "boot", "member", "other", true
    ));
    assert!(!retained_runtime_boot(
        "member", "boot", "member", "boot", false
    ));
    assert!(!retained_runtime_boot("member", "", "member", "", true));
}

#[test]
fn capture_keeps_the_same_member_revision_and_pod() {
    use layer3_adapter::provider::retained_receiver_rules::{
        retained_pod_capture, RetainedPodBinding, RetainedRuntimeStatus,
    };
    let status = RetainedRuntimeStatus {
        expected_handle: "handle",
        expected_boot: "boot",
        observed_handle: "handle",
        observed_boot: "boot",
        running: true,
    };
    let pod = RetainedPodBinding {
        sandbox_name: "sandbox",
        sandbox_uid: "member",
        pod_name: "runtime",
        pod_uid: "pod",
        ipv6: false,
        ip_bits: 1,
        runtime_generation: Some(5),
        runtime_container_id: Some("container"),
        runtime_restart_count: Some(0),
    };
    let rev = Some("rev");
    assert!(retained_pod_capture(rev, rev, pod, pod, status));
    for (before, after) in [(None, None), (None, rev), (rev, None), (Some(""), Some("")), (rev, Some("other"))] {
        assert!(!retained_pod_capture(before, after, pod, pod, status));
    }
    for incomplete in [
        RetainedPodBinding { sandbox_uid: "", ..pod },
        RetainedPodBinding { pod_uid: "", ..pod },
    ] {
        assert!(!retained_pod_capture(rev, rev, incomplete, incomplete, status));
    }
    for changed in [
        RetainedPodBinding { sandbox_name: "other", ..pod },
        RetainedPodBinding { sandbox_uid: "other", ..pod },
        RetainedPodBinding { pod_name: "other", ..pod },
        RetainedPodBinding { pod_uid: "other", ..pod },
        RetainedPodBinding { ipv6: true, ..pod },
        RetainedPodBinding { ip_bits: 2, ..pod },
        RetainedPodBinding { runtime_generation: Some(6), ..pod },
        RetainedPodBinding { runtime_generation: None, ..pod },
        RetainedPodBinding { runtime_container_id: Some("other"), ..pod },
        RetainedPodBinding { runtime_container_id: None, ..pod },
        RetainedPodBinding { runtime_restart_count: Some(1), ..pod },
        RetainedPodBinding { runtime_restart_count: None, ..pod },
    ] {
        assert!(!retained_pod_capture(rev, rev, pod, changed, status));
        assert!(!retained_pod_capture(rev, rev, changed, pod, status));
    }
    let legacy = RetainedPodBinding {
        runtime_generation: None,
        runtime_container_id: None,
        runtime_restart_count: None,
        ..pod
    };
    assert!(retained_pod_capture(rev, rev, legacy, legacy, status));
    for invalid in [
        RetainedRuntimeStatus { running: false, ..status },
        RetainedRuntimeStatus { observed_handle: "other", ..status },
        RetainedRuntimeStatus { observed_boot: "other", ..status },
        RetainedRuntimeStatus { expected_boot: "", observed_boot: "", ..status },
    ] {
        assert!(!retained_pod_capture(rev, rev, pod, pod, invalid));
    }
}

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
fn replacement_requires_a_different_pod_on_the_captured_member() {
    use layer3_adapter::provider::retained_receiver_rules::replacement_member;
    assert!(replacement_member("member", "old", "member", "new"));
    assert!(!replacement_member("member", "old", "foreign", "new"));
    assert!(!replacement_member("member", "old", "member", "old"));
}

#[test]
fn replacement_requires_the_same_member_and_pod() {
    use layer3_adapter::provider::retained_receiver_rules::RetainedPodBinding;
    let pod = RetainedPodBinding {
        sandbox_name: "sandbox",
        sandbox_uid: "member",
        pod_name: "runtime",
        pod_uid: "pod",
        ipv6: false,
        ip_bits: 1,
        runtime_generation: Some(5),
        runtime_container_id: Some("container"),
        runtime_restart_count: Some(0),
    };
    assert!(replacement_observation(4, 5, "rev", "rev", pod, pod));
    assert!(!replacement_observation(4, 4, "rev", "rev", pod, pod));
    assert!(!replacement_observation(0, 5, "rev", "rev", pod, pod));
    assert!(!replacement_observation(4, 5, "rev", "other", pod, pod));
    assert!(!replacement_observation(4, 5, "", "", pod, pod));
    for changed in [
        RetainedPodBinding { sandbox_name: "other", ..pod },
        RetainedPodBinding { sandbox_uid: "other", ..pod },
        RetainedPodBinding { pod_name: "other", ..pod },
        RetainedPodBinding { pod_uid: "other", ..pod },
        RetainedPodBinding { ipv6: true, ..pod },
        RetainedPodBinding { ip_bits: 2, ..pod },
        RetainedPodBinding { runtime_generation: Some(6), ..pod },
        RetainedPodBinding { runtime_container_id: None, ..pod },
        RetainedPodBinding { runtime_restart_count: Some(1), ..pod },
    ] {
        assert!(!replacement_observation(4, 5, "rev", "rev", pod, changed));
    }
}

#[test]
fn successor_requires_the_original_runtime_and_home() {
    use layer3_adapter::provider::retained_receiver_rules::{
        retained_successor, RetainedRuntimeIdentity,
    };
    let predecessor = RetainedRuntimeIdentity {
        sandbox: "sandbox",
        runtime: "handle",
        generation: 4,
        boot: "first",
        home: "home",
    };
    let successor = RetainedRuntimeIdentity {
        generation: 5,
        boot: "second",
        ..predecessor
    };
    assert!(retained_successor(predecessor, successor, "pod"));
    for changed in [
        RetainedRuntimeIdentity {
            sandbox: "other",
            ..successor
        },
        RetainedRuntimeIdentity {
            runtime: "other",
            ..successor
        },
        RetainedRuntimeIdentity {
            home: "other",
            ..successor
        },
        RetainedRuntimeIdentity {
            generation: 4,
            ..successor
        },
        RetainedRuntimeIdentity {
            boot: "first",
            ..successor
        },
        RetainedRuntimeIdentity {
            boot: "",
            ..successor
        },
    ] {
        assert!(!retained_successor(predecessor, changed, "pod"));
    }
    assert!(!retained_successor(predecessor, successor, ""));
}
