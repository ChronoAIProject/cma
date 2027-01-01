use cma_sandbox_contract::prompt_permission::{
    attach_permission, delivery_seconds, permission_step, prompt_attempt, settled_prompt_attempt,
    AttachPermission, PermissionStep, PermissionWrite, PromptAttempt,
};

#[test]
fn a_permission_is_confirmed_only_where_one_is_open() {
    for open in [None, Some(false), Some(true)] {
        assert_eq!(permission_step(false, open), PermissionStep::Settled);
    }
    for (open, step) in [
        (None, PermissionStep::Unknown),
        (Some(false), PermissionStep::Settled),
        (Some(true), PermissionStep::Confirm),
    ] {
        assert_eq!(permission_step(true, open), step);
    }
}

#[test]
fn ordinary_and_extended_frames_use_the_original_deadlines() {
    assert_eq!(delivery_seconds(false), 2);
    assert_eq!(delivery_seconds(true), 15);
}

#[test]
fn only_an_acknowledged_write_lets_a_prompt_begin() {
    use AttachPermission::{Confirmed, Settled, Unconfirmed};
    use PermissionWrite::{Acknowledged, NotTried, Refused, Unanswered};
    for write in [NotTried, Acknowledged, Refused, Unanswered] {
        let confirmed = if write == Acknowledged {
            Confirmed
        } else {
            Unconfirmed
        };
        for (step, permission) in [
            (PermissionStep::Settled, Settled),
            (PermissionStep::Confirm, confirmed),
            (PermissionStep::Unknown, Unconfirmed),
        ] {
            assert_eq!(attach_permission(step, write), permission);
            let begins = prompt_attempt(permission) == PromptAttempt::Begin;
            assert_eq!(begins, permission != Unconfirmed);
            assert_eq!(settled_prompt_attempt(step, write) == PromptAttempt::Begin, begins);
        }
    }
}
