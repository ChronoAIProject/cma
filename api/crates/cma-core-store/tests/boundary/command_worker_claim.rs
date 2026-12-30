use cma_core_store::command_worker_claim::rules::*;

#[test]
fn stale_work_does_not_hold_the_lane_and_controls_can_pass_a_hold() {
    assert_eq!(
        candidate(false, true, true, true),
        Candidate::Skip {
            message_held: false
        }
    );
    assert_eq!(
        candidate(true, false, false, false),
        Candidate::Check { message_held: true }
    );
    assert_eq!(
        candidate(true, false, false, true),
        Candidate::Skip { message_held: true }
    );
    assert_eq!(
        candidate(false, false, true, true),
        Candidate::Skip { message_held: true }
    );
    assert_eq!(
        candidate(false, false, false, true),
        Candidate::Check {
            message_held: false
        }
    );
}

#[test]
fn unmatched_parent_write_requires_presence_read() {
    assert_eq!(parent_fence(false), Parent::ReadPresence);
    assert_eq!(parent_fence(true), Parent::Current);
}
