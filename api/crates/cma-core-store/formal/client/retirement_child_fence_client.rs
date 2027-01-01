use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
    child_fence_parent_result, child_fence_query, child_fence_step, child_fence_write_result,
    every_retirement_participant_matches, retirement_participant_admitted, retirement_participant_matches, FenceObservation, FenceStep, RetirementParticipant,
};
use vstd::prelude::*;

verus! {
    pub fn every_agent_of_a_retirement_belongs_to_it(parent: &str, owner: &str, other: &str)
        requires other@ != parent@, other@ != owner@,
    {
        let own = RetirementParticipant { sandbox: parent, owner, debt_is_local: true };
        let none: &[RetirementParticipant<'_>] = &[];
        let one: &[RetirementParticipant<'_>] = &[own];
        let first: &[RetirementParticipant<'_>] = &[RetirementParticipant { sandbox: other, ..own }, own, own];
        let last: &[RetirementParticipant<'_>] = &[own, own, RetirementParticipant { owner: other, ..own }];
        let debt: &[RetirementParticipant<'_>] = &[own, RetirementParticipant { debt_is_local: false, ..own }];
        let (empty, single) = (every_retirement_participant_matches(parent, owner, none), every_retirement_participant_matches(parent, owner, one));
        let (leading, closing) = (every_retirement_participant_matches(parent, owner, first), every_retirement_participant_matches(parent, owner, last));
        let outside = every_retirement_participant_matches(parent, owner, debt);
        assert(!retirement_participant_admitted(parent, owner, first@[0]) && !retirement_participant_admitted(parent, owner, last@[2]) && !retirement_participant_admitted(parent, owner, debt@[1]));
        assert(empty && single && !leading && !closing && !outside); // checks retirement_participants_rule with retirement_child_fence_client::every_agent_of_a_retirement_belongs_to_it in retirement_child_fence::every_agent_of_a_retirement_belongs_to_it_at_every_place
    }

    pub fn linked_retirement_participant(parent: &str, owner: &str, child: &str, observed_owner: &str) {
        let actual = retirement_participant_matches(parent, owner, child, observed_owner);
        let exact = retirement_participant_matches("sandbox-a", "owner-a", "sandbox-a", "owner-a");
        let wrong_parent = retirement_participant_matches("sandbox-a", "owner-a", "sandbox-b", "owner-a");
        let wrong_owner = retirement_participant_matches("sandbox-a", "owner-a", "sandbox-a", "owner-b");
        proof {
            reveal_strlit("sandbox-a");
            reveal_strlit("sandbox-b");
            reveal_strlit("owner-a");
            reveal_strlit("owner-b");
        }
        let ghost agrees = exact && !wrong_parent && !wrong_owner
            && actual == (parent@ == child@ && owner@ == observed_owner@);
        assert(agrees); // checks retirement_participant_identity with retirement_child_fence_client::linked_retirement_participant in retirement_child_fence::matches_both_retirement_participant_identifiers
    }

    pub fn linked_child_fence_step(matched: u64, exists: bool) {
        let write = child_fence_step(FenceObservation::WriteMatched(matched));
        let parent = child_fence_step(FenceObservation::ParentPresent(exists));
        let updated = child_fence_step(FenceObservation::WriteMatched(1));
        let missed = child_fence_step(FenceObservation::WriteMatched(0));
        let absent = child_fence_step(FenceObservation::ParentPresent(false));
        let present = child_fence_step(FenceObservation::ParentPresent(true));
        let ghost exact_result =
            ((write is Allow) <==> matched == 1)
            && ((parent is Refuse) <==> exists)
            && (updated is Allow) && (missed is ReadParent)
            && (absent is Allow) && (present is Refuse);
        assert(exact_result); // checks child_fence_step_rule with retirement_child_fence_client::linked_child_fence_step in retirement_child_fence::requires_the_same_session_parent_observation_after_unmatched_writes
    }

    pub fn linked_child_fence_query(parent: &str, schema: i64) {
        let plan = child_fence_query(parent, schema);
        let literal = child_fence_query("sbx_parent", 1);
        let ghost exact =
            plan.parent.0@ == "_id"@ && plan.parent.1@ == parent@
            && plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == schema
            && plan.action@ == "native_retirement_action_v1"@ && plan.seal@ == "retirement_seal"@
            && plan.exists.0@ == "$exists"@ && !plan.exists.1
            && plan.status.0@ == "status"@ && plan.status.1@ == "$nin"@
            && plan.status.2@[0]@ == "retiring"@ && plan.status.2@[1]@ == "retired"@
            && plan.update.0@ == "$inc"@ && plan.update.1@ == "native_retirement_writer_fence"@
            && plan.update.2 == 1 && plan.projection.0@ == "_id"@ && plan.projection.1 == 1
            && literal.parent.1@ == "sbx_parent"@ && literal.schema.1 == 1 && !literal.exists.1;
        assert(exact); // checks child_fence_query_rule with retirement_child_fence_client::linked_child_fence_query in retirement_child_fence::child_write_plan_matches_the_same_parent_and_excludes_both_retirement_markers
    }

    pub fn linked_child_fence_write_result(count: u64, error: u32) {
        let exact = child_fence_write_result(Ok::<_, u32>(count));
        let one = child_fence_write_result(Ok::<_, u32>(1));
        let zero = child_fence_write_result(Ok::<_, u32>(0));
        let failed = child_fence_write_result(Err(error));
        assert(exact == Ok(count == 1) && one == Ok(true) && zero == Ok(false) && failed == Err(error)); // checks child_fence_write_result_rule with retirement_child_fence_client::linked_child_fence_write_result in retirement_child_fence::only_a_single_matched_write_completes_the_fence
    }

    pub fn linked_child_fence_parent_result(parent: Option<u32>, error: u32) {
        let exact = child_fence_parent_result(Ok::<_, u32>(parent));
        let absent = child_fence_parent_result::<u32, u32>(Ok(None));
        let present = child_fence_parent_result(Ok::<_, u32>(Some(19u32)));
        let failed = child_fence_parent_result::<u32, u32>(Err(error));
        assert(exact == Ok(parent is None) && absent == Ok(true) && present == Ok(false) && failed == Err(error)); // checks child_fence_parent_result_rule with retirement_child_fence_client::linked_child_fence_parent_result in retirement_child_fence::only_a_missing_parent_allows_a_child_after_an_unmatched_write
    }
}
