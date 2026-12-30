use layer2_core::sandbox::channel_usage::{
    active_channel_position, channel_insertion, ChannelInsertion, channel_actor_owns_introduced, channel_actor_owns_target, channel_predecessor_matches,
    exact_channel_binding, retained_channel_member, ChannelBindingIdentity, ChannelExistingAction,
};
use vstd::prelude::*;
use layer2_core::sandbox::channel_usage::same_channel_binding;

verus! {

pub fn check_channel_predecessor(old_generation: u64, new_generation: u64) {
    let first = ChannelBindingIdentity {
        binding: "first", bridge: "bridge", partition: "partition", generation: old_generation, previous: None,
    };
    let next = ChannelBindingIdentity {
        binding: "next", bridge: "bridge", partition: "partition", generation: new_generation, previous: Some("first"),
    };
    let result = channel_predecessor_matches(next, Some(first));
    let accepted = channel_predecessor_matches(
        ChannelBindingIdentity { generation: 7, ..next }, Some(ChannelBindingIdentity { generation: 6, ..first }),
    );
    let foreign = channel_predecessor_matches(
        ChannelBindingIdentity { generation: 7, ..next },
        Some(ChannelBindingIdentity { generation: 6, partition: "other", ..first }),
    );
    let missing = channel_predecessor_matches(next, None);
    assert(result == (new_generation as int == old_generation as int + 1)
        && accepted && !foreign && !missing); // checks channel_predecessor_rule with check_channel_predecessor in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_manual_and_trigger_origins_survive_attach_use_reset_detach_and_retirement
}

pub fn check_exact_channel_binding(generation: u64) {
    let old = ChannelBindingIdentity {
        binding: "same", bridge: "bridge", partition: "partition", generation, previous: Some("past"),
    };
    let exact = exact_channel_binding(old, old);
    let foreign = exact_channel_binding(old, ChannelBindingIdentity { partition: "other", ..old });
    let different_predecessor = exact_channel_binding(old, ChannelBindingIdentity { previous: None, ..old });
    assert(exact && !foreign && !different_predecessor); // checks exact_channel_binding_rule with check_exact_channel_binding in sandbox::store::memory::agent_admission_tests::channel_usage::historical_tests::channel_usage_rebind_detach_preserves_original_actor_and_before_after
}

pub fn check_retained_channel_member() {
    let binding = ChannelBindingIdentity {
        binding: "binding", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let wrong = ChannelBindingIdentity { partition: "others", ..binding };
    let wrong_rows: &[ChannelBindingIdentity] = &[wrong];
    let retained_rows: &[ChannelBindingIdentity] = &[wrong, binding];
    let empty = retained_channel_member(&[], binding);
    let different = retained_channel_member(wrong_rows, binding);
    let retained = retained_channel_member(retained_rows, binding);
    proof {
        assert(wrong_rows@ =~= seq![wrong]);
        assert(retained_rows@ =~= seq![wrong, binding]);
        assert forall |i: int| 0 <= i < wrong_rows@.len()
            implies !#[trigger] same_channel_binding(wrong_rows@[i], binding) by {
            assert(i == 0);
        }
        assert(0 <= 1 < retained_rows@.len() && same_channel_binding(retained_rows@[1], binding));
        assert(exists |i: int| 0 <= i < retained_rows@.len()
            && #[trigger] same_channel_binding(retained_rows@[i], binding));
    }
    assert(!empty && !different && retained); // checks retained_channel_member_rule with check_retained_channel_member in sandbox::store::memory::agent_admission_tests::channel_usage::historical_tests::channel_usage_rebind_detach_preserves_original_actor_and_before_after
}

pub fn check_introduced_channel_actor() {
    let binding = ChannelBindingIdentity {
        binding: "binding", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let exact = channel_actor_owns_introduced("bridge", binding);
    let foreign = channel_actor_owns_introduced("foreign", binding);
    assert(exact && !foreign); // checks channel_actor_owns_introduced_rule with check_introduced_channel_actor in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_manual_and_trigger_origins_survive_attach_use_reset_detach_and_retirement
}

pub fn check_existing_channel_actor() {
    let history = ChannelBindingIdentity {
        binding: "binding", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let foreign = ChannelBindingIdentity { bridge: "foreign", ..history };
    let accepted = channel_actor_owns_target("bridge", "binding", ChannelExistingAction::Use, &[], Some(history));
    let detach = channel_actor_owns_target("bridge", "binding", ChannelExistingAction::Detach, &[], Some(history));
    let precedence = channel_actor_owns_target("bridge", "binding", ChannelExistingAction::Use, &[foreign, history], Some(history));
    let missing = channel_actor_owns_target("bridge", "other", ChannelExistingAction::Use, &[], Some(history));
    assert(accepted && !detach && !precedence && !missing); // checks channel_actor_owns_target_rule with check_existing_channel_actor in sandbox::store::memory::agent_admission_tests::channel_usage::historical_tests::channel_usage_historical_use_requires_exact_evidence_and_keeps_siblings_active
}

pub fn check_active_channel_position() {
    let row = ChannelBindingIdentity {
        binding: "wanted", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let other = ChannelBindingIdentity { binding: "other", ..row };
    let rows: &[ChannelBindingIdentity] = &[other, row, row];
    let hit = active_channel_position(rows, "wanted");
    let missing = active_channel_position(rows, "missing");
    proof {
        assert(rows@ =~= seq![other, row, row]);
        assert forall |i: int| 0 <= i < rows@.len()
            implies (#[trigger] rows@[i]).binding@ != "missing"@ by {
            assert(i == 0 || i == 1 || i == 2);
        };
    }
    assert(hit == Some(1usize) && missing is None); // checks active_channel_position_rule with check_active_channel_position in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_invalid_lineage_duplicate_binding_and_capacity_leave_no_partial_facts
}

pub fn check_channel_insertion(active: &[ChannelBindingIdentity]) {
    let row = ChannelBindingIdentity {
        binding: "first", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let next = ChannelBindingIdentity { binding: "next", ..row };
    let one: &[ChannelBindingIdentity] = &[row];
    let actual = channel_insertion(active, next);
    let occupied = channel_insertion(one, next);
    let free = channel_insertion(&[], next);
    proof {
        assert(one@ =~= seq![row]);
        assert(0 <= 0 < one@.len() && one@[0].partition@ == next.partition@ && one@[0].bridge@ == next.bridge@);
    }
    assert((actual is Full) == (active@.len() >= 16)
        && occupied is Occupied && free is Available); // checks channel_insertion_rule with check_channel_insertion in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_invalid_lineage_duplicate_binding_and_capacity_leave_no_partial_facts
}

}
