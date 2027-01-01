use cma_core_store::sandbox_transactions::aggregate_commit::rules::one_judgement;
use cma_core_store::sandbox_transactions::lifecycle_command_rules::{
    cancellation_cause, command_asks_payer, command_attempts, command_started, command_target,
    fresh_command, fresh_command_rule, revive_readmits_agents, unstaged_pause,
    command_commit, CommandCommit, CreditHold, CommandAction, CommandAnswer, CommandOrigin, CommandTarget, FreshCommand, UnstagedPause,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::admission::AdmissionRequest;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn a_command_reaches_only_its_own_sandbox() {
        proof { reveal_strlit("one"); reveal_strlit("two"); }
        let own = ("one", "one");
        let held = command_target(own, own, 7, None);
        let exact = command_target(own, own, 7, Some(7));
        let changed = command_target(own, own, 7, Some(6));
        let sandbox = command_target(own, ("two", "one"), 7, Some(6));
        let owner = command_target(own, ("one", "two"), 7, Some(7));
        assert("one"@.len() == 3 && "two"@.len() == 3 && "one"@[0] != "two"@[0]);
        assert(held is Held && exact is Held && changed is Changed && sandbox is Missing && owner is Missing); // checks command_target_rule with lifecycle_command_client::a_command_reaches_only_its_own_sandbox in lifecycle_command::a_command_reaches_only_its_own_sandbox
    }

    pub fn only_an_eligible_sandbox_starts_an_operation<F: Copy + FnOnce(CommandAction) -> bool, G: FnOnce(CommandAction) -> bool>(eligible: F, blocked: G)
        requires
            eligible.requires((CommandAction::Pause,)), one_judgement(eligible, CommandAction::Pause), eligible.ensures((CommandAction::Pause,), true),
            eligible.requires((CommandAction::Revive,)), one_judgement(eligible, CommandAction::Revive), eligible.ensures((CommandAction::Revive,), true),
            blocked.requires((CommandAction::Pause,)), one_judgement(blocked, CommandAction::Pause), blocked.ensures((CommandAction::Pause,), false),
    {
        let pause = fresh_command(CommandAction::Pause, SandboxStatus::Active, eligible);
        let revive = fresh_command(CommandAction::Revive, SandboxStatus::Paused, eligible);
        let busy = fresh_command(CommandAction::Pause, SandboxStatus::Active, blocked);
        let again = fresh_command(CommandAction::Pause, SandboxStatus::Paused, |action: CommandAction| -> (eligible: bool) requires false, { true });
        let cancel = fresh_command(CommandAction::Revive, SandboxStatus::Pausing, |action: CommandAction| -> (eligible: bool) requires false, { true });
        assert(pause == (FreshCommand::Start { request: AdmissionRequest::Pause, kind: MajorOpKind::PauseSandbox }) && revive == (FreshCommand::Start { request: AdmissionRequest::Revive, kind: MajorOpKind::ReviveSandbox }) && busy is NotEligible && again is Continue && cancel is Continue); // checks fresh_command_rule with lifecycle_command_client::only_an_eligible_sandbox_starts_an_operation in lifecycle_command::only_an_eligible_sandbox_starts_an_operation
    }

    pub fn only_a_revive_asks_its_payer() {
        let revive = command_asks_payer(CommandAction::Revive);
        let pause = command_asks_payer(CommandAction::Pause);
        assert(revive && !pause); // checks command_payer_rule with lifecycle_command_client::only_a_revive_asks_its_payer in lifecycle_command::only_a_revive_asks_its_payer
    }

    pub fn only_a_lost_revive_runs_again() {
        let caller = command_attempts(CommandOrigin::Caller);
        let control = command_attempts(CommandOrigin::Control);
        let lost = command_attempts(CommandOrigin::LostRevive);
        assert(caller == 1 && control == 1 && lost == 5); // checks command_attempts_rule with lifecycle_command_client::only_a_lost_revive_runs_again in lifecycle_command::only_a_lost_revive_runs_again
    }

    pub fn a_busy_pause_answers_its_control() {
        let control = unstaged_pause(CreditHold::Busy, CommandOrigin::Control);
        let caller = unstaged_pause(CreditHold::Busy, CommandOrigin::Caller);
        let standing = unstaged_pause(CreditHold::StandingUnconfirmed, CommandOrigin::Control);
        let lost = unstaged_pause(CreditHold::Busy, CommandOrigin::LostRevive);
        let refused = unstaged_pause(CreditHold::StandingUnconfirmed, CommandOrigin::Caller);
        let other = unstaged_pause(CreditHold::StandingUnconfirmed, CommandOrigin::LostRevive);
        assert(control is NotEligible && caller is Conflict && standing is Conflict && lost is Conflict && refused is Conflict && other is Conflict); // checks unstaged_pause_rule with lifecycle_command_client::a_busy_pause_answers_its_control in lifecycle_command::a_busy_pause_answers_its_control
    }

    pub fn only_a_lost_revive_readmits_agents() {
        let lost = revive_readmits_agents(CommandOrigin::LostRevive);
        let caller = revive_readmits_agents(CommandOrigin::Caller);
        let control = revive_readmits_agents(CommandOrigin::Control);
        assert(lost && !caller && !control); // checks revive_readmission_rule with lifecycle_command_client::only_a_lost_revive_readmits_agents in lifecycle_command::only_a_lost_revive_readmits_agents
    }

    pub fn only_a_cancelled_pause_names_a_cause() {
        let pause = cancellation_cause(true);
        let update = cancellation_cause(false);
        assert(pause == Some(RollbackCause::EffectRefused) && update is None); // checks cancellation_cause_rule with lifecycle_command_client::only_a_cancelled_pause_names_a_cause in lifecycle_command::only_a_cancelled_pause_names_a_cause
    }

    pub fn only_a_new_operation_counts_as_started() {
        let now = command_started(CommandAnswer::Scheduled);
        let before = command_started(CommandAnswer::AlreadyScheduled);
        let done = command_started(CommandAnswer::AlreadySatisfied);
        let refused = command_started(CommandAnswer::NotEligible);
        assert(now && !before && !done && !refused); // checks command_started_rule with lifecycle_command_client::only_a_new_operation_counts_as_started in lifecycle_command::only_a_new_operation_counts_as_started
    }

    pub fn a_command_reads_back_only_an_unknown_commit(result: u64, receipt: u32, error: u8) {
        let written = command_commit(CommitResolution::<u8>::Committed, result, receipt);
        let retry = command_commit(CommitResolution::Retry(error), result, receipt);
        let failed = command_commit(CommitResolution::Failed(error), result, receipt);
        let unknown = command_commit(CommitResolution::Unknown(error), result, receipt);
        assert(written == CommandCommit::Written(result) && retry is Repeat && failed == CommandCommit::Failed(error) && unknown == CommandCommit::Unknown(result, receipt, error)); // checks command_commit_rule with lifecycle_command_client::a_command_reads_back_only_an_unknown_commit in lifecycle_command::a_command_reads_back_only_an_unknown_commit
    }

    /// The same inputs have one answer.
    proof fn fresh_command_has_one_answer<F: FnOnce(CommandAction) -> bool>(
        action: CommandAction, status: SandboxStatus, eligible: F, one: FreshCommand, other: FreshCommand,
    )
        requires
            one_judgement(eligible, action),
            fresh_command_rule(action, status, eligible, one),
            fresh_command_rule(action, status, eligible, other),
        ensures one == other
    {
    }
}
