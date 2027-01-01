use cma_conversation_service::agent_command_worker::lease_attempt::{
    lease_attempt_budget, lease_reply_action, lease_retry_warning, LeaseAttemptBudget, LeaseReply,
    LeaseReplyAction, LeaseTransientReason,
};

#[test]
fn renew_only_inside_the_confirmed_window() {
    assert_eq!(lease_attempt_budget(0, 5), LeaseAttemptBudget::Expired);
    assert_eq!(lease_attempt_budget(4, 5), LeaseAttemptBudget::Remaining);
    assert_eq!(lease_attempt_budget(5, 5), LeaseAttemptBudget::Configured);
    assert_eq!(lease_attempt_budget(12, 5), LeaseAttemptBudget::Configured);
}

#[test]
fn only_transient_replies_retry_and_retain_reason_and_count() {
    assert_eq!(
        lease_reply_action(LeaseReply::<u64>::Confirmed, 7),
        LeaseReplyAction::ReadConfirmedClock,
    );
    assert_eq!(
        lease_reply_action(
            LeaseReply::<u64>::Transient(LeaseTransientReason::Timeout),
            0
        ),
        LeaseReplyAction::Retry {
            reason: LeaseTransientReason::Timeout,
            failures: 1
        },
    );
    assert_eq!(
        lease_reply_action(
            LeaseReply::<u64>::Transient(LeaseTransientReason::Unavailable),
            u32::MAX
        ),
        LeaseReplyAction::Retry {
            reason: LeaseTransientReason::Unavailable,
            failures: u32::MAX
        },
    );
    assert_eq!(
        lease_reply_action(LeaseReply::Refused("stale claim"), 8),
        LeaseReplyAction::Abort("stale claim"),
    );
}

#[test]
fn warn_only_for_the_first_failure() {
    assert!(!lease_retry_warning(0));
    assert!(lease_retry_warning(1));
    assert!(!lease_retry_warning(2));
}
