use cma_operation_runner::fenced_timeout::stop_local_rules::{local_stop, LocalStop};

#[test]
fn stop_requires_an_empty_bootstrap_journal() {
    let empty = LocalStop {
        agent_origin: Some("create"),
        sandbox_origin: Some("create"),
        sandbox_status: "active",
        worktree_status: "creating",
        workspace_profile: ("profile", 2),
        reserved_profile: Some(("profile", 2)),
        runtime_evidence: [false; 11],
        journal_markers: [false; 10],
        receipts: Some(0),
        cleanup_debt: Some(0),
    };
    assert!(local_stop(empty));
    assert!(local_stop(LocalStop {
        sandbox_status: "provisioning",
        worktree_status: "failed",
        ..empty
    }));
    for invalid in [
        LocalStop {
            receipts: None,
            ..empty
        },
        LocalStop {
            cleanup_debt: None,
            ..empty
        },
        LocalStop {
            receipts: Some(1),
            ..empty
        },
        LocalStop {
            cleanup_debt: Some(1),
            ..empty
        },
        LocalStop {
            agent_origin: None,
            sandbox_origin: None,
            ..empty
        },
        LocalStop {
            sandbox_origin: Some("other"),
            ..empty
        },
        LocalStop {
            sandbox_status: "reviving",
            ..empty
        },
        LocalStop {
            worktree_status: "ready",
            ..empty
        },
        LocalStop {
            reserved_profile: None,
            ..empty
        },
        LocalStop {
            reserved_profile: Some(("profile", 3)),
            ..empty
        },
    ] {
        assert!(!local_stop(invalid));
    }
    for position in 0..11 {
        let mut changed = empty;
        changed.runtime_evidence[position] = true;
        assert!(!local_stop(changed));
    }
    for position in 0..10 {
        let mut changed = empty;
        changed.journal_markers[position] = true;
        assert!(!local_stop(changed));
    }
}
