use cma_sandbox_domain::removal::{removal_restart_due, valid_removal_lease, RemovalLease};

const LEASE: RemovalLease<'static> = RemovalLease {
    removing: true,
    remove_kind: true,
    workspace_id: "wks:example",
    revision: 12,
    operation_id: "workspace:wks:example:remove:12",
    holder: "worker",
    authority_fence: 9,
    originating_fence: 7,
};

#[test]
fn removal_identity_is_exact_and_canonical() {
    for (operation_id, expected) in [
        ("workspace:wks:example:remove:12", true),
        ("workspace:wks:example:remove:9", true),
        ("workspace:wks:example:remove:13", false),
        ("workspace:wks:example:remove:0", false),
        ("workspace:wks:example:remove:012", false),
        ("workspace:wks:example:remove:+12", false),
        ("workspace:wks:example:remove:-12", false),
        ("workspace:wks:example:remove:１２", false),
        ("workspace:wks:example:remove:1:2", false),
        ("workspace:wks:example:remove:", false),
        ("workspace:wks:examples:remove:12", false),
        ("workspace:wks:example:remove-after:6", true),
        ("workspace:wks:example:remove-after:7", false),
        ("workspace:wks:example:remove-after:8", false),
        (
            "workspace:wks:example:remove-after:18446744073709551615",
            false,
        ),
    ] {
        assert_eq!(
            valid_removal_lease(RemovalLease {
                operation_id,
                ..LEASE
            }),
            expected,
            "{operation_id}",
        );
    }
    assert!(valid_removal_lease(RemovalLease {
        operation_id: "workspace:wks:example:remove:18446744073709551615",
        revision: u64::MAX,
        ..LEASE
    }));
    assert!(!valid_removal_lease(RemovalLease {
        operation_id: "workspace:wks:example:remove:18446744073709551616",
        revision: u64::MAX,
        ..LEASE
    }));
}

#[test]
fn removal_requires_its_custody_and_accepts_the_deadline_boundary() {
    assert!(!removal_restart_due(LEASE, 60, 59));
    assert!(removal_restart_due(LEASE, 60, 60));

    for lease in [
        RemovalLease {
            removing: false,
            ..LEASE
        },
        RemovalLease {
            remove_kind: false,
            ..LEASE
        },
        RemovalLease {
            holder: "",
            ..LEASE
        },
        RemovalLease {
            originating_fence: 0,
            ..LEASE
        },
        RemovalLease {
            originating_fence: 10,
            ..LEASE
        },
    ] {
        assert!(!valid_removal_lease(lease));
        assert!(!removal_restart_due(lease, 60, 61));
    }
}
