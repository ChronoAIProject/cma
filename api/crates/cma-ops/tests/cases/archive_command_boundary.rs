use cma_ops::archive_command_rules::*;

#[test]
fn command_admission_preserves_routes_and_read_limits() {
    assert!(!archive_command_selected(None));
    assert!(!archive_command_selected(Some("--retirement-archive-like")));
    assert!(archive_command_selected(Some("--retirement-archive")));
    for (name, enabled_without_config) in [
        ("inspect", true),
        ("dry-run", true),
        ("complete", false),
        ("readback", false),
    ] {
        let arguments =
            ["--retirement-archive", name, "/fixture/invocation.json"].map(str::to_owned);
        let invocation = archive_command_invocation(&arguments).unwrap();
        assert_eq!(invocation.configuration_file, "/fixture/invocation.json");
        assert_eq!(invocation.max_file_bytes, 1024 * 1024);
        assert_eq!(
            archive_command_enabled(&invocation.command, false),
            enabled_without_config
        );
        assert!(archive_command_enabled(&invocation.command, true));
        assert_eq!(
            name,
            match invocation.command {
                ArchiveCommand::Inspect => "inspect",
                ArchiveCommand::DryRun => "dry-run",
                ArchiveCommand::Complete => "complete",
                ArchiveCommand::Readback => "readback",
            }
        );
    }
    for arguments in [
        vec!["--retirement-archive", "complete"],
        vec!["--retirement-archive", "complete", "path", "extra"],
        vec!["--retirement-archive", "erase", "path"],
        vec!["--retirement-archive-like", "complete", "path"],
    ] {
        assert!(archive_command_invocation(
            &arguments.into_iter().map(str::to_owned).collect::<Vec<_>>()
        )
        .is_none());
    }
}

#[test]
fn command_custody_and_readback_preserve_exact_operands() {
    assert_eq!(
        archive_command_read_custody(Some("credential"), false),
        Some("credential")
    );
    assert_eq!(archive_command_read_custody(Some("credential"), true), None);
    assert_eq!(archive_command_read_custody::<&str>(None, false), None);
    assert_eq!(
        archive_command_readback_operands(Some("manifest"), Some("/fixture/restore")),
        Some(("manifest", "/fixture/restore"))
    );
    assert_eq!(
        archive_command_readback_operands::<&str, &str>(None, Some("/fixture/restore")),
        None
    );
    assert_eq!(
        archive_command_readback_operands::<&str, &str>(Some("manifest"), None),
        None
    );
}

#[test]
fn command_paths_refuse_parent_and_source_overlap() {
    assert!(archive_command_path_shape(true, false));
    assert!(!archive_command_path_shape(false, false));
    assert!(!archive_command_path_shape(true, true));
    assert!(archive_command_path_disjoint(&[]));
    assert!(archive_command_path_disjoint(&[false, false]));
    assert!(!archive_command_path_disjoint(&[false, true]));
    assert!(!archive_command_path_disjoint(&[true, false]));
}

#[test]
fn command_binds_the_verification_to_the_entire_receipt() {
    let retained = || ArchiveObjectIdentity {
        key: "manifest",
        generation: "3",
        sha256: "digest",
        bytes: 23,
    };
    assert!(archive_command_verification_binding(
        1,
        "operation",
        "operation",
        retained(),
        retained()
    ));
    assert!(!archive_command_verification_binding(
        1,
        "other",
        "operation",
        retained(),
        retained()
    ));
    assert!(!archive_command_verification_binding(
        2,
        "operation",
        "operation",
        retained(),
        retained()
    ));
    for invalid in [
        ArchiveObjectIdentity {
            key: "foreign",
            ..retained()
        },
        ArchiveObjectIdentity {
            generation: "2",
            ..retained()
        },
        ArchiveObjectIdentity {
            sha256: "wrong",
            ..retained()
        },
        ArchiveObjectIdentity {
            bytes: 22,
            ..retained()
        },
    ] {
        assert!(!archive_command_verification_binding(
            1,
            "operation",
            "operation",
            invalid,
            retained()
        ));
    }
    assert!(archive_command_verification_digests(
        "policy", "policy", true
    ));
    assert!(!archive_command_verification_digests(
        "stale", "policy", true
    ));
    assert!(!archive_command_verification_digests(
        "policy", "policy", false
    ));
}

#[test]
fn command_retains_receipt_order_and_rechecks_pending_custody() {
    for pending in [true, false] {
        let plan = archive_command_completion_plan(pending, "manifest", "custody", "verification");
        assert_eq!(plan.verify_current, pending);
        assert_eq!(plan.receipt.manifest_sha256, "manifest");
        assert_eq!(plan.receipt.custody_sha256, "custody");
        assert_eq!(plan.receipt.verification_sha256, "verification");
    }
}
