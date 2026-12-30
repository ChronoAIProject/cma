use cma_runtime::checkpoint_layout::*;
use cma_runtime::enforcement::PayloadRefusal;

#[test]
fn checkpoint_offsets_use_only_file_sizes_and_every_prefix() {
    assert_eq!(
        checkpoint_file_offsets(&[None, Some(2), Some(0), None, Some(3)], 5),
        Ok(vec![None, Some(0), Some(2), None, Some(2)])
    );
    assert_eq!(
        checkpoint_file_offsets(&[Some(2), Some(4)], 5),
        Err(PayloadRefusal::Limit)
    );
    assert_eq!(
        checkpoint_file_offsets(&[Some(u64::MAX), Some(1)], u64::MAX),
        Err(PayloadRefusal::Overflow)
    );
}

#[test]
fn checkpoint_names_follow_lexicographic_order() {
    assert!(checkpoint_name_ordered(b"dir", b"dir/file"));
    assert!(!checkpoint_name_ordered(b"dir/file", b"dir"));
    assert!(checkpoint_name_ordered(b"dir", b"dir"));
    assert!(checkpoint_name_ordered("z".as_bytes(), "é".as_bytes()));
}

#[test]
fn checkpoint_paths_keep_the_sorted_sequence() {
    assert!(checkpoint_paths_ordered(&[b"a", b"a/b", b"c"]));
    assert!(!checkpoint_paths_ordered(&[b"a", b"c", b"b"]));
}

#[test]
fn checkpoint_manifest_layout_uses_observed_kind_and_fixed_limit() {
    let entry = |path, kind, size| CheckpointLayoutEntry { path, kind, size };
    assert_eq!(
        checkpoint_manifest_offsets(&[
            entry(b"a", EntryKind::Directory, u64::MAX),
            entry(b"b", EntryKind::File, 17_179_869_184),
            entry(b"c", EntryKind::Symlink, u64::MAX),
            entry(b"d", EntryKind::File, 0),
        ]),
        Ok(vec![None, Some(0), None, Some(17_179_869_184)]),
    );
    assert_eq!(
        checkpoint_manifest_offsets(&[entry(b"a", EntryKind::File, 17_179_869_185)]),
        Err(LayoutRefusal::Payload(PayloadRefusal::Limit)),
    );
    assert_eq!(
        checkpoint_manifest_offsets(&[
            entry(b"b", EntryKind::File, 4),
            entry(b"a", EntryKind::File, 2)
        ]),
        Err(LayoutRefusal::Unordered),
    );
    assert_eq!(
        checkpoint_manifest_payload(17_179_869_184, 0),
        Ok(17_179_869_184),
    );
    assert_eq!(
        checkpoint_manifest_payload(17_179_869_184, 1),
        Err(PayloadRefusal::Limit),
    );
}
