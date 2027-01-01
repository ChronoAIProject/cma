verus! {
    pub open spec fn image_update_ingress_rule(
        status: SandboxStatus,
        lease: &Option<LeaseObservation<'_>>,
        followup: Option<&str>,
        target: &str,
        sandbox: &str,
        owner: &str,
        result: Result<Option<ImageUpdateIngress<'_>>, &str>,
    ) -> bool {
        let direct = status is Rotating && (lease matches Some(l) && l.kind is UpdateSandboxImage);
        let deferred = status is Reviving && (lease matches Some(l) && l.kind is ReviveSandbox)
            && (followup matches Some(image) && image@ == target@);
        let eligible = direct || deferred;
        let overflow = lease matches Some(l) && l.fence as int > i64::MAX as int;
        &&& (result is Ok && result->Ok_0 is None) <==> !eligible
        &&& (result is Err) <==> (eligible && overflow)
        &&& result matches Err(error) ==> error@ == "in-flight image update fence exceeds the BSON integer range"@
        &&& (result is Ok && result->Ok_0 is Some) <==> (eligible && !overflow)
        &&& result matches Ok(Some(plan)) ==> {
            let l = lease->Some_0;
            &&& plan.conjunction@ == "$and"@
            &&& plan.target@[0].0@ == if direct { "op_image_update_target.operation_id"@ } else { "op_image_update_intent.first_leg_id"@ }
            &&& plan.target@[1].0@ == if direct { "op_image_update_target.target_image"@ } else { "op_image_update_intent.target_image"@ }
            &&& plan.target@[0].1@ == l.id@
            &&& plan.target@[1].1@ == target@
            &&& plan.identity@[0].0@ == "_id"@ && plan.identity@[0].1@ == sandbox@
            &&& plan.identity@[1].0@ == "owner"@ && plan.identity@[1].1@ == owner@
            &&& plan.identity@[2].0@ == "status"@
            &&& plan.identity@[2].1@ == if direct { "rotating"@ } else { "reviving"@ }
            &&& plan.identity@[3].0@ == "op_lease.op_id"@ && plan.identity@[3].1@ == l.id@
            &&& plan.fence.0@ == "op_lease.op_fence"@ && plan.fence.1 as int == l.fence as int
            &&& plan.projection.0@ == "_id"@ && plan.projection.1 == 1
        }
    }
}
