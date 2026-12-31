use cma_runtime::ledger_import_io::{
    Identity, ImportComponent, import_bounded_private_file, import_component,
    import_directory_skips, import_file_identity_matches, import_hash_chunk, import_owned_file,
    import_private_file, import_private_mode, import_read_size_matches,
};
use cma_runtime::ledger_import_io::{
    ImportDirectoryStep, ImportNativePart, ImportOpen, ImportOpenFlags, import_absolute_path,
    import_directory_ended, import_directory_step, import_mount_flag, import_open_descriptor,
    import_open_flags, import_read_probe, import_read_progress,
};

#[test]
fn path_component_reports_slash_before_nul() {
    assert!(matches!(import_component(b"a"), ImportComponent::Accepted));
    assert!(matches!(
        import_component(b"a\0"),
        ImportComponent::NullByte
    ));
    assert!(matches!(
        import_component(b"a\0/"),
        ImportComponent::SingleNameRequired
    ));
    for name in [b"".as_slice(), b".", b"..", b"sub/file"] {
        assert!(matches!(
            import_component(name),
            ImportComponent::SingleNameRequired
        ));
    }
}

#[test]
fn enumeration_skips_only_dot_and_parent() {
    assert!(import_directory_skips(b"."));
    assert!(import_directory_skips(b".."));
    assert!(!import_directory_skips(b".a"));
    assert!(!import_directory_skips(b"..."));
    assert!(!import_directory_skips(b""));
}

#[test]
fn owned_regular_reads_include_the_exact_byte_limit() {
    assert!(import_owned_file(true, 17, 17, 7, 7));
    assert!(!import_owned_file(true, 18, 17, 7, 7));
    assert!(!import_owned_file(true, 17, 17, 8, 7));
    assert!(!import_owned_file(false, 17, 17, 7, 7));
}

#[test]
fn private_files_have_one_link_and_no_shared_bits() {
    assert!(import_private_mode(1, 0o100600));
    assert!(!import_private_mode(1, 0o100640));
    assert!(!import_private_mode(2, 0o100600));
}

#[test]
fn sealed_files_are_owner_read_only() {
    let mut identity = sample_identity();
    assert!(identity.sealed_file());
    identity.mode = 0o100600;
    assert!(!identity.sealed_file());
    identity.mode = 0o100440;
    assert!(!identity.sealed_file());
    identity.mode = 0o100400;
    identity.links = 2;
    assert!(!identity.sealed_file());
}

#[test]
fn only_the_observed_read_size_matches() {
    assert!(import_read_size_matches(17, 17));
    assert!(!import_read_size_matches(16, 17));
    assert!(!import_read_size_matches(18, 17));
}

#[test]
fn hash_chunk_fits_the_buffer_and_remaining_file() {
    assert_eq!(import_hash_chunk(65_537, 65_536), 65_536);
    assert_eq!(import_hash_chunk(65_536, 65_536), 65_536);
    assert_eq!(import_hash_chunk(17, 65_536), 17);
    assert_eq!(import_hash_chunk(0, 65_536), 0);
}

#[test]
fn private_file_identity_requires_its_observed_owner() {
    assert!(import_private_file(true, 1, 0o600, 7, 7));
    assert!(!import_private_file(true, 1, 0o600, 8, 7));
    assert!(!import_private_file(false, 1, 0o600, 7, 7));
}

#[test]
fn bounded_private_admission_requires_size_and_custody() {
    assert!(import_bounded_private_file(true, 17, 17, 1, 0o600, 7, 7));
    assert!(!import_bounded_private_file(true, 18, 17, 1, 0o600, 7, 7));
    assert!(!import_bounded_private_file(true, 17, 17, 2, 0o600, 7, 7));
}

fn sample_identity() -> Identity {
    Identity {
        device: 1,
        inode: 2,
        bytes: 3,
        mode: 0o100400,
        links: 1,
        modified: (5, 6),
        changed: (7, 8),
    }
}

