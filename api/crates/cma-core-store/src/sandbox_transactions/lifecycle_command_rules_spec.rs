verus! {

pub open spec fn command_target_rule(
    held: (&str, &str), named: (&str, &str), revision: u64, expected: Option<u64>, target: CommandTarget,
) -> bool {
    let same = held.0@ == named.0@ && held.1@ == named.1@;
    match target {
        CommandTarget::Missing => !same,
        CommandTarget::Changed => same && (expected matches Some(expected) && expected != revision),
        CommandTarget::Held => same && (expected is None || expected == Some(revision)),
    }
}

pub open spec fn command_is_fresh(action: CommandAction, status: SandboxStatus) -> bool {
    match action {
        CommandAction::Pause => status is Active,
        CommandAction::Revive => status is Paused,
    }
}

#[verifier::prophetic]
pub open spec fn fresh_command_rule<F: FnOnce(CommandAction) -> bool>(
    action: CommandAction, status: SandboxStatus, eligible: F, fresh: FreshCommand,
) -> bool {
    match fresh {
        FreshCommand::Continue => !command_is_fresh(action, status),
        FreshCommand::NotEligible => command_is_fresh(action, status) && eligible.ensures((action,), false),
        FreshCommand::Start { request, kind } => {
            &&& command_is_fresh(action, status) && eligible.ensures((action,), true)
            &&& match action {
                CommandAction::Pause => request is Pause && kind is PauseSandbox,
                CommandAction::Revive => request is Revive && kind is ReviveSandbox,
            }
        },
    }
}

pub open spec fn command_payer_rule(action: CommandAction, asks: bool) -> bool {
    asks <==> action is Revive
}

pub open spec fn command_attempts_rule(origin: CommandOrigin, attempts: usize) -> bool {
    attempts == if origin is LostRevive { TRANSACTION_ATTEMPTS } else { 1usize }
}

pub open spec fn unstaged_pause_rule(hold: CreditHold, origin: CommandOrigin, answer: UnstagedPause) -> bool {
    answer is NotEligible <==> hold is Busy && origin is Control
}

pub open spec fn command_commit_rule<T, R, E>(
    commit: CommitResolution<E>, result: T, receipt: R, step: CommandCommit<T, R, E>,
) -> bool {
    match commit {
        CommitResolution::Committed => step == CommandCommit::Written(result),
        CommitResolution::Retry(_) => step is Repeat,
        CommitResolution::Unknown(error) => step == CommandCommit::Unknown(result, receipt, error),
        CommitResolution::Failed(error) => step == CommandCommit::Failed(error),
    }
}

pub open spec fn revive_readmission_rule(origin: CommandOrigin, readmits: bool) -> bool {
    readmits <==> origin is LostRevive
}

pub open spec fn cancellation_cause_rule(cancels_pause: bool, cause: Option<RollbackCause>) -> bool {
    match cause {
        Some(cause) => cancels_pause && cause is EffectRefused,
        None => !cancels_pause,
    }
}

pub open spec fn command_started_rule(answer: CommandAnswer, started: bool) -> bool {
    started <==> answer is Scheduled
}

} // verus!
