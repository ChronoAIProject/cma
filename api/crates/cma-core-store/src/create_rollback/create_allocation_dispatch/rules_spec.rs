use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn cold_dispatch_identity_rule(
        context: &ColdDispatchContext<'_>,
        qualified: Result<ColdDispatch<'_>, ColdDispatchRefusal>,
    ) -> bool {
        let target = context.target;
        let eligible = target is Some
            && !target->0.has_claim && !target->0.has_controller
            && cold_allocation_name_rule(context.sandbox_id.spec_bytes(), target->0.allocation_id.spec_bytes())
            && context.kind is ProvisionSandbox && context.uses_sandbox_resource
            && context.operation_id@.len() > 0
            && 0 < context.originating_fence <= context.write_fence
            && context.runtime_generation > 0;
        let origin_fits = context.originating_fence as int <= i64::MAX as int;
        let generation_fits = context.runtime_generation as int <= i64::MAX as int;
        match qualified {
            Err(ColdDispatchRefusal::Invalid) => !eligible,
            Err(ColdDispatchRefusal::OriginFence) => eligible && !origin_fits,
            Err(ColdDispatchRefusal::RuntimeGeneration) => eligible && origin_fits && !generation_fits,
            Ok(dispatch) => {
                &&& eligible && origin_fits && generation_fits
                &&& (dispatch.sandbox_id@, dispatch.allocation_id@, dispatch.operation_id@,
                    dispatch.originating_fence, dispatch.runtime_generation)
                    == (context.sandbox_id@, target->0.allocation_id@, context.operation_id@,
                        context.originating_fence, context.runtime_generation)
                &&& dispatch.bson_origin_fence as int == context.originating_fence as int
                &&& dispatch.bson_runtime_generation as int == context.runtime_generation as int
            },
        }
    }

    pub open spec fn cold_allocation_name_rule(sandbox: Seq<u8>, allocation: Seq<u8>) -> bool {
        &&& allocation.len() == sandbox.len() + 4
        &&& allocation[0] == 115 && allocation[1] == 98
            && allocation[2] == 120 && allocation[3] == 45
        &&& forall|i: int| 0 <= i < sandbox.len() ==> #[trigger] sandbox[i] == allocation[i + 4]
    }

    pub open spec fn cold_allocation_name_result(
        sandbox: Seq<u8>, allocation: Seq<u8>, matches: bool,
    ) -> bool {
        matches <==> cold_allocation_name_rule(sandbox, allocation)
    }

    pub open spec fn journaled_marker_rule(
        dispatch: ColdDispatch<'_>, marker: &AllocationMarker<'_>,
    ) -> bool {
        &&& marker.dispatch == dispatch
        &&& marker.version matches Some(version)
        &&& version.field@ == "provider_post_version"@ && version.value == 1
    }

    pub open spec fn allocation_marker_forms_rule(
        dispatch: ColdDispatch<'_>, forms: &[AllocationMarker<'_>; 2],
    ) -> bool {
        &&& forms@[0].dispatch == dispatch && forms@[0].version is None
        &&& journaled_marker_rule(dispatch, &forms@[1])
    }
}
