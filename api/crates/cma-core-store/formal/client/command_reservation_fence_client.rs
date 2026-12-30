use cma_core_store::command_reservation_fence::rules::{
    parent_fence, parent_reader, write_matched, AdmissionCaller, LeaseField, ParentFencePlan,
    ParentReader, ParentState, StoredOwner,
};
use vstd::prelude::*;

verus! {
    fn check_reader(expected: Option<u64>, retained: LeaseField) {
        let recorded_zero = parent_reader(Some(0), LeaseField::Integer(0));
        assert(recorded_zero == ParentReader::Corrupt); // checks reservation_parent_rule with command_reservation_fence_client::check_reader in command_reservation_fence::fenced_parent_distinguishes_absence_zero_and_corruption
        let no_lease = parent_reader(Some(0), LeaseField::Absent);
        assert(no_lease == ParentReader::AccessGrant);
        let stale = parent_reader(Some(2), LeaseField::Integer(1));
        assert(stale == ParentReader::StaleClaim);
        if matches!(parent_reader(expected, retained), ParentReader::AccessGrant) {
            assert(expected.is_some());
        }
    }

    fn check_fence(state: ParentState, caller: Option<AdmissionCaller>, owner: StoredOwner) {
        proof! { reveal_strlit("visitor"); reveal_strlit("owner"); }
        let stable = ParentState {
            startup_pending: false, is_message: true, has_lease_fence: false,
            sandbox_active: true, operation_in_flight: false, followup_pending: false,
            agent_available: true, has_policy: false, schema_supported: true, maintenance: false,
        };
        let foreign = parent_fence(stable, Some(AdmissionCaller("visitor")), StoredOwner("owner"));
        assert(foreign == ParentFencePlan::Write); // checks reservation_fence_rule with command_reservation_fence_client::check_fence in command_reservation_fence::only_owner_messages_on_stable_supported_state_can_read_fence
        let personal = parent_fence(stable, Some(AdmissionCaller("owner")), StoredOwner("owner"));
        assert(personal == ParentFencePlan::Read);
        if matches!(parent_fence(state, caller, owner), ParentFencePlan::Read) {
            assert(caller.is_some() && caller.unwrap().0@ == owner.0@);
            assert(state.schema_supported && !state.maintenance && !state.has_policy);
            assert(state.is_message && state.sandbox_active && state.agent_available);
        }
    }

    fn check_matched(count: u64) {
        let duplicate = write_matched(2);
        assert(!duplicate); // checks reservation_match_rule with command_reservation_fence_client::check_matched in command_reservation_fence::fence_write_requires_exactly_one_match
        let exact = write_matched(1);
        assert(exact);
        let accepted = write_matched(count);
        assert(accepted == (count == 1));
    }
}