#[test]
fn reopened_file_must_preserve_every_observed_field() {
    let retained = sample_identity();
    assert!(import_file_identity_matches(&retained, &retained));
    for replacement in [
        Identity {
            device: 2,
            ..sample_identity()
        },
        Identity {
            inode: 3,
            ..sample_identity()
        },
        Identity {
            bytes: 4,
            ..sample_identity()
        },
        Identity {
            mode: 0o100600,
            ..sample_identity()
        },
        Identity {
            links: 2,
            ..sample_identity()
        },
        Identity {
            modified: (5, 7),
            ..sample_identity()
        },
        Identity {
            changed: (7, 9),
            ..sample_identity()
        },
    ] {
        assert!(!import_file_identity_matches(&retained, &replacement));
    }
}

#[test]
fn inventory_identity_preserves_the_exact_serialized_fields() {
    let json = "{\"device\":1,\"inode\":2,\"bytes\":3,\"mode\":33024,\"links\":1,\"modified\":[5,6],\"changed\":[7,8]}";
    assert_eq!(serde_json::to_string(&sample_identity()).unwrap(), json);
    let decoded: Identity = serde_json::from_str(json).unwrap();
    assert_eq!(decoded, sample_identity());
    assert_eq!(decoded.modification_time(), (5, 6));
    assert!(serde_json::from_str::<Identity>(&json.replace("\"changed\"", "\"unknown\"")).is_err());
}

#[test]
fn directory_traversal_starts_only_at_an_absolute_root() {
    assert!(import_absolute_path(b"/"));
    assert!(import_absolute_path(b"//state"));
    assert!(import_absolute_path(b"/\xff"));
    assert!(!import_absolute_path(b"relative"));
    assert!(!import_absolute_path(b""));
}

#[test]
fn directory_steps_preserve_the_original_normal_component() {
    assert!(matches!(
        import_directory_step(ImportNativePart::<&str>::Root),
        ImportDirectoryStep::KeepRoot
    ));
    assert!(matches!(
        import_directory_step(ImportNativePart::Normal("ledger")),
        ImportDirectoryStep::Open("ledger")
    ));
    assert!(matches!(
        import_directory_step(ImportNativePart::<&str>::Other),
        ImportDirectoryStep::Refuse
    ));
}

#[test]
fn child_and_enumeration_keep_their_own_descriptor_flags() {
    let platform_flags = || ImportOpenFlags {
        read_only: 1,
        no_follow: 2,
        close_on_exec: 4,
        nonblocking: 8,
    };
    assert_eq!(
        import_open_flags(platform_flags(), ImportOpen::Child(16)),
        31
    );
    assert_eq!(
        import_open_flags(platform_flags(), ImportOpen::Enumeration(16)),
        21
    );
    assert_eq!(
        import_open_flags(platform_flags(), ImportOpen::Child(0)),
        15
    );
}

#[test]
fn descriptor_zero_is_valid_and_negative_values_are_failures() {
    assert_eq!(import_open_descriptor(0), Some(0));
    assert_eq!(import_open_descriptor(17), Some(17));
    assert_eq!(import_open_descriptor(-1), None);
    assert_eq!(import_open_descriptor(i32::MIN), None);
}

#[test]
fn directory_eof_requires_explicit_zero_errno() {
    assert!(import_directory_ended(Some(0)));
    assert!(!import_directory_ended(Some(5)));
    assert!(!import_directory_ended(None));
}

#[test]
fn read_only_requires_the_specific_native_mount_bit() {
    assert!(import_mount_flag(0b1100, 0b0100));
    assert!(!import_mount_flag(0b1000, 0b0100));
    assert!(!import_mount_flag(u64::MAX, 0));
}

#[test]
fn read_probe_adds_exactly_one_byte() {
    assert_eq!(import_read_probe(0), Some(1));
    assert_eq!(import_read_probe(4096), Some(4097));
    assert_eq!(import_read_probe(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(import_read_probe(u64::MAX), None);
}

#[test]
fn read_progress_consumes_only_the_returned_bytes() {
    assert_eq!(import_read_progress(7, 4), Some(3));
    assert_eq!(import_read_progress(7, 7), Some(0));
    assert_eq!(import_read_progress(7, 0), None);
    assert_eq!(import_read_progress(7, 8), None);
    assert_eq!(import_read_progress(0, 0), None);
}
