use layer3_adapter::provider::retained_receiver_rules::{exact_owned_pod, replacement_observation};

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
