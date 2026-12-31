use cma_core_store::segment_response_window::rules::{
    binding_matches, response_window_end, response_window_open, response_window_plan,
    response_window_witness, Lineage, WindowPlan, WindowWitness,
};

#[test]
fn bound_window_requires_exact_incarnation_and_ownership() {
    let requested = Lineage {
        agent: "agt",
        created_at: "at",
        owner: "owner",
        workspace: "ws",
        sandbox: "sbx",
        worktree: "tree",
        creation_worktree: "original",
    };
    assert!(binding_matches("agt", requested, requested));
    assert!(!binding_matches("other", requested, requested));
    for changed in [
        Lineage {
            agent: "other",
            ..requested
        },
        Lineage {
            created_at: "later",
            ..requested
        },
        Lineage {
            owner: "other",
            ..requested
        },
        Lineage {
            workspace: "other",
            ..requested
        },
        Lineage {
            sandbox: "other",
            ..requested
        },
        Lineage {
            worktree: "other",
            ..requested
        },
        Lineage {
            creation_worktree: "other",
            ..requested
        },
    ] {
        assert!(!binding_matches("agt", requested, changed));
    }
}

#[test]
fn window_plan_bounds_lookups_and_prioritizes_untrusted_history() {
    use WindowPlan::{Conflict, HeaderOnly, Read, Untrusted};
    assert_eq!(response_window_plan(false, Some(0), 8, 4), Untrusted);
    assert_eq!(response_window_plan(true, None, 8, 4), HeaderOnly);
    assert_eq!(response_window_plan(true, Some(0), 8, 4), Conflict);
    assert_eq!(response_window_plan(true, Some(9), 8, 4), Conflict);
    assert_eq!(
        response_window_plan(true, Some(5), 8, 4),
        Read {
            turn: 5,
            after: 4,
            limit: 8
        }
    );
    assert_eq!(
        response_window_plan(true, Some(5), 20, 4),
        Read {
            turn: 5,
            after: 4,
            limit: 9
        }
    );
    assert_eq!(
        response_window_plan(true, Some(u64::MAX), u64::MAX, 4),
        Read {
            turn: u64::MAX,
            after: u64::MAX - 1,
            limit: u64::MAX,
        }
    );
}

#[test]
fn model_fallback_precedes_next_turn_verification() {
    use WindowWitness::{Conflict, MissingModel, Verified};
    assert_eq!(
        response_window_witness(5, None, Some(7), None),
        MissingModel
    );
    assert_eq!(
        response_window_witness(5, Some(4), Some(7), Some(7)),
        MissingModel
    );
    assert_eq!(response_window_witness(5, Some(5), Some(7), None), Conflict);
    assert_eq!(
        response_window_witness(5, Some(5), Some(7), Some(8)),
        Conflict
    );
    assert_eq!(
        response_window_witness(5, Some(5), Some(7), Some(7)),
        Verified
    );
    assert_eq!(response_window_witness(5, Some(5), None, None), Verified);
}

#[test]
fn a_missing_next_turn_requires_reading_through_the_head() {
    assert_eq!(response_window_end(None, 9, 10), None);
    assert_eq!(response_window_end(None, 10, 10), Some(10));
    assert_eq!(response_window_end(Some(8), 9, 10), Some(8));
}

#[test]
fn a_window_needs_the_reader_and_the_selected_agent() {
    assert!(response_window_open(true, || true));
    assert!(!response_window_open(true, || false));
    // The Agent selection is not asked while the bounded reader is off.
    assert!(!response_window_open(false, || panic!(
        "selection was read"
    )));
}
