use cma_core_store::command_worker_claim::rules::*;
use vstd::prelude::*;

verus! {
    fn ordering(held: bool, stale: bool, row_holds: bool, message: bool) {
        let skipped = candidate(false, true, true, true);
        assert(skipped == Candidate::Skip {message_held: false}); // checks worker_candidate_rule with command_worker_claim_client::ordering in command_worker_claim::stale_work_does_not_hold_the_lane_and_controls_can_pass_a_hold
        let control = candidate(true, false, false, false);
        assert(control == Candidate::Check {message_held: true});
        let blocked = candidate(true, false, false, true);
        assert(blocked == Candidate::Skip {message_held: true});
        if let Candidate::Check {message_held} = candidate(held, stale, row_holds, message) {
            assert(!stale && (message ==> !message_held));
        }
    }

    fn fence(matched: bool) {
        let refused = parent_fence(false);
        assert(refused == Parent::ReadPresence); // checks worker_parent_fence_rule with command_worker_claim_client::fence in command_worker_claim::unmatched_parent_write_requires_presence_read
        let accepted = parent_fence(true);
        assert(accepted == Parent::Current);
        if let Parent::Current = parent_fence(matched) { assert(matched); }
    }

    fn observed_revision(observed: Option<ObservedCommand>, selected: SelectedCommand) {
        let stale = observed_claim(Some(ObservedCommand {id: "cmd", revision: 7}), SelectedCommand {id: "cmd", revision: 8});
        assert(!stale); // checks observed_worker_claim_rule with command_worker_claim_client::observed_revision in command_worker_claim::observed_claim_requires_exact_command_and_revision
        let exact = observed_claim(Some(ObservedCommand {id: "cmd", revision: 8}), SelectedCommand {id: "cmd", revision: 8});
        assert(exact);
        let (id, revision) = (selected.id, selected.revision);
        let saved = match &observed { Some(record) => Some((record.id, record.revision)), None => None };
        if observed_claim(observed, selected) && saved.is_some() {
            assert(saved.unwrap().0@ == id@ && saved.unwrap().1 == revision);
        }
    }

    fn interrupt(same: bool, is_interrupt: bool, expired: bool) {
        let late = interrupt_claim(true, true, true);
        assert(!late); // checks interrupt_worker_claim_rule with command_worker_claim_client::interrupt in command_worker_claim::only_exact_unexpired_interrupt_may_claim
        let exact = interrupt_claim(true, true, false);
        assert(exact);
        if interrupt_claim(same, is_interrupt, expired) { assert(same && is_interrupt && !expired); }
    }

    fn written(command: Option<u64>, lane: Option<u64>, audit: bool) {
        let refused = interrupt_writes(Some(1), None, false);
        assert(refused == InterruptWrites::Conflict); // checks interrupt_worker_writes_rule with command_worker_claim_client::written in command_worker_claim::guarded_write_conflict_precedes_a_missing_audit
        let missing = interrupt_writes(Some(1), Some(1), false);
        assert(missing == InterruptWrites::MissingAudit);
        let applied = interrupt_writes(Some(1), Some(1), true);
        assert(applied == InterruptWrites::Applied);
        let result = interrupt_writes(command, lane, audit);
        assert((result == InterruptWrites::Applied) <==> command == Some(1) && lane == Some(1) && audit);
        assert((result == InterruptWrites::MissingAudit) <==> command == Some(1) && lane == Some(1) && !audit);
    }
}
