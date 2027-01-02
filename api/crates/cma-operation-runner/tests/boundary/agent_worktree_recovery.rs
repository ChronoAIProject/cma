use cma_operation_runner::agent_worktree_recovery::*;
use cma_sandbox_domain::{SandboxModelError, status::WorktreeStatus};
use std::cell::RefCell;

#[test]
fn recovery_spellings_are_exact() {
    assert!(recovery_operation_valid(&[b'a'; 128]));
    for rejected in [&[][..], &[b'a'; 129], b"x/y", "é".as_bytes()] {
        assert!(!recovery_operation_valid(rejected));
    }
    assert!(recovery_operation_valid(b"A-z_09"));

    for (class, detail, indeterminate, numbered) in [
        (
            "agent_runtime_rejected",
            "runtime_mutation_outcome_unknown: ",
            true,
            false,
        ),
        (
            "agent_runtime_rejected",
            "agent_worktree_checkout_retained: ",
            true,
            true,
        ),
        (
            "agent_runtime_rejected",
            "agent_worktree_checkout_retained: x",
            true,
            true,
        ),
        (
            "agent_runtime_rejected",
            "agent_worktree_checkout_retained:",
            false,
            false,
        ),
        (
            "agent_runtime_rejected",
            "runtime_mutation_outcome_unknown:",
            false,
            false,
        ),
        ("wrong", "agent_worktree_checkout_retained: x", false, false),
        ("wrong", "runtime_mutation_outcome_unknown: x", false, false),
    ] {
        assert_eq!(
            recovery_indeterminate_failure(class, detail.as_bytes()),
            indeterminate
        );
        assert_eq!(
            recovery_numbered_failure(class, detail.as_bytes()),
            numbered
        );
    }
}

#[test]
fn recovery_rows_keep_actual_identity_and_counters() {
    let agent = RecoveryAgent {
        id: "agt",
        workspace: "wks",
        sandbox: "sbx",
        owner: "owner",
        revision: 8,
        log_sequence: 6,
        next_fence: 5,
    };
    let original = RecoveryOriginal {
        workspace: "wks",
        sandbox: "sbx",
        owner: "owner",
        agent: Some("agt"),
        status: WorktreeStatus::Failed,
        revision: 1,
        branch: "cma/wt-+01",
        name: "wt-+01",
        base: "base",
    };
    assert!(recovery_original_valid(agent, original, Some(0), "owner"));
    assert!(!recovery_original_valid(agent, original, None, "owner"));
    assert!(!recovery_original_valid(agent, original, Some(0), ""));
    for changed in [
        RecoveryOriginal {
            workspace: "other",
            ..original
        },
        RecoveryOriginal {
            sandbox: "other",
            ..original
        },
        RecoveryOriginal {
            owner: "other",
            ..original
        },
        RecoveryOriginal {
            agent: None,
            ..original
        },
        RecoveryOriginal {
            agent: Some("other"),
            ..original
        },
        RecoveryOriginal {
            status: WorktreeStatus::Ready,
            ..original
        },
        RecoveryOriginal {
            revision: 0,
            ..original
        },
        RecoveryOriginal {
            branch: "cma/wt-1",
            ..original
        },
        RecoveryOriginal {
            base: "",
            ..original
        },
    ] {
        assert!(!recovery_original_valid(agent, changed, Some(0), "owner"));
    }
    // The original predicate only rejected empty base, not whitespace.
    assert!(recovery_original_valid(
        agent,
        RecoveryOriginal {
            base: " ",
            ..original
        },
        Some(0),
        "owner"
    ));

    let link = RecoveryLink {
        operation: "key",
        original: "old",
        successor: "new",
    };
    assert!(recovery_counters_valid(agent, 7, 6, 4, link));
    for (revision, sequence, fence) in [(0, 6, 4), (8, 6, 4), (7, 7, 4), (7, 6, 0), (7, 6, 5)] {
        assert!(!recovery_counters_valid(
            agent, revision, sequence, fence, link
        ));
    }
    assert!(!recovery_counters_valid(
        agent,
        7,
        6,
        4,
        RecoveryLink {
            successor: "old",
            ..link
        }
    ));
}

