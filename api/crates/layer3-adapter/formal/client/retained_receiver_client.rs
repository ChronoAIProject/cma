use layer3_adapter::provider::retained_receiver_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_owned_pod_cohort() {
    proof { reveal_strlit("successor"); reveal_strlit("old"); }
    let empty: [&str; 0] = [];
    let none = exact_owned_pod(&empty, None);
    assert(none);
    let two = ["successor", "old"];
    let result = exact_owned_pod(&two, Some("successor"));
    assert(!result); // checks owned_pod_cohort_rule with retained_receiver_client::check_owned_pod_cohort in retained_receiver::replacement_requires_a_single_owned_pod
    let wrong = ["old"];
    let rejected = exact_owned_pod(&wrong, Some("successor"));
    assert(!rejected);
}

pub fn check_pod_cohort_member() {
    proof {
        reveal_strlit("old");
        reveal_strlit("member");
        reveal_strlit("other");
        reveal_strlit("space");
    }
    let names = ["other", "member"];
    let captured = pod_cohort_member(Some("space"), "space", Some("old"), Some("old"), "member", &[]);
    let owned = pod_cohort_member(Some("space"), "space", Some("other"), Some("old"), "member", &names);
    let unrelated = pod_cohort_member(Some("space"), "space", Some("other"), Some("old"), "member", &[]);
    let foreign = pod_cohort_member(Some("other"), "space", Some("old"), Some("old"), "member", &[]);
    let invalid = pod_cohort_member(Some("space"), "space", None, None, "member", &names);
    assert(owned is Include && unrelated is Ignore && foreign is Invalid && invalid is Invalid);
    assert(captured is Include); // checks pod_cohort_member_rule with retained_receiver_client::check_pod_cohort_member in retained_receiver::inventory_counts_a_captured_uid_or_any_member_owner
}

pub fn check_retained_pod_inventory() {
    proof {
        reveal_strlit("old"); reveal_strlit("member");
        reveal_strlit("other"); reveal_strlit("space"); reveal_strlit("successor");
        reveal_with_fuel(inventory_prefix, 5);
    }
    let owners = ["other", "member"];
    let successor = RetainedPodObservation {
        namespace: Some("space"), uid: Some("successor"), owners: &owners,
    };
    let foreign = RetainedPodObservation {
        namespace: Some("space"), uid: Some("other"), owners: &[],
    };
    let captured = RetainedPodObservation {
        namespace: Some("space"), uid: Some("old"), owners: &[],
    };
    let inventory = [successor, foreign, captured];
    let observed = retained_pod_inventory(&inventory, "space", Some("old"), "member");
    assert(observed is Some && observed.unwrap()@.len() == 2); // checks retained_pod_inventory_rule with retained_receiver_client::check_retained_pod_inventory in retained_receiver::inventory_preserves_all_members_or_refuses_the_whole_sample
    assert(observed.unwrap()@[0]@ == "successor"@ && observed.unwrap()@[1]@ == "old"@);
    let damaged = RetainedPodObservation { namespace: None, ..foreign };
    let bad = [successor, damaged, captured];
    let refused = retained_pod_inventory(&bad, "space", Some("old"), "member");
    assert(refused is None);
}

pub fn check_retained_successor() {
    proof {
        reveal_strlit("first"); reveal_strlit("second"); reveal_strlit("home");
        reveal_strlit("foreign"); reveal_strlit("pod");
    }
    let first = RetainedRuntimeIdentity { sandbox: "sandbox", runtime: "handle", generation: 4, boot: "first", home: "home" };
    let second = RetainedRuntimeIdentity { generation: 5, boot: "second", ..first };
    let valid = retained_successor(first, second, "pod");
    let moved = retained_successor(first, RetainedRuntimeIdentity { home: "foreign", ..second }, "pod");
    assert(!moved); // checks retained_successor_rule with retained_receiver_client::check_retained_successor in retained_receiver::successor_requires_the_original_runtime_and_home
    let reused = retained_successor(first, RetainedRuntimeIdentity { boot: "first", ..second }, "pod");
    assert(valid && !reused);
}

pub fn check_replacement_member() {
    proof { reveal_strlit("member"); reveal_strlit("foreign"); reveal_strlit("old"); reveal_strlit("new"); }
    let successor = replacement_member("member", "old", "member", "new");
    let wrong_member = replacement_member("member", "old", "foreign", "new");
    let old_pod = replacement_member("member", "old", "member", "old");
    assert(successor && !wrong_member && !old_pod); // checks replacement_member_rule with retained_receiver_client::check_replacement_member in retained_receiver::replacement_requires_a_different_pod_on_the_captured_member
}

