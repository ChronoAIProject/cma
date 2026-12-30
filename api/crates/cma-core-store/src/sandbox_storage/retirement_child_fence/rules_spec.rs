verus! {
    pub open spec fn child_fence_step_rule(
        observation: FenceObservation, step: FenceStep,
    ) -> bool {
        &&& ((step is Allow) <==> (
            observation == FenceObservation::WriteMatched(1)
                || observation == FenceObservation::ParentPresent(false)
        ))
        &&& ((step is Refuse) <==> observation == FenceObservation::ParentPresent(true))
    }
}
