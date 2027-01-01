#[test]
fn archive_tree_bounds_include_the_last_entry() {
    use cma_sandbox_adapter::archive_source::tree_limits::{
        archive_depth_allowed, archive_entry_slot_available, archive_walk_budget_allowed,
    };

    assert!(archive_depth_allowed(0));
    assert!(archive_depth_allowed(64));
    assert!(!archive_depth_allowed(65));
    assert!(archive_entry_slot_available(199_999));
    assert!(!archive_entry_slot_available(200_000));
    assert!(!archive_entry_slot_available(usize::MAX));
    assert!(archive_walk_budget_allowed(64, 199_999));
    assert!(!archive_walk_budget_allowed(65, 199_999));
    assert!(!archive_walk_budget_allowed(64, 200_000));
}

#[test]
fn archive_tree_identity_preserves_all_ordered_fields() {
    use cma_sandbox_adapter::archive_source::{
        tree_identity::archive_tree_matches, Entry, Kind, SourceMetadata,
    };

    let metadata = SourceMetadata {
        device: 1,
        inode: 2,
        mode: 0o100600,
        uid: 3,
        gid: 4,
        length: 5,
        links: 1,
        modified_seconds: 6,
        modified_nanos: 7,
        changed_seconds: 8,
        changed_nanos: 9,
    };
    let first = Entry {
        attributes: vec![("first".into(), "1".into()), ("second".into(), "2".into())],
        path: vec!["one".into(), "two".into()],
        metadata,
        kind: Kind::Symlink {
            target: "original".into(),
        },
    };
    let mut second = first.clone();
    second.path[1] = "three".into();
    let original = [first.clone(), second.clone()];
    assert!(archive_tree_matches(&[], &[]));
    assert!(archive_tree_matches(&original, &original));
    assert!(!archive_tree_matches(&original, &original[1..]));
    assert!(!archive_tree_matches(
        &original,
        &[second.clone(), first.clone()]
    ));

    let mut changed = first.clone();
    changed.attributes.swap(0, 1);
    assert!(!archive_tree_matches(&original, &[changed, second.clone()]));
    let mut changed = first.clone();
    changed.attributes[1].1 = "different".into();
    assert!(!archive_tree_matches(&original, &[changed, second.clone()]));
    let mut changed = first.clone();
    changed.path.swap(0, 1);
    assert!(!archive_tree_matches(&original, &[changed, second.clone()]));
    let mut changed = first.clone();
    changed.metadata.changed_nanos += 1;
    assert!(!archive_tree_matches(&original, &[changed, second.clone()]));
    let mut changed = first;
    changed.kind = Kind::Symlink {
        target: "changed".into(),
    };
    assert!(!archive_tree_matches(&original, &[changed, second]));
}

