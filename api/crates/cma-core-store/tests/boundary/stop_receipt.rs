use std::cell::Cell;

use cma_core_store::sandbox_transactions::stop_receipt_rules::{
    stop_parents_kept, StopParentRevisions,
};

#[test]
fn a_stop_keeps_its_agent_its_parents_and_its_runtime() {
    let revisions = StopParentRevisions {
        sandbox: 3,
        workspace: 5,
        worktree: 8,
    };
    let asked = Cell::new(0);
    let runtime = |same: bool| {
        let asked = &asked;
        move || {
            asked.set(asked.get() + 1);
            same
        }
    };
    assert!(stop_parents_kept(true, revisions, revisions, runtime(true)));
    assert!(!stop_parents_kept(
        true,
        revisions,
        revisions,
        runtime(false)
    ));
    assert_eq!(asked.get(), 2);
    assert!(!stop_parents_kept(
        false,
        revisions,
        revisions,
        runtime(true)
    ));
    for observed in [
        StopParentRevisions {
            sandbox: 4,
            ..revisions
        },
        StopParentRevisions {
            workspace: 6,
            ..revisions
        },
        StopParentRevisions {
            worktree: 9,
            ..revisions
        },
        StopParentRevisions {
            sandbox: 5,
            workspace: 3,
            ..revisions
        },
    ] {
        assert!(!stop_parents_kept(true, revisions, observed, runtime(true)));
        assert!(!stop_parents_kept(true, observed, revisions, runtime(true)));
    }
    // A moved parent is refused before the runtime is compared.
    assert_eq!(asked.get(), 2);
}
