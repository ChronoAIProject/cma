use cma_core_store::agent_commands::queued_withdrawal::rules::{
    next_withdrawal, NextWithdrawal, WithdrawalEnd,
};
use vstd::prelude::*;

verus! {
    pub fn an_unknown_withdrawal_is_answered_only_from_its_receipt(transient: bool, duplicate: bool, stored: bool) {
        let driver = next_withdrawal(WithdrawalEnd::Driver { transient, duplicate });
        let aborted = next_withdrawal(WithdrawalEnd::CommitAborted);
        let failed = next_withdrawal(WithdrawalEnd::CommitFailed);
        let unknown = next_withdrawal(WithdrawalEnd::CommitUnknown { stored });
        assert((driver == NextWithdrawal::AfterYield) == (transient || duplicate) && (driver == NextWithdrawal::Unavailable) == !(transient || duplicate) && aborted == NextWithdrawal::AtOnce && failed == NextWithdrawal::Unavailable && (unknown == NextWithdrawal::Answer) == stored && (unknown == NextWithdrawal::Unavailable) == !stored); // checks withdrawal_attempt_rule with queued_withdrawal_client::an_unknown_withdrawal_is_answered_only_from_its_receipt in queued_withdrawal::an_unknown_withdrawal_is_answered_only_from_its_receipt
    }
}
