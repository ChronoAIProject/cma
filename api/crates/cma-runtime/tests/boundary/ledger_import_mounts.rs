use cma_runtime::ledger_import_mounts::{
    MountLine, MountTopology, mount_byte_probe, mount_bytes_allowed, mount_can_observe,
    mount_count_allowed, mount_escape, mount_fields_present, mount_id_supported, mount_line,
    mount_nested_in_root, mount_path_step, mount_root_view_separate, mount_topology_matches,
};

#[test]
fn same_device_requires_the_same_mount_and_no_protected_ancestor() {
    assert!(mount_root_view_separate((1, 2), 4, 1, 4, &[]));
    assert!(!mount_root_view_separate((1, 2), 5, 1, 4, &[]));
    assert!(mount_root_view_separate((1, 2), 5, 2, 4, &[]));
    assert!(!mount_root_view_separate((1, 2), 4, 1, 4, &[(1, 2)]));
    assert!(mount_root_view_separate((1, 2), 4, 1, 4, &[(1, 3)]));
}

#[test]
fn stability_binds_the_native_text_mounts_and_directory_ancestry() {
    let observation = || MountTopology {
        text: b"mount",
        output_mount: 4,
        root_mounts: &[4, 5],
        ancestors: &[(1, 2), (3, 4)],
    };
    assert!(mount_topology_matches(observation(), observation()));
    for different in [
        MountTopology {
            text: b"mounted",
            ..observation()
        },
        MountTopology {
            output_mount: 5,
            ..observation()
        },
        MountTopology {
            root_mounts: &[5, 4],
            ..observation()
        },
        MountTopology {
            ancestors: &[(1, 3), (3, 4)],
            ..observation()
        },
    ] {
        assert!(!mount_topology_matches(observation(), different));
    }
}

#[test]
fn attempts_are_bounded_to_three_inspections() {
    for attempt in 0..3 {
        assert!(mount_can_observe(attempt));
    }
    assert!(!mount_can_observe(3));
}

#[test]
fn mount_table_allows_exactly_4096_rows() {
    assert!(mount_count_allowed(4096));
    assert!(!mount_count_allowed(4097));
}

#[test]
fn mount_row_requires_all_six_selected_fields() {
    assert!(mount_fields_present(6));
    assert!(!mount_fields_present(5));
}

#[test]
fn mount_probe_reads_an_extra_byte() {
    assert_eq!(mount_byte_probe(), 1_048_577);
}

#[test]
fn mount_bytes_refuse_after_the_inclusive_limit() {
    assert!(mount_bytes_allowed(1_048_576));
    assert!(!mount_bytes_allowed(1_048_577));
}

#[test]
fn mount_id_requires_its_requested_bit() {
    assert!(mount_id_supported(0x1050, 0x1000));
    assert!(!mount_id_supported(0x0050, 0x1000));
}

#[test]
fn subtree_alias_takes_precedence_over_output_device() {
    let devices = [(1, 2)];
    let output = (1, 2);
    assert_eq!(
        mount_line(&devices, (1, 2), b"//", output),
        MountLine::SubtreeAlias
    );
    assert_eq!(
        mount_line(&devices, (1, 2), b"/", output),
        MountLine::InspectOutput
    );
    assert_eq!(
        mount_line(&devices, (1, 3), b"//", output),
        MountLine::Ignore
    );
}

#[test]
fn nested_mount_starts_at_the_parent_and_matches_the_whole_identity() {
    let ancestry = [(1, 2), (3, 4)];
    assert!(!mount_nested_in_root(&ancestry, (1, 2)));
    assert!(!mount_nested_in_root(&ancestry, (1, 4)));
    assert!(mount_nested_in_root(&ancestry, (3, 4)));
}

#[test]
fn mount_escape_accepts_exactly_the_four_proc_encodings() {
    assert_eq!(mount_escape(b"040"), Some(b' '));
    assert_eq!(mount_escape(b"011"), Some(b'\t'));
    assert_eq!(mount_escape(b"012"), Some(b'\n'));
    assert_eq!(mount_escape(b"134"), Some(b'\\'));
    assert_eq!(mount_escape(b"04"), None);
    assert_eq!(mount_escape(b"041"), None);
}

#[test]
fn mount_path_step_preserves_raw_bytes_and_consumes_exactly_one_escape() {
    assert_eq!(mount_path_step(b"x "), Some((b'x', 1)));
    assert_eq!(mount_path_step(b"\\040x"), Some((b' ', 4)));
    assert_eq!(mount_path_step(b"\\04"), None);
    assert_eq!(mount_path_step(b"\\041"), None);
    assert_eq!(mount_path_step(b""), None);
}