#[test]
fn recovery_spelling_binds_the_original_receipt() {
    let home = b"/home/cma/";
    let name = b"wt-+01";
    let path = "/home/cma/répo/.worktrees/wt-+01".as_bytes();
    let (start, end) = recovery_workspace(path, home, name).unwrap();
    assert_eq!((start, end), (10, 15));
    assert_eq!(&path[start..end], "répo".as_bytes());
    assert_eq!(
        recovery_workspace(b"/home/cma/a/b/.worktrees/wt-+01", home, name),
        Some((10, 13))
    );
    for path in [
        b"/home/cma//.worktrees/wt-+01".as_slice(),
        b"/home/cma/a/.worktrees/wt-1",
        b"/home/cma/a/.worktrees/wt-+01/",
        b"/home/other/a/.worktrees/wt-+01",
        b"/home/cma/",
    ] {
        assert_eq!(recovery_workspace(path, home, name), None);
    }
    assert!(recovery_receipt_operation_matches(
        "worktree:répo:wt-+01:add:v1",
        "répo",
        "wt-+01"
    ));
    assert!(!recovery_receipt_operation_matches(
        "worktree:répo:wt-1:add:v1",
        "répo",
        "wt-+01"
    ));
    assert!(!recovery_receipt_operation_matches(
        "worktree:répo:wt-+01:remove:v1",
        "répo",
        "wt-+01"
    ));
}

#[test]
fn recovery_links_keep_prefix_predecessor_and_tail() {
    let first = RecoveryLink {
        operation: "first",
        original: "a",
        successor: "b",
    };
    let second = RecoveryLink {
        operation: "second",
        original: "b",
        successor: "c",
    };
    let third = RecoveryLink {
        operation: "third",
        original: "c",
        successor: "d",
    };
    assert!(recovery_prefix_valid(&[first, second], |prior| {
        recovery_distinct(*prior, third)
    }));
    let visits = RefCell::new(Vec::new());
    let repeat = RecoveryLink {
        operation: "first",
        ..third
    };
    assert!(!recovery_prefix_valid(&[first, second], |prior| {
        visits.borrow_mut().push(prior.operation);
        recovery_distinct(*prior, repeat)
    }));
    assert_eq!(visits.into_inner(), ["first"]);
    assert!(!recovery_distinct(
        first,
        RecoveryLink {
            original: "a",
            ..third
        }
    ));
    assert!(!recovery_distinct(
        first,
        RecoveryLink {
            successor: "a",
            ..third
        }
    ));
    assert!(recovery_edges_valid(0, 3, first, None, "d"));
    assert!(recovery_edges_valid(1, 3, second, Some("b"), "d"));
    assert!(recovery_edges_valid(2, 3, third, Some("c"), "d"));
    assert!(!recovery_edges_valid(2, 3, third, None, "d"));
    assert!(!recovery_edges_valid(2, 3, third, Some("a"), "d"));
    assert!(!recovery_edges_valid(2, 3, third, Some("c"), "c"));
    assert!(!recovery_edges_valid(3, 3, third, Some("c"), "d"));
}

#[test]
fn recovery_archive_checks_the_limit_before_visiting_actual_rows() {
    let error = || SandboxModelError::invalid_value("agent.work.worktree_recoveries");
    let visits = RefCell::new(Vec::new());
    let rows: Vec<_> = (0..64).collect::<Vec<u64>>();
    assert_eq!(
        validate_recovery_archive(&rows, |index, row| {
            visits.borrow_mut().push((index, *row));
            *row == index as u64
        }),
        Ok(())
    );
    assert_eq!(
        visits.into_inner(),
        (0..64).map(|i| (i, i as u64)).collect::<Vec<_>>()
    );
    assert_eq!(
        validate_recovery_archive(&[0u64; 65], |_, _| panic!("over limit must not visit rows")),
        Err(error())
    );
    assert_eq!(
        validate_recovery_archive::<u64, _>(&[], |_, _| panic!("empty must not visit rows")),
        Ok(())
    );

    let visits = RefCell::new(Vec::new());
    assert_eq!(
        validate_recovery_archive(&[0u64, 99, 2], |index, row| {
            visits.borrow_mut().push((index, *row));
            *row == index as u64
        }),
        Err(error())
    );
    assert_eq!(visits.into_inner(), [(0, 0), (1, 99)]);
}
