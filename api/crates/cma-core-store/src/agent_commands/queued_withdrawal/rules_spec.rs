verus! {
    pub open spec fn withdrawal_attempt_rule(end: WithdrawalEnd, next: NextWithdrawal) -> bool {
        next == match end {
            WithdrawalEnd::Driver { transient, duplicate } => if transient || duplicate { NextWithdrawal::AfterYield } else { NextWithdrawal::Unavailable },
            WithdrawalEnd::CommitAborted => NextWithdrawal::AtOnce,
            WithdrawalEnd::CommitFailed => NextWithdrawal::Unavailable,
            WithdrawalEnd::CommitUnknown { stored } => if stored { NextWithdrawal::Answer } else { NextWithdrawal::Unavailable },
        }
    }
}
