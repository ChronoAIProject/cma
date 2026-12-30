use cma_runtime::checkpoint_selection::*;
use cma_runtime::filesystem_rules::PathPart::{Normal, Root};

#[test]
fn checkpoint_exclusions_precede_the_inclusive_entry_limit() {
    let exclusions = vec![vec![Normal(b"cache")]];
    assert_eq!(
        select_checkpoint_entry(&[Normal(b"cache"), Normal(b"file")], &exclusions, 500_000),
        CheckpointSelection::Skip
    );
    assert_eq!(
        select_checkpoint_entry(
            &[Normal(b".cma"), Normal(b"removing"), Normal(b"child")],
            &exclusions,
            500_000
        ),
        CheckpointSelection::Skip
    );
    assert_eq!(
        select_checkpoint_entry(&[Normal(b"cache_other")], &exclusions, 500_000),
        CheckpointSelection::TooMany
    );
    assert_eq!(
        select_checkpoint_entry(&[Normal(b"ordinary")], &exclusions, 499_999),
        CheckpointSelection::Inspect
    );
}

#[test]
fn checkpoint_entry_kind_preserves_native_observation_order() {
    assert_eq!(
        checkpoint_observed_kind(true, true, true),
        ObservedCheckpointKind::Directory
    );
    assert_eq!(
        checkpoint_observed_kind(false, true, true),
        ObservedCheckpointKind::File
    );
    assert_eq!(
        checkpoint_observed_kind(false, false, true),
        ObservedCheckpointKind::Symlink
    );
    assert_eq!(
        checkpoint_observed_kind(false, false, false),
        ObservedCheckpointKind::Unsupported
    );
}

#[test]
fn checkpoint_symlink_requires_a_normalized_target_within_root() {
    let root = [Root, Normal(b"home")];
    assert!(!checkpoint_target_allowed(&root, None));
    assert!(checkpoint_target_allowed(&root, Some(&root)));
    assert!(checkpoint_target_allowed(
        &root,
        Some(&[Root, Normal(b"home"), Normal(b"work")])
    ));
    assert!(!checkpoint_target_allowed(
        &root,
        Some(&[Root, Normal(b"home_other")])
    ));
}

#[test]
fn checkpoint_collection_refuses_a_symlink_root() {
    assert!(checkpoint_root_allowed(true, false));
    assert!(!checkpoint_root_allowed(true, true));
    assert!(!checkpoint_root_allowed(false, false));
}
