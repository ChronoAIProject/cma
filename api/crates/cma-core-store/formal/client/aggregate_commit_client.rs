use cma_core_store::sandbox_transactions::aggregate_commit::rules::{
    aggregate_refusal, body_failure, commit_wakes, one_comparison, one_judgement, readback_next, repair_is_measured, row_is_stored, seal_wakes,
    AggregateChange, AggregateEvent, AggregateOrigin, AggregateRefusal, CommitWakes, FoundPart, ReadbackNext,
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
}
