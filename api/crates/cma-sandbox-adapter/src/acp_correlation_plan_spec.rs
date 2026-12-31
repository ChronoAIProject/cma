verus! {

pub open spec fn permission_call_plan_rule<Id>(
    observed: Option<Id>, bounded: bool, plan: PermissionCallPlan<Id>,
) -> bool {
    &&& (plan is Missing <==> observed is None)
    &&& (plan is ValidateThenClone <==> observed is Some && bounded)
    &&& match plan {
        PermissionCallPlan::Missing => true,
        PermissionCallPlan::ValidateThenClone(id) => observed == Some(id),
        PermissionCallPlan::CloneThenValidate(id) => observed == Some(id),
    }
}

pub open spec fn call_validation_rule<Id>(
    observed: CallValue<Id>, bounded: bool, plan: CallValidation<Id>,
) -> bool {
    &&& (plan is Legacy <==> !bounded)
    &&& (plan is Refuse <==> bounded && observed is Other)
    &&& match plan {
        CallValidation::Legacy(id) => observed == CallValue::StringOrNumber(id)
            || observed == CallValue::Other(id),
        CallValidation::Bounded(id) => observed == CallValue::StringOrNumber(id),
        CallValidation::Refuse => true,
    }
}

}
