verus! {
    pub open spec fn reservation_parent_rule(
        expected: Option<u64>, field: LeaseField, result: ParentReader,
    ) -> bool {
        let observed: Option<int> = match field {
            LeaseField::Absent => Some(0),
            LeaseField::Integer(value) => if value > 0 { Some(value as int) } else { None },
            LeaseField::Invalid => None,
        };
        match result {
            ParentReader::Ordinary => expected.is_none(),
            ParentReader::AccessGrant => expected.is_some() && observed == Some(expected.unwrap() as int),
            ParentReader::Corrupt => expected.is_some() && observed.is_none(),
            ParentReader::StaleClaim => expected.is_some() && observed.is_some()
                && observed.unwrap() != expected.unwrap() as int,
        }
    }

    pub open spec fn reservation_fence_rule(
        state: ParentState, caller: Option<AdmissionCaller>, owner: StoredOwner, result: ParentFencePlan,
    ) -> bool {
        let ordinary_owner_message = caller.is_some() && caller.unwrap().0@ == owner.0@
            && state.is_message && state.sandbox_active && state.agent_available;
        let needs_no_write = ordinary_owner_message && !state.has_policy && !state.startup_pending
            && !state.has_lease_fence && !state.operation_in_flight && !state.followup_pending;
        let state_usable = state.schema_supported && !state.maintenance;
        &&& (matches!(result, ParentFencePlan::Read | ParentFencePlan::RefuseRead) <==> needs_no_write)
        &&& (matches!(result, ParentFencePlan::Read | ParentFencePlan::Write) <==> state_usable)
    }

    pub open spec fn reservation_match_rule(count: u64) -> bool {
        1 <= count <= 1
    }
}
