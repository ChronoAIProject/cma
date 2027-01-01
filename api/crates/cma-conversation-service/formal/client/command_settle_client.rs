use cma_conversation_service::agent_command_worker::settle_rules::{
    claimed_settlement, expired_stop, release_pause, unclaimed_settlement, Attempt, ReleasePaces, Settlement,
};
use cma_conversation_service::agent_command_worker::waiting_rules::{Waiting, WorkKind, WorkLease, WorkState};
use vstd::prelude::*;

verus! {
    pub fn waiting(kind: WorkKind, lease: WorkLease, deadline: Option<u64>) -> (work: Waiting)
        ensures work == (Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }),
    {
        Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }
    }

    pub fn an_attempt_without_a_claim_settles_what_it_saw(kind: WorkKind, code: u8) {
        let work = waiting(kind, WorkLease::Free, Some(100));
        let changed = unclaimed_settlement(false, work, Some(100), Attempt::Reject(code));
        let ended = unclaimed_settlement(true, work, Some(100), Attempt::Reject(code));
        let refused = unclaimed_settlement(true, work, Some(99), Attempt::Reject(code));
        let finished = unclaimed_settlement(true, work, Some(99), Attempt::<u8>::Finished);
        let retry = unclaimed_settlement(true, work, Some(99), Attempt::<u8>::Retry);
        assert(changed is Leave && ended is TimedOut && refused == Settlement::Reject(code) && finished is Corrupt && retry is Retry); // checks unclaimed_settlement_rule with command_settle_client::an_attempt_without_a_claim_settles_what_it_saw in command_worker_rules::an_attempt_without_a_claim_settles_what_it_saw
    }

    pub fn only_its_holder_ends_an_expired_stop(same_claim: bool) {
        let stop = waiting(WorkKind::Interrupt, WorkLease::Until(Some(100)), Some(100));
        let expired = expired_stop(stop, Some(100), same_claim);
        let running = expired_stop(stop, Some(99), same_claim);
        let message = expired_stop(waiting(WorkKind::Followup, WorkLease::Until(Some(100)), Some(100)), Some(100), same_claim);
        let bound = expired_stop(Waiting { dispatched: true, ..stop }, Some(100), same_claim);
        assert(expired == same_claim && !running && !message && !bound); // checks expired_stop_rule with command_settle_client::only_its_holder_ends_an_expired_stop in command_worker_rules::only_its_holder_ends_an_expired_stop
    }

    pub fn a_holder_keeps_the_code_of_a_refusal(kind: WorkKind, lease: WorkLease, code: u8) {
        let work = waiting(kind, lease, Some(100));
        let refused = claimed_settlement(work, Some(100), Attempt::Reject(code));
        let late = claimed_settlement(work, Some(100), Attempt::<u8>::RetryAttachment);
        let retry = claimed_settlement(work, Some(99), Attempt::<u8>::RetryAttachment);
        let finished = claimed_settlement(work, Some(100), Attempt::<u8>::Finished);
        assert(refused == Settlement::Reject(code) && late is TimedOut && retry is Retry && finished is Corrupt); // checks claimed_settlement_rule with command_settle_client::a_holder_keeps_the_code_of_a_refusal in command_worker_rules::a_holder_keeps_the_code_of_a_refusal
    }

    pub fn an_attachment_wait_keeps_its_least_pause(control: u128, append: bool) {
        let soon = ReleasePaces { control, message: 1, least: 5 };
        let free = release_pause(false, append, soon);
        let message = release_pause(true, true, soon);
        let older = release_pause(true, true, ReleasePaces { control, message: 15, least: 5 });
        let other = release_pause(true, false, soon);
        assert(free == 0 && message == 5 && older == 15 && other == control); // checks release_pause_rule with command_settle_client::an_attachment_wait_keeps_its_least_pause in command_worker_rules::an_attachment_wait_keeps_its_least_pause
    }
}
