use cma_core_store::agent_commands::ended_interrupt::rules::{
    accepts_proposal, audit_matches, ended_interrupt_audit, ended_interrupt_lease,
    ended_interrupt_proposal, keeps_lease, one_answer, retirement, retires_command, sole_row,
    stop_target, target_ended, DispatchAuthority, DispatchPosition, Proposal, ResponseState,
    Retirement, RowRefusal, StopCommand, StopTarget, TurnEnd,
};
use cma_core_store::agent_commands::reconciliation_reason::Reason;
use vstd::prelude::*;

verus! {
    fn equal(left: &u64, right: &u64) -> (same: bool)
        ensures same == (*left == *right),
    {
        *left == *right
    }

    pub fn only_the_owned_derived_retirement_of_the_latest_turn_proceeds(owned: bool, latest: Option<u64>, agent: u64, logs: u64) {
        let accepted = accepts_proposal(true, Some(7), 7, Proposal { agent: &3u64, logs: &5u64 }, Proposal { agent: &3u64, logs: &5u64 }, equal, equal);
        let unowned = accepts_proposal(false, Some(7), 7, Proposal { agent: &3u64, logs: &5u64 }, Proposal { agent: &3u64, logs: &5u64 }, equal, equal);
        let later_turn = accepts_proposal(true, Some(8), 7, Proposal { agent: &3u64, logs: &5u64 }, Proposal { agent: &3u64, logs: &5u64 }, equal, equal);
        let observed = accepts_proposal(owned, latest, 7, Proposal { agent: &agent, logs: &logs }, Proposal { agent: &3u64, logs: &5u64 }, equal, equal);
        assert(accepted && !unowned && !later_turn && (observed <==> (owned && latest == Some(7u64) && agent == 3 && logs == 5))); // checks ended_interrupt_proposal with ended_interrupt_client::only_the_owned_derived_retirement_of_the_latest_turn_proceeds in ended_interrupt::a_changed_proposal_or_turn_is_refused
    }

    pub fn a_missing_command_conflicts_and_a_second_one_is_corrupt(first: Option<u64>, second: Option<u64>) {
        let sole = sole_row(Some(3u64), None);
        let missing = sole_row(None::<u64>, None);
        let ambiguous = sole_row(Some(3u64), Some(4u64));
        assert(sole == Ok::<u64, RowRefusal>(3u64) && missing == Err::<u64, RowRefusal>(RowRefusal::Conflict) && ambiguous == Err::<u64, RowRefusal>(RowRefusal::Corrupt)); // checks ended_interrupt_sole_row with ended_interrupt_client::a_missing_command_conflicts_and_a_second_one_is_corrupt in ended_interrupt::one_operation_has_one_command
        if let Ok(row) = sole_row(first, second) {
            assert(first == Some(row) && second.is_none());
        }
    }

    pub fn only_the_owners_stop_inside_its_turn_retires(interrupt: bool, cursor: u64, blocked: bool) {
        let stop = StopCommand { interrupt: true, person: Some("owner"), event_cursor: 7, blocked: false, recheck: None };
        let accepted = retires_command(stop, "owner", 7, 9);
        let other_person = retires_command(StopCommand { person: Some("other"), ..stop }, "owner", 7, 9);
        let organization = retires_command(StopCommand { person: None, ..stop }, "owner", 7, 9);
        let before = retires_command(StopCommand { event_cursor: 6, ..stop }, "owner", 7, 9);
        let after = retires_command(StopCommand { event_cursor: 9, ..stop }, "owner", 7, 9);
        let parked = retires_command(StopCommand { blocked: true, ..stop }, "owner", 7, 9);
        let replaced = retires_command(StopCommand { blocked: true, recheck: Some(Reason::StopResponseRuntimeReplaced), ..stop }, "owner", 7, 9);
        let changed = retires_command(StopCommand { blocked: true, recheck: Some(Reason::StopResponseTurnChanged), ..stop }, "owner", 7, 9);
        let observed = retires_command(StopCommand { interrupt, person: Some("owner"), event_cursor: cursor, blocked, recheck: None }, "owner", 7, 9);
        proof { reveal_strlit("owner"); reveal_strlit("other"); assert("owner"@[1] != "other"@[1]); }
        assert(accepted && !other_person && !organization && !before && !after && !parked && !replaced && changed && (observed <==> (interrupt && !blocked && 7 <= cursor < 9))); // checks ended_interrupt_command with ended_interrupt_client::only_the_owners_stop_inside_its_turn_retires in ended_interrupt::only_the_owners_stop_inside_its_turn_retires
    }

    pub fn every_audited_identity_must_match(value: u64, revision: u64) {
        let command = DispatchAuthority { dispatch: Some(1u64), agent: 2u64, owner: 3u64, actor: 4u64, source: 5u64, credential: 6u64, kind: 7u64, sandbox: Some(8u64), revision: 10 };
        let exact = DispatchAuthority { dispatch: Some(1u64), agent: 2u64, owner: 3u64, actor: 4u64, source: 5u64, credential: 6u64, kind: 7u64, sandbox: Some(8u64), revision: 10 };
        let accepted = audit_matches(&exact, &command, equal);
        let no_dispatch = DispatchAuthority { dispatch: None, agent: 2u64, owner: 3u64, actor: 4u64, source: 5u64, credential: 6u64, kind: 7u64, sandbox: Some(8u64), revision: 10 };
        let undispatched = audit_matches(&no_dispatch, &command, equal);
        let varied = DispatchAuthority { dispatch: Some(1u64), agent: 2u64, owner: 3u64, actor: 4u64, source: 5u64, credential: value, kind: 7u64, sandbox: Some(8u64), revision };
        let observed = audit_matches(&varied, &command, equal);
        assert(accepted && !undispatched && (observed <==> (value == 6 && revision <= 10))); // checks ended_interrupt_audit with ended_interrupt_client::every_audited_identity_must_match in ended_interrupt::every_audited_identity_must_match
    }

    pub fn a_retained_target_needs_its_checked_receipt(target: u64, retained: Option<u64>) {
        let guarded = stop_target(Some(target), retained);
        let unproven = stop_target(None::<u64>, Some(target));
        let untargeted = stop_target(None::<u64>, None::<u64>);
        assert(guarded == StopTarget::Guarded(target) && unproven == StopTarget::<u64>::Unproven && untargeted == StopTarget::<u64>::Untargeted); // checks ended_interrupt_target_kind with ended_interrupt_client::a_retained_target_needs_its_checked_receipt in ended_interrupt::a_retained_target_needs_its_checked_receipt
    }

    pub fn the_target_agrees_with_its_ended_turn(generation: u64, sequence: u64) {
        let operation = DispatchPosition { generation: 2, sequence: 9 };
        let earlier = Some(DispatchPosition { generation: 2, sequence: 8 });
        let completed = target_ended("created", "created", TurnEnd::Completed, ResponseState::Completed, earlier, operation);
        let open = target_ended("created", "created", TurnEnd::Failed, ResponseState::InProgress, earlier, operation);
        let contradicted = target_ended("created", "created", TurnEnd::Completed, ResponseState::Failed, earlier, operation);
        let cancelled = target_ended("created", "created", TurnEnd::Failed, ResponseState::Cancelled, earlier, operation);
        let unended = target_ended("created", "created", TurnEnd::Other, ResponseState::Queued, earlier, operation);
        let undispatched = target_ended("created", "created", TurnEnd::Completed, ResponseState::Completed, None, operation);
        let observed = target_ended("created", "created", TurnEnd::Completed, ResponseState::WaitingAction, Some(DispatchPosition { generation, sequence }), operation);
        assert(completed && open && !contradicted && !cancelled && !unended && !undispatched && (observed <==> (generation == 2 && sequence < 9))); // checks ended_interrupt_target with ended_interrupt_client::the_target_agrees_with_its_ended_turn in ended_interrupt::the_target_agrees_with_its_ended_turn
        let recreated = target_ended("created", "again", TurnEnd::Completed, ResponseState::Completed, earlier, operation);
        proof { reveal_strlit("created"); reveal_strlit("again"); assert("created"@.len() != "again"@.len()); }
        assert(!recreated);
    }

    pub fn a_newer_or_released_lane_claim_is_kept(lane: u64) {
        let same = keeps_lease(Some(&4u64), Some(&4u64), equal);
        let released = keeps_lease(None, Some(&4u64), equal);
        let unleased = keeps_lease(None::<&u64>, None, equal);
        let observed = keeps_lease(Some(&lane), Some(&4u64), equal);
        assert(same && !released && unleased && (observed <==> lane == 4)); // checks ended_interrupt_lease with ended_interrupt_client::a_newer_or_released_lane_claim_is_kept in ended_interrupt::a_newer_or_released_lane_claim_is_kept
    }

    pub fn settlement_advances_once_and_releases_both_leases(revision: u64) {
        let write: Option<Retirement<u64, u64>> = retirement(7, 11u64);
        let full: Option<Retirement<u64, u64>> = retirement(u64::MAX, 11u64);
        assert(write == Some(Retirement { expected_revision: 7, revision: 8, failed_at: 11u64, command_lease: None::<u64>, lane_lease: None::<u64> }) && full.is_none()); // checks ended_interrupt_retirement with ended_interrupt_client::settlement_advances_once_and_releases_both_leases in ended_interrupt::settlement_advances_once_and_releases_both_leases
        let observed: Option<Retirement<u64, u64>> = retirement(revision, 11u64);
        if let Some(next) = observed {
            assert(next.expected_revision < next.revision);
        }
    }

    /// The same inputs have one answer.
    proof fn accepts_proposal_has_one_answer<'a, Agent, Logs, SameAgent: Fn(&'a Agent, &'a Agent) -> bool, SameLogs: Fn(&'a Logs, &'a Logs) -> bool>(
        owned: bool, latest_turn: Option<u64>, operation_turn: u64, proposed: Proposal<'a, Agent, Logs>, expected: Proposal<'a, Agent, Logs>, same_agent: SameAgent, same_logs: SameLogs, one: bool, other: bool,
    )
        requires
            one_answer(same_agent),
            one_answer(same_logs),
            ended_interrupt_proposal(owned, latest_turn, operation_turn, proposed, expected, same_agent, same_logs, one),
            ended_interrupt_proposal(owned, latest_turn, operation_turn, proposed, expected, same_agent, same_logs, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn audit_matches_has_one_answer<'a, Value, Same: Fn(&'a Value, &'a Value) -> bool>(
        audit: &'a DispatchAuthority<Value>, command: &'a DispatchAuthority<Value>, same: Same, one: bool, other: bool,
    )
        requires
            one_answer(same),
            ended_interrupt_audit(audit, command, same, one),
            ended_interrupt_audit(audit, command, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn keeps_lease_has_one_answer<'a, Lease, Same: Fn(&'a Lease, &'a Lease) -> bool>(
        lane: Option<&'a Lease>, command: Option<&'a Lease>, same: Same, one: bool, other: bool,
    )
        requires
            one_answer(same),
            ended_interrupt_lease(lane, command, same, one),
            ended_interrupt_lease(lane, command, same, other),
        ensures
            one == other,
    {
    }
}
