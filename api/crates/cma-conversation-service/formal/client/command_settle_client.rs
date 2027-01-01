use cma_conversation_service::agent_command_worker::settle_rules::{
    claimed_settlement, expired_stop, release_pause, unclaimed_settlement, Attempt, HeldClaim, ReleasePaces, Settlement,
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

    pub fn only_its_holder_ends_an_expired_stop(agent: &str, command: &str, holder: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = HeldClaim { agent, command, holder, fence: 7 };
        let stop = waiting(WorkKind::Interrupt, WorkLease::Until(Some(100)), Some(100));
        let expired = expired_stop(stop, Some(100), Some(own), own);
        let running = expired_stop(stop, Some(99), Some(own), own);
        let message = expired_stop(waiting(WorkKind::Followup, WorkLease::Until(Some(100)), Some(100)), Some(100), Some(own), own);
        let bound = expired_stop(Waiting { dispatched: true, ..stop }, Some(100), Some(own), own);
        let unleased = expired_stop(stop, Some(100), None, own);
        let other_fence = expired_stop(stop, Some(100), Some(HeldClaim { fence: 8, ..own }), own);
        let other_agent = expired_stop(stop, Some(100), Some(HeldClaim { agent: "a", ..own }), HeldClaim { agent: "b", ..own });
        let other_command = expired_stop(stop, Some(100), Some(HeldClaim { command: "a", ..own }), HeldClaim { command: "b", ..own });
        let other_holder = expired_stop(stop, Some(100), Some(HeldClaim { holder: "a", ..own }), HeldClaim { holder: "b", ..own });
        assert(expired && !running && !message && !bound && !unleased && !other_fence && !other_agent && !other_command && !other_holder); // checks expired_stop_rule with command_settle_client::only_its_holder_ends_an_expired_stop in command_worker_rules::only_its_holder_ends_an_expired_stop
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
        let free = release_pause(Attempt::<u8>::Retry, append, soon);
        let message = release_pause(Attempt::<u8>::RetryAttachment, true, soon);
        let older = release_pause(Attempt::<u8>::RetryAttachment, true, ReleasePaces { control, message: 15, least: 5 });
        let other = release_pause(Attempt::<u8>::RetryAttachment, false, soon);
        assert(free == 0 && message == 5 && older == 15 && other == control); // checks release_pause_rule with command_settle_client::an_attachment_wait_keeps_its_least_pause in command_worker_rules::an_attachment_wait_keeps_its_least_pause
    }
}