pub fn check_replacement_observation() {
    proof { reveal_strlit("rev"); reveal_strlit("pod"); reveal_strlit("other"); }
    let pod = RetainedPodBinding {
        sandbox_name: "pod", sandbox_uid: "pod", pod_name: "pod", pod_uid: "pod",
        ipv6: false, ip_bits: 1, runtime_generation: Some(5),
        runtime_container_id: Some("pod"), runtime_restart_count: Some(0),
    };
    let admitted = replacement_observation(4, 5, "rev", "rev", pod, pod);
    assert(admitted);
    let reused = replacement_observation(4, 4, "rev", "rev", pod, pod);
    let changed_binding = replacement_observation(4, 5, "rev", "rev", pod, RetainedPodBinding { ip_bits: 2, ..pod });
    assert(!reused && !changed_binding); // checks replacement_observation_rule with retained_receiver_client::check_replacement_observation in retained_receiver::replacement_requires_the_same_member_and_pod
    let changed = replacement_observation(4, 5, "rev", "rev", pod, RetainedPodBinding { pod_uid: "other", ..pod });
    assert(!changed);
}

pub fn check_suspended_predecessor_member() {
    proof {
        reveal_strlit("member");
        reveal_strlit("home");
        reveal_strlit("revision");
        reveal_strlit("other");
        reveal_strlit("Suspended");
        reveal_strlit("Running");
    }
    let exact = suspended_predecessor_member(
        "member", "home", "revision", Some("member"), "home", Some("revision"), Some("Suspended"),
    );
    let running = suspended_predecessor_member(
        "member", "home", "revision", Some("member"), "home", Some("revision"), Some("Running"),
    );
    let changed = suspended_predecessor_member(
        "member", "home", "revision", Some("member"), "home", Some("other"), Some("Suspended"),
    );
    assert(!running); // checks suspended_predecessor_member_rule with retained_receiver_client::check_suspended_predecessor_member in retained_receiver::absence_requires_the_exact_suspended_member
    assert(exact && !changed);
}

pub fn check_retained_runtime_boot() {
    proof { reveal_strlit("handle"); reveal_strlit("boot"); reveal_strlit("foreign"); }
    let exact = retained_runtime_boot("handle", "boot", "handle", "boot", true);
    let foreign = retained_runtime_boot("handle", "boot", "handle", "foreign", true);
    let stopped = retained_runtime_boot("handle", "boot", "handle", "boot", false);
    assert(!foreign); // checks retained_runtime_boot_rule with retained_receiver_client::check_retained_runtime_boot in retained_receiver::verified_status_names_the_running_boot
    assert(exact && !stopped);
}

pub fn check_retained_pod_capture() {
    proof {
        reveal_strlit("revision"); reveal_strlit("other"); reveal_strlit("member");
        reveal_strlit("pod"); reveal_strlit("handle"); reveal_strlit("boot"); reveal_strlit("");
    }
    let status = RetainedRuntimeStatus {
        expected_handle: "handle", expected_boot: "boot",
        observed_handle: "handle", observed_boot: "boot", running: true,
    };
    let pod = RetainedPodBinding {
        sandbox_name: "member", sandbox_uid: "member", pod_name: "pod", pod_uid: "pod",
        ipv6: false, ip_bits: 1, runtime_generation: Some(5),
        runtime_container_id: Some("pod"), runtime_restart_count: Some(0),
    };
    let rev = Some("revision");
    let same = retained_pod_capture(rev, rev, pod, pod, status);
    let moved = retained_pod_capture(rev, rev, pod, RetainedPodBinding { ip_bits: 2, ..pod }, status);
    assert(!moved); // checks retained_pod_capture_rule with retained_receiver_client::check_retained_pod_capture in retained_receiver::capture_keeps_the_same_member_revision_and_pod
    assert(same);
    let changed = retained_pod_capture(rev, Some("other"), pod, pod, status);
    let absent = retained_pod_capture(None, None, pod, pod, status);
    let blank = retained_pod_capture(Some(""), Some(""), pod, pod, status);
    assert(!changed && !absent && !blank);
    let new_member = retained_pod_capture(rev, rev, pod, RetainedPodBinding { sandbox_uid: "other", ..pod }, status);
    let new_pod = retained_pod_capture(rev, rev, pod, RetainedPodBinding { pod_uid: "other", ..pod }, status);
    let family = retained_pod_capture(rev, rev, pod, RetainedPodBinding { ipv6: true, ..pod }, status);
    assert(!new_member && !new_pod && !family);
    let container = retained_pod_capture(rev, rev, pod, RetainedPodBinding { runtime_container_id: None, ..pod }, status);
    let restarted = retained_pod_capture(rev, rev, pod, RetainedPodBinding { runtime_restart_count: Some(1), ..pod }, status);
    let generation = retained_pod_capture(rev, rev, pod, RetainedPodBinding { runtime_generation: Some(6), ..pod }, status);
    assert(!container && !restarted && !generation);
    let stopped = retained_pod_capture(rev, rev, pod, pod, RetainedRuntimeStatus { running: false, ..status });
    let wrong_boot = retained_pod_capture(rev, rev, pod, pod, RetainedRuntimeStatus { observed_boot: "other", ..status });
    let wrong_handle = retained_pod_capture(rev, rev, pod, pod, RetainedRuntimeStatus { observed_handle: "other", ..status });
    assert(!stopped && !wrong_boot && !wrong_handle);
}

}
