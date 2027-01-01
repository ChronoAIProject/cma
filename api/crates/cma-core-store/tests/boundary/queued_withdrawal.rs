use cma_core_store::agent_commands::queued_withdrawal::rules::{
    next_withdrawal, NextWithdrawal, WithdrawalEnd,
};

#[test]
fn an_unknown_withdrawal_is_answered_only_from_its_receipt() {
    for (end, next) in [
        (WithdrawalEnd::CommitAborted, NextWithdrawal::AtOnce),
        (WithdrawalEnd::CommitFailed, NextWithdrawal::Unavailable),
        (
            WithdrawalEnd::CommitUnknown { stored: true },
            NextWithdrawal::Answer,
        ),
        (
            WithdrawalEnd::CommitUnknown { stored: false },
            NextWithdrawal::Unavailable,
        ),
    ] {
        assert_eq!(next_withdrawal(end), next, "{end:?}");
    }
    for (transient, duplicate, next) in [
        (false, false, NextWithdrawal::Unavailable),
        (true, false, NextWithdrawal::AfterYield),
        (false, true, NextWithdrawal::AfterYield),
        (true, true, NextWithdrawal::AfterYield),
    ] {
        let end = WithdrawalEnd::Driver {
            transient,
            duplicate,
        };
        assert_eq!(next_withdrawal(end), next, "{end:?}");
    }
}