#[test]
fn archive_restore_finish_requires_the_original_membership() {
    use cma_sandbox_adapter::archive_source::{RestoreTree, SnapshotTree};
    use std::os::unix::fs::symlink;

    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("archive-membership-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let cleanup = Remove(root);
    let source = cleanup.0.join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(source.join("member")).unwrap();
    symlink("member", source.join("link")).unwrap();

    let captured = SnapshotTree::open(&source).unwrap();
    let mut restore = RestoreTree::create(&cleanup.0.join("restored")).unwrap();
    for entry in &captured.entries {
        assert!(restore.add(entry).unwrap().is_none());
    }
    assert_eq!(restore.finish(), Ok(()));

    let link = restore.path().join("link");
    std::fs::remove_file(&link).unwrap();
    symlink("changed", &link).unwrap();
    assert!(restore.finish().is_err());
    std::fs::remove_file(&link).unwrap();
    symlink("member", &link).unwrap();
    assert_eq!(restore.finish(), Ok(()));

    let member = restore.path().join("member");
    let other = restore.path().join("other");
    std::fs::rename(&member, &other).unwrap();
    assert!(restore.finish().is_err());
    std::fs::rename(&other, &member).unwrap();
    std::fs::remove_dir(&member).unwrap();
    assert!(restore.finish().is_err());
    std::fs::write(&member, b"wrong kind").unwrap();
    assert!(restore.finish().is_err());
    std::fs::remove_file(&member).unwrap();
    std::fs::create_dir(&member).unwrap();
    assert_eq!(restore.finish(), Ok(()));

    let root_entry = captured
        .entries
        .iter()
        .find(|entry| entry.path.is_empty())
        .unwrap();
    assert!(restore.add(root_entry).is_err());
    assert!(restore.finish().is_err());
}

#[test]
fn archive_directory_completion_requires_zero_errno() {
    use cma_sandbox_adapter::archive_source::directory_policy::archive_directory_end;

    assert!(archive_directory_end(Some(0)));
    assert!(!archive_directory_end(Some(1)));
    assert!(!archive_directory_end(None));
}

#[test]
fn archive_native_errno_distinguishes_adjacent_results() {
    use cma_sandbox_adapter::archive_socket_policy::socket_scratch_unlinked as archive_socket_scratch_unlinked;
    use cma_sandbox_adapter::archive_source::directory_policy::archive_existing_path;

    assert!(archive_existing_path(Some(libc::EEXIST)));
    assert!(!archive_existing_path(Some(libc::EEXIST - 1)));
    assert!(!archive_existing_path(Some(libc::EEXIST + 1)));
    assert!(!archive_existing_path(None));

    assert!(archive_socket_scratch_unlinked(0, Some(libc::EEXIST)));
    assert!(archive_socket_scratch_unlinked(-1, Some(libc::ENOENT)));
    assert!(!archive_socket_scratch_unlinked(-1, Some(libc::ENOENT - 1)));
    assert!(!archive_socket_scratch_unlinked(-1, Some(libc::ENOENT + 1)));
    assert!(!archive_socket_scratch_unlinked(-1, None));
}

#[test]
fn archive_metadata_preserves_every_observed_field() {
    use cma_sandbox_adapter::archive_source::{
        metadata_policy::archive_metadata_matches, SourceMetadata,
    };

    let expected = SourceMetadata {
        device: 1,
        inode: 2,
        mode: 3,
        uid: 4,
        gid: 5,
        length: 6,
        links: 7,
        modified_seconds: 8,
        modified_nanos: 9,
        changed_seconds: 10,
        changed_nanos: 11,
    };
    let stored = concat!(
        r#"{"device":1,"inode":2,"mode":3,"uid":4,"gid":5,"length":6,"#,
        r#""links":7,"modified_seconds":8,"modified_nanos":9,"changed_seconds":10,"changed_nanos":11}"#,
    );
    assert_eq!(serde_json::to_string(&expected).unwrap(), stored);
    assert_eq!(
        serde_json::from_str::<SourceMetadata>(stored).unwrap(),
        expected
    );
    let unknown = stored.replace("11}", "11,\"unexpected\":0}");
    assert!(serde_json::from_str::<SourceMetadata>(&unknown).is_err());
    let duplicate = stored.replace(r#""device":1"#, r#""device":1,"device":2"#);
    let missing = stored.replace(r#""device":1,"#, "");
    assert!(serde_json::from_str::<SourceMetadata>(&duplicate).is_err());
    assert!(serde_json::from_str::<SourceMetadata>(&missing).is_err());
    assert!(archive_metadata_matches(&expected, &expected));
    for observed in [
        SourceMetadata {
            device: 2,
            ..expected.clone()
        },
        SourceMetadata {
            inode: 3,
            ..expected.clone()
        },
        SourceMetadata {
            mode: 4,
            ..expected.clone()
        },
        SourceMetadata {
            uid: 5,
            ..expected.clone()
        },
        SourceMetadata {
            gid: 6,
            ..expected.clone()
        },
        SourceMetadata {
            length: 7,
            ..expected.clone()
        },
        SourceMetadata {
            links: 8,
            ..expected.clone()
        },
        SourceMetadata {
            modified_seconds: 9,
            ..expected.clone()
        },
        SourceMetadata {
            modified_nanos: 10,
            ..expected.clone()
        },
        SourceMetadata {
            changed_seconds: 11,
            ..expected.clone()
        },
        SourceMetadata {
            changed_nanos: 12,
            ..expected.clone()
        },
    ] {
        assert!(
            !archive_metadata_matches(&expected, &observed),
            "{observed:?}"
        );
    }
}

#[test]
fn archive_entry_kind_preserves_native_mode_bits() {
    use cma_sandbox_adapter::archive_source::entry_policy::{
        archive_entry_kind, archive_traverses_directory, ArchiveEntryKind,
    };
    for (mode, kind) in [
        (libc::S_IFDIR, Some(ArchiveEntryKind::Directory)),
        (libc::S_IFREG, Some(ArchiveEntryKind::File)),
        (libc::S_IFSOCK, Some(ArchiveEntryKind::Socket)),
        (libc::S_IFIFO, Some(ArchiveEntryKind::Fifo)),
        (libc::S_IFLNK, Some(ArchiveEntryKind::Symlink)),
        (libc::S_IFBLK, None),
        (libc::S_IFCHR, None),
    ] {
        let observed = archive_entry_kind((mode | 0o764) as u32);
        assert_eq!(observed, kind);
        assert_eq!(
            observed.is_some_and(archive_traverses_directory),
            mode == libc::S_IFDIR
        );
    }
}

#[test]
fn archive_symlink_read_requires_spare_capacity() {
    use cma_sandbox_adapter::archive_source::entry_policy::archive_symlink_bytes;

    assert_eq!(archive_symlink_bytes(-1, 65_536), None);
    assert_eq!(archive_symlink_bytes(0, 65_536), Some(0));
    assert_eq!(archive_symlink_bytes(65_535, 65_536), Some(65_535));
    assert_eq!(archive_symlink_bytes(65_536, 65_536), None);
}

#[test]
fn archived_entry_reader_requires_a_file_below_the_root() {
    use cma_sandbox_adapter::archive_source::{
        entry_policy::archived_entry_readable, Kind, SnapshotTree,
    };

    assert!(!archived_entry_readable(&Kind::File, 0));
    assert!(archived_entry_readable(&Kind::File, 1));
    assert!(archived_entry_readable(&Kind::File, usize::MAX));
    assert!(!archived_entry_readable(&Kind::Directory, 1));
    assert!(!archived_entry_readable(&Kind::Socket, 1));
    assert!(!archived_entry_readable(&Kind::Fifo, 1));
    assert!(!archived_entry_readable(
        &Kind::Symlink {
            target: "file".into()
        },
        1
    ));

    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("archive-reader-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let cleanup = Remove(root);
    std::fs::write(cleanup.0.join("leaf"), b"retained").unwrap();
    let tree = SnapshotTree::open(&cleanup.0).unwrap();
    let entry = tree
        .entries
        .iter()
        .find(|entry| entry.kind == Kind::File)
        .unwrap();
    assert_eq!(
        tree.reader(entry).unwrap().chunk().unwrap().unwrap(),
        b"retained"
    );
    let mut changed = entry.clone();
    changed.kind = Kind::Directory;
    assert!(tree.reader(&changed).is_err());
    changed.kind = Kind::File;
    changed.path.clear();
    assert!(tree.reader(&changed).is_err());
}

#[test]
fn archive_private_file_checks_owner_modes_and_size() {
    use cma_sandbox_adapter::archive_source::private_file_policy::{
        archive_file_mode_allowed, archive_owner_size_allowed, archive_private_file_allowed,
        archive_publication_parent_allowed,
    };

    assert!(archive_private_file_allowed(0o100600, 501, 501, 4096, 4096));
    assert!(!archive_private_file_allowed(
        0o100640, 501, 501, 4096, 4096
    ));
    assert!(!archive_private_file_allowed(
        0o100600, 502, 501, 4096, 4096
    ));
    assert!(!archive_private_file_allowed(
        0o100600, 501, 501, 4097, 4096
    ));
    assert!(archive_file_mode_allowed(0o100600));
    assert!(!archive_file_mode_allowed(0o100640));
    assert!(!archive_file_mode_allowed(0o100601));
    assert!(archive_owner_size_allowed(501, 501, 4096, 4096));
    assert!(!archive_owner_size_allowed(501, 501, 4097, 4096));
    assert!(!archive_owner_size_allowed(502, 501, 4096, 4096));
    assert!(archive_publication_parent_allowed(501, 501, 0o40755));
    assert!(!archive_publication_parent_allowed(501, 501, 0o40775));
    assert!(!archive_publication_parent_allowed(501, 501, 0o40757));
    assert!(!archive_publication_parent_allowed(502, 501, 0o40755));
}

#[test]
fn archive_evidence_reconciliation_requires_all_bytes() {
    use cma_sandbox_adapter::archive_source::private_file_policy::archive_evidence_matches;

    assert!(archive_evidence_matches(b"", b""));
    assert!(archive_evidence_matches(b"receipt", b"receipt"));
    assert!(!archive_evidence_matches(b"receipt", b"lastone"));
    assert!(!archive_evidence_matches(b"receipx", b"receipt"));
    assert!(!archive_evidence_matches(b"receip", b"receipt"));
    assert!(!archive_evidence_matches(b"receipts", b"receipt"));
}

#[test]
fn archive_private_read_checks_zero_exact_and_excess_bounds() {
    use cma_sandbox_adapter::archive_source::private_file_policy::archive_private_read_bound;

    assert!(archive_private_read_bound(0, 0));
    assert!(!archive_private_read_bound(1, 0));
    assert!(archive_private_read_bound(7, 7));
    assert!(!archive_private_read_bound(8, 7));
    assert!(archive_private_read_bound(usize::MAX, usize::MAX));
}

#[test]
fn archive_reads_preserve_representable_progress() {
    use cma_sandbox_adapter::archive_source::read_policy::{
        archive_read_advance, ArchiveReadAdvance,
    };

    assert_eq!(
        archive_read_advance(0, 0, 0),
        ArchiveReadAdvance::WithinLength(0)
    );
    assert_eq!(
        archive_read_advance(9, 1, 10),
        ArchiveReadAdvance::WithinLength(10)
    );
    assert_eq!(
        archive_read_advance(10, 1, 10),
        ArchiveReadAdvance::BeyondLength(11)
    );
    assert_eq!(
        archive_read_advance(u64::MAX, 1, u64::MAX),
        ArchiveReadAdvance::Overflow,
    );
}

#[test]
fn archive_eof_requires_the_recorded_length() {
    use cma_sandbox_adapter::archive_source::read_policy::{archive_read_step, ArchiveReadStep};

    assert_eq!(archive_read_step(1, 5, 10), ArchiveReadStep::YieldChunk);
    assert_eq!(archive_read_step(0, 10, 10), ArchiveReadStep::VerifyEnd);
    assert_eq!(archive_read_step(0, 9, 10), ArchiveReadStep::RefuseEnd);
    assert_eq!(archive_read_step(0, 11, 10), ArchiveReadStep::RefuseEnd);
    assert_eq!(archive_read_step(0, 0, 0), ArchiveReadStep::VerifyEnd);
}

#[test]
fn archive_restored_file_requires_original_length_and_digest() {
    use cma_sandbox_adapter::archive_source::{Kind, RestoreTree, SnapshotTree};

    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("archive-restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let cleanup = Remove(root);
    let source = cleanup.0.join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("leaf"), b"abc").unwrap();

    let captured = SnapshotTree::open(&source).unwrap();
    let entry = captured
        .entries
        .iter()
        .find(|entry| entry.kind == Kind::File)
        .unwrap();
    let mut restore = RestoreTree::create(&cleanup.0.join("restored")).unwrap();
    let mut file = restore.add(entry).unwrap().unwrap();
    RestoreTree::write_chunk(&mut file, b"abc").unwrap();
    drop(file);

    let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(restore.verify_file(entry, expected), Ok(()));
    assert!(restore
        .verify_file(entry, &expected[..expected.len() - 1])
        .is_err());
    assert!(restore
        .verify_file(entry, &expected.to_ascii_uppercase())
        .is_err());
    let mut too_short = entry.clone();
    too_short.metadata.length = 2;
    assert!(restore.verify_file(&too_short, expected).is_err());
    let mut too_long = entry.clone();
    too_long.metadata.length = 4;
    assert!(restore.verify_file(&too_long, expected).is_err());
}

#[test]
fn archive_directory_selects_and_orders_native_children() {
    use cma_sandbox_adapter::archive_source::{
        attributes_policy::archive_byte_order, directory_policy::archive_directory_child,
    };
    use std::cmp::Ordering;

    assert!(!archive_directory_child(b"."));
    assert!(!archive_directory_child(b".."));
    assert!(archive_directory_child(b"..."));
    assert_eq!(archive_byte_order(b"a", b"ab"), Ordering::Less);
    assert_eq!(archive_byte_order(&[0xff], b"z"), Ordering::Greater);
    assert_eq!(archive_byte_order(b"same", b"same"), Ordering::Equal);
}

#[test]
fn archive_directory_observation_boundaries() {
    use cma_sandbox_adapter::archive_source::directory_observation::*;

    assert!(matches!(
        archive_path_anchor("linux"),
        ArchivePathAnchor::DescriptorLink
    ));
    assert!(matches!(
        archive_path_anchor("macos"),
        ArchivePathAnchor::NativePath
    ));
    assert!(matches!(
        archive_path_anchor("elsewhere"),
        ArchivePathAnchor::Unsupported
    ));
    assert_eq!(archive_native_path_end(&[b'a', 0, b'b', 0]), Some(1));
    assert_eq!(archive_native_path_end(b"ab"), None);
    assert!(archive_xattr_query(0));
    assert!(!archive_xattr_query(1));
    assert_eq!(
        archive_walk_part(ArchiveDirectoryPart::Name(b"name")),
        Ok(Some(b"name".as_slice()))
    );
    assert_eq!(archive_walk_part(ArchiveDirectoryPart::Root), Ok(None));
    assert_eq!(
        archive_walk_part(ArchiveDirectoryPart::Unsupported),
        Err(())
    );
    assert!(archive_root_is_admitted(Some(ArchiveDirectoryPart::Root)));
    assert!(!archive_root_is_admitted(None));
    assert!(!archive_root_is_admitted(Some(ArchiveDirectoryPart::Name(
        b"name"
    ))));
}

#[test]
fn archive_restore_entry_boundary() {
    use cma_sandbox_adapter::archive_source::{entry_policy::*, Kind};

    assert!(archive_nested_path(1));
    assert!(!archive_nested_path(0));
    assert!(archive_finish_allowed(false));
    assert!(!archive_finish_allowed(true));
    assert!(archive_restore_failed(true, &Ok::<_, ()>(())));
    assert!(archive_restore_failed(false, &Err::<(), _>(())));
    assert!(!archive_restore_failed(false, &Ok::<_, ()>(())));
    assert!(archive_restore_slot_was_vacant(&None));
    assert!(!archive_restore_slot_was_vacant(&Some(Kind::Directory)));
    assert!(archive_restore_symlink_allowed(b"../target"));
    assert!(!archive_restore_symlink_allowed(b"../ta\0rget"));
    let file = 42;
    assert!(
        matches!(archive_file_placement(Some(&file)), ArchiveFilePlacement::Link(observed) if std::ptr::eq(observed, &file))
    );
    assert!(matches!(
        archive_file_placement::<u64>(None),
        ArchiveFilePlacement::Create
    ));
}

#[test]
fn archive_buffer_boundaries() {
    use cma_sandbox_adapter::archive_source::read_policy::*;

    assert!(archive_buffer_has_room(15, 16));
    assert!(!archive_buffer_has_room(16, 16));
    assert!(matches!(
        archive_buffer_read(16, 0, 16),
        ArchiveBufferRead::Finished
    ));
    assert!(matches!(
        archive_buffer_read(15, 1, 16),
        ArchiveBufferRead::Advance(16)
    ));
    assert!(matches!(
        archive_buffer_read(15, 2, 16),
        ArchiveBufferRead::Refuse
    ));
}

#[test]
fn archive_private_read_rejects_an_unrepresentable_probe() {
    use cma_sandbox_adapter::archive_source::{
        private_file_policy::archive_private_probe_length, publish_private_file, read_private_file,
    };
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    assert_eq!(archive_private_probe_length(0), Some(1));
    assert_eq!(archive_private_probe_length(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(archive_private_probe_length(u64::MAX), None);

    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("archive-private-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let temp = Temp(root);
    std::fs::set_permissions(&temp.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = temp.0.join("evidence");
    publish_private_file(&path, b"private").unwrap();
    assert_eq!(read_private_file(&path, 7).unwrap(), b"private");
    assert_eq!(
        read_private_file(&path, 6),
        Err("archive source is unavailable, unsupported or changed"),
    );
    if usize::BITS == 64 {
        assert_eq!(
            read_private_file(&path, usize::MAX),
            Err("archive source is unavailable, unsupported or changed"),
        );
    }
}
