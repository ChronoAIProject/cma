use cma_core_store::sandbox_transactions::aggregate_commit::rules::{
    aggregate_refusal, body_failure, child_rows_are_stored, commit_wakes, one_comparison, one_judgement, readback_next, repair_is_measured, row_is_stored, save_payer, seal_wakes,
    AggregateChange, AggregateEvent, AggregateOrigin, AggregateRefusal, CommitWakes, FoundPart, ReadbackNext, SavePayer,
};
use cma_core_store::sandbox_transactions::phase_write_rules::PhaseResult;
use cma_core_store::sandbox_transactions::repository_failure::rules::SealAnswer;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {
    pub fn a_commit_wakes_only_who_has_work() {
        let quiet = CommitWakes { sandbox: false, agents: false, workspaces: false };
        let own = CommitWakes { sandbox: true, ..quiet };
        let begins = AggregateEvent::StatusChanged { from: SandboxStatus::Provisioning, to: SandboxStatus::Active };
        let created = commit_wakes(AggregateChange::Children, false);
        let sealed = commit_wakes(AggregateChange::Children, true);
        let started = commit_wakes(AggregateChange::Sandbox { has_operation: false, status: SandboxStatus::Active, key_delivered: true, event: begins }, false);
        let keyless = commit_wakes(AggregateChange::Sandbox { has_operation: false, status: SandboxStatus::Active, key_delivered: false, event: begins }, false);
        let steady = commit_wakes(AggregateChange::Sandbox { has_operation: false, status: SandboxStatus::Active, key_delivered: true, event: AggregateEvent::StatusChanged { from: SandboxStatus::Active, to: SandboxStatus::Active } }, false);
        let renamed = commit_wakes(AggregateChange::Sandbox { has_operation: false, status: SandboxStatus::Active, key_delivered: true, event: AggregateEvent::Other }, false);
        let paused = commit_wakes(AggregateChange::Sandbox { has_operation: false, status: SandboxStatus::Paused, key_delivered: true, event: begins }, false);
        let working = commit_wakes(AggregateChange::Sandbox { has_operation: true, status: SandboxStatus::Paused, key_delivered: true, event: AggregateEvent::Other }, false);
        let ready = commit_wakes(AggregateChange::Workspace { names_runtime: false, status: WorkspaceStatus::Ready, event: AggregateEvent::WorkspaceReady }, false);
        let silent = commit_wakes(AggregateChange::Workspace { names_runtime: false, status: WorkspaceStatus::Ready, event: AggregateEvent::Other }, false);
        let early = commit_wakes(AggregateChange::Workspace { names_runtime: false, status: WorkspaceStatus::Preparing, event: AggregateEvent::WorkspaceReady }, false);
        let failed = commit_wakes(AggregateChange::Workspace { names_runtime: true, status: WorkspaceStatus::Failed, event: AggregateEvent::Other }, false);
        let retired = commit_wakes(AggregateChange::Workspace { names_runtime: false, status: WorkspaceStatus::Failed, event: AggregateEvent::Other }, true);
        assert(created == quiet && sealed == own && started == (CommitWakes { sandbox: false, agents: true, workspaces: true }) && keyless == quiet && steady == quiet && renamed == quiet && paused == quiet && working == own && ready == (CommitWakes { agents: true, ..quiet }) && silent == quiet && early == quiet && failed == own && retired == own); // checks commit_wakes_rule with aggregate_commit_client::a_commit_wakes_only_who_has_work in aggregate_commit::a_commit_wakes_only_who_has_work
    }

    pub fn only_a_launch_repair_is_measured() {
        let again = AggregateEvent::StatusChanged { from: SandboxStatus::Failed, to: SandboxStatus::Provisioning };
        let repair = repair_is_measured(AggregateOrigin::Trigger, SandboxStatus::Provisioning, again);
        let manual = repair_is_measured(AggregateOrigin::Manual, SandboxStatus::Provisioning, again);
        let lifecycle = repair_is_measured(AggregateOrigin::Lifecycle, SandboxStatus::Provisioning, again);
        let ended = repair_is_measured(AggregateOrigin::Trigger, SandboxStatus::Failed, again);
        let revived = repair_is_measured(AggregateOrigin::Trigger, SandboxStatus::Provisioning, AggregateEvent::StatusChanged { from: SandboxStatus::Paused, to: SandboxStatus::Provisioning });
        let active = repair_is_measured(AggregateOrigin::Trigger, SandboxStatus::Provisioning, AggregateEvent::StatusChanged { from: SandboxStatus::Failed, to: SandboxStatus::Active });
        let steady = repair_is_measured(AggregateOrigin::Trigger, SandboxStatus::Provisioning, AggregateEvent::Other);
        assert(repair && !manual && !lifecycle && !ended && !revived && !active && !steady); // checks measured_repair_rule with aggregate_commit_client::only_a_launch_repair_is_measured in aggregate_commit::only_a_launch_repair_is_measured
    }

    pub fn a_save_reads_one_payer<L, P>(launch: L, proof: P) where L: Copy, P: Copy {
        let again = AggregateEvent::StatusChanged { from: SandboxStatus::Failed, to: SandboxStatus::Provisioning };
        let both = save_payer(AggregateOrigin::Trigger, SandboxStatus::Provisioning, again, launch, Some(proof));
        let repair = save_payer(AggregateOrigin::Trigger, SandboxStatus::Provisioning, again, launch, None::<P>);
        let command = save_payer(AggregateOrigin::Trigger, SandboxStatus::Provisioning, AggregateEvent::Other, launch, Some(proof));
        let manual = save_payer(AggregateOrigin::Manual, SandboxStatus::Provisioning, again, launch, Some(proof));
        let neither = save_payer(AggregateOrigin::Trigger, SandboxStatus::Provisioning, AggregateEvent::Other, launch, None::<P>);
        let ghost launched = both == SavePayer::<L, P>::Launch(launch) && repair == SavePayer::<L, P>::Launch(launch);
        let ghost named = command == SavePayer::<L, P>::Command(proof) && manual == SavePayer::<L, P>::Command(proof);
        assert(launched && named && neither is Nobody); // checks save_payer_rule with aggregate_commit_client::a_save_reads_one_payer in aggregate_commit::a_save_reads_one_payer
    }

    pub fn a_refusal_is_not_repeated<D, F: FnOnce(D) -> bool, G: FnOnce(D) -> bool>(lost: D, broken: D, repeatable: F, final_one: G)
        requires
            repeatable.requires((lost,)), one_judgement(repeatable, lost), repeatable.ensures((lost,), true),
            final_one.requires((broken,)), one_judgement(final_one, broken), final_one.ensures((broken,), false),
    {
        let refused = body_failure(None, |error: D| -> (again: bool) requires false, { true });
        let again = body_failure(Some(lost), repeatable);
        let failed = body_failure(Some(broken), final_one);
        assert(refused is Refused && again == (PhaseResult::WriteFailed { transient: true }) && failed == (PhaseResult::WriteFailed { transient: false })); // checks body_failure_rule with aggregate_commit_client::a_refusal_is_not_repeated in aggregate_commit::a_refusal_is_not_repeated
    }

    pub fn a_new_row_is_confirmed_as_it_was_written<T, F: Copy + FnOnce(&T, &T) -> bool>(own: &T, changed: &T, same: F)
        requires
            same.requires((own, own)), one_comparison(same, own, own), same.ensures((own, own), true),
            same.requires((changed, own)), one_comparison(same, changed, own), same.ensures((changed, own), false),
    {
        let stored = row_is_stored(Some(own), own, same);
        let edited = row_is_stored(Some(changed), own, same);
        let missing = row_is_stored(None, own, |stored: &T, written: &T| -> (same: bool) requires false, { true });
        assert(stored && !edited && !missing); // checks stored_row_rule with aggregate_commit_client::a_new_row_is_confirmed_as_it_was_written in aggregate_commit::a_new_row_is_confirmed_as_it_was_written
    }

    pub fn a_sent_commit_stays_unresolved(transient: bool) {
        let unknown = aggregate_refusal(PhaseResult::CommitUnknown);
        let failed = aggregate_refusal(PhaseResult::CommitFailed);
        let unstarted = aggregate_refusal(PhaseResult::StartFailed { transient });
        let unwritten = aggregate_refusal(PhaseResult::WriteFailed { transient });
        let refused = aggregate_refusal(PhaseResult::Refused);
        assert(unknown is Unresolved && failed is Unresolved && unstarted is Store && unwritten is Store && refused is Store); // checks aggregate_refusal_rule with aggregate_commit_client::a_sent_commit_stays_unresolved in aggregate_commit::a_sent_commit_stays_unresolved
    }

    pub fn only_a_new_seal_wakes_the_sandbox(purge_after: &str) {
        let sealed = seal_wakes(Some(SealAnswer::Sealed));
        let replayed = seal_wakes(Some(SealAnswer::Replayed));
        let retired = seal_wakes(Some(SealAnswer::Retired(purge_after)));
        let none = seal_wakes(None);
        assert(sealed && !replayed && !retired && !none); // checks seal_wakes_rule with aggregate_commit_client::only_a_new_seal_wakes_the_sandbox in aggregate_commit::only_a_new_seal_wakes_the_sandbox
    }

    pub fn a_readback_needs_every_part(sealed: bool) {
        let repair = readback_next(FoundPart::Repair(true));
        let no_repair = readback_next(FoundPart::Repair(false));
        let command = readback_next(FoundPart::Command(true));
        let no_command = readback_next(FoundPart::Command(false));
        let rows = readback_next(FoundPart::Rows(true));
        let no_rows = readback_next(FoundPart::Rows(false));
        let event = readback_next(FoundPart::Event { found: true, sealed: false });
        let before_seal = readback_next(FoundPart::Event { found: true, sealed: true });
        let no_event = readback_next(FoundPart::Event { found: false, sealed });
        let seal = readback_next(FoundPart::Seal(true));
        let no_seal = readback_next(FoundPart::Seal(false));
        assert(repair is Command && no_repair is Missing && command is Rows && no_command is Missing && rows is Event && no_rows is Missing && event is Confirmed && before_seal is Seal && no_event is Missing && seal is Confirmed && no_seal is Missing); // checks readback_next_rule with aggregate_commit_client::a_readback_needs_every_part in aggregate_commit::a_readback_needs_every_part
    }

    pub fn both_children_are_stored_as_written(worktree: &u64, agent: &u64, other: &u64)
        requires *other != *worktree, *other != *agent,
    {
        let same = |stored: &u64, written: &u64| -> (equal: bool) ensures equal == (*stored == *written), { *stored == *written };
        let both = child_rows_are_stored((Some(worktree), worktree), same, (Some(agent), agent), same);
        let moved = child_rows_are_stored((Some(other), worktree), same, (Some(agent), agent), same);
        let changed = child_rows_are_stored((Some(worktree), worktree), same, (Some(other), agent), same);
        let missing = child_rows_are_stored((Some(worktree), worktree), same, (None, agent), same);
        assert(both && !moved && !changed && !missing); // checks stored_children_rule with aggregate_commit_client::both_children_are_stored_as_written in aggregate_commit::both_children_are_stored_as_written
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::aggregate_commit::rules::*;

    /// The same inputs have one answer.
    proof fn body_failure_has_one_answer<D, Call1: FnOnce(D) -> bool>(
        failure: Option<D>, repeatable: Call1, one: PhaseResult, other: PhaseResult,
    )
        requires
            failure is Some ==> repeatable.requires((failure->0,)) && one_judgement(repeatable, failure->0),
            body_failure_rule(failure, repeatable, one),
            body_failure_rule(failure, repeatable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn row_is_stored_has_one_answer<T, Call2: FnOnce(&T, &T) -> bool>(
        stored: Option<&T>, written: &T, same: Call2, one: bool, other: bool,
    )
        requires
            stored is Some ==> same.requires((stored->0, written)) && one_comparison(same, stored->0, written),
            stored_row_rule(stored, written, same, one),
            stored_row_rule(stored, written, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn child_rows_are_stored_has_one_answer<W, A, Call1: FnOnce(&W, &W) -> bool, Call3: FnOnce(&A, &A) -> bool>(
        worktree: (Option<&W>, &W), same_worktree: Call1, agent: (Option<&A>, &A), same_agent: Call3, one: bool, other: bool,
    )
        requires
            worktree.0 is Some ==> same_worktree.requires((worktree.0->0, worktree.1)) && one_comparison(same_worktree, worktree.0->0, worktree.1),
            agent.0 is Some ==> same_agent.requires((agent.0->0, agent.1)) && one_comparison(same_agent, agent.0->0, agent.1),
            stored_children_rule(worktree, same_worktree, agent, same_agent, one),
            stored_children_rule(worktree, same_worktree, agent, same_agent, other),
        ensures
            one == other,
    {
    }
}
