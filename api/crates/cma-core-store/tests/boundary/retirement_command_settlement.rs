use cma_core_store::retirement_command_settlement::rules::*;

#[test]
fn active_turn_needs_a_strictly_later_cutoff() {
    assert!(!retirement_target("", 8, 9, false));
    assert!(!retirement_target("op", 8, 7, false));
    assert!(retirement_target("op", 8, 8, false));
    assert!(!retirement_target("op", 8, 8, true));
    assert!(retirement_target("op", 8, 9, true));
}

#[test]
fn retirement_cutoff_covers_both_admission_and_dispatch() {
    assert!(retirement_cutoff(8, None, 8));
    assert!(retirement_cutoff(7, Some(8), 8));
    assert!(!retirement_cutoff(9, None, 8));
    assert!(!retirement_cutoff(7, Some(9), 8));
}

#[test]
fn lane_checks_order_before_releasing_its_command() {
    assert_eq!(retirement_lane(9, 8, true), LanePlan::Corrupt);
    assert_eq!(retirement_lane(8, 8, true), LanePlan::Release);
    assert_eq!(retirement_lane(7, 8, false), LanePlan::Keep);
}

#[test]
fn only_unexecuted_commands_can_release_a_budget() {
    assert!(!release_unexecuted(true, Some(true)));
    assert!(!release_unexecuted(true, None));
    assert!(!release_unexecuted(false, Some(false)));
    assert!(release_unexecuted(false, Some(true)));
    assert!(release_unexecuted(false, None));
}

#[test]
fn prefetched_budget_requires_exact_retained_lineage() {
    let target = BudgetTarget {
        owner: "owner",
        agent: "agt",
        turn: 5,
        generation: Some(3),
    };
    let row = StoredBudget {
        owner: "owner",
        agent: "agt",
        turn: Some(5),
        generation: Some(3),
    };
    assert!(budget_matches(target, row));
    for foreign in [
        StoredBudget {
            owner: "other",
            ..row
        },
        StoredBudget {
            agent: "other",
            ..row
        },
        StoredBudget { turn: None, ..row },
        StoredBudget {
            turn: Some(6),
            ..row
        },
        StoredBudget {
            generation: None,
            ..row
        },
        StoredBudget {
            generation: Some(4),
            ..row
        },
    ] {
        assert!(!budget_matches(target, foreign));
    }
}

#[test]
fn interrupt_filter_keeps_the_old_revision_and_record_advances_once() {
    assert_eq!(interrupt_revision(7), Some((7, 8)));
    assert_eq!(
        interrupt_revision(i64::MAX as u64),
        Some((i64::MAX, i64::MAX as u64 + 1))
    );
    assert_eq!(interrupt_revision(i64::MAX as u64 + 1), None);
}
