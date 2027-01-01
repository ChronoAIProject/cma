verus! {
    pub open spec fn retirement_participant_identity(
        parent: &str, owner: &str, child_parent: &str, child_owner: &str, result: bool,
    ) -> bool {
        result == (child_parent@ == parent@ && child_owner@ == owner@)
    }

    pub open spec fn retirement_participant_admitted(parent: &str, owner: &str, agent: RetirementParticipant<'_>) -> bool {
        retirement_participant_identity(parent, owner, agent.sandbox, agent.owner, true) && agent.debt_is_local
    }

    pub open spec fn retirement_participants_rule(
        parent: &str, owner: &str, agents: &[RetirementParticipant<'_>], admitted: bool,
    ) -> bool {
        admitted <==> forall |i: int| 0 <= i < agents@.len() ==> retirement_participant_admitted(parent, owner, #[trigger] agents@[i])
    }

    pub open spec fn child_fence_step_rule(
        observation: FenceObservation, step: FenceStep,
    ) -> bool {
        &&& ((step is Allow) <==> (
            observation == FenceObservation::WriteMatched(1)
                || observation == FenceObservation::ParentPresent(false)
        ))
        &&& ((step is Refuse) <==> observation == FenceObservation::ParentPresent(true))
    }

    pub open spec fn child_fence_query_rule(
        parent: &str, schema: i64, plan: ChildFenceQuery,
    ) -> bool {
        &&& plan.parent.0@ == "_id"@ && plan.parent.1@ == parent@
        &&& plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == schema
        &&& plan.action@ == "native_retirement_action_v1"@
        &&& plan.seal@ == "retirement_seal"@
        &&& plan.exists.0@ == "$exists"@ && !plan.exists.1
        &&& plan.status.0@ == "status"@ && plan.status.1@ == "$nin"@
        &&& plan.status.2@[0]@ == "retiring"@ && plan.status.2@[1]@ == "retired"@
        &&& plan.update.0@ == "$inc"@ && plan.update.1@ == "native_retirement_writer_fence"@
        &&& plan.update.2 == 1
        &&& plan.projection.0@ == "_id"@ && plan.projection.1 == 1
    }

    pub open spec fn child_fence_write_result_rule<E>(
        observed: Result<u64, E>, result: Result<bool, E>,
    ) -> bool {
        &&& (result == Ok(true) <==> observed == Ok(1))
        &&& (result == Ok(false) <==> (observed matches Ok(count) && count != 1))
        &&& (observed matches Err(error) ==> result == Err(error))
    }

    pub open spec fn child_fence_parent_result_rule<T, E>(
        observed: Result<Option<T>, E>, result: Result<bool, E>,
    ) -> bool {
        &&& (result == Ok(true) <==> observed == Ok(None))
        &&& (result == Ok(false) <==> (observed matches Ok(Some(_))))
        &&& (observed matches Err(error) ==> result == Err(error))
    }
}
