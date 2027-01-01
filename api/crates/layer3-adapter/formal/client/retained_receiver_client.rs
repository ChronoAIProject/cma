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

pub fn check_replacement_observation() {
    proof { reveal_strlit("rev"); reveal_strlit("pod"); reveal_strlit("other"); }
    let admitted = replacement_observation(4, 5, "rev", "rev", "pod", "pod");
    assert(admitted);
    let reused = replacement_observation(4, 4, "rev", "rev", "pod", "pod");
    assert(!reused); // checks replacement_observation_rule with retained_receiver_client::check_replacement_observation in retained_receiver::replacement_requires_the_same_member_and_pod
    let changed = replacement_observation(4, 5, "rev", "rev", "pod", "other");
    assert(!changed);
}

}
