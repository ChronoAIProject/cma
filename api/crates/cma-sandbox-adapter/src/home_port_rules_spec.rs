verus! {

pub open spec fn home_preparation_route_rule<Receipt, Post>(
    plan: HomePreparationPlan<Receipt, Post>, poll: bool, result: HomePreparationStep<Receipt, Post>,
) -> bool {
    match plan {
        HomePreparationPlan::Existing(receipt) => result == HomePreparationStep::Return(receipt),
        HomePreparationPlan::Create(post) => {
            &&& poll ==> result == HomePreparationStep::Poll(post)
            &&& !poll ==> result is Withhold
        },
    }
}

pub open spec fn selected_home_route_rule<T>(native: bool, local: Option<T>, hosted: Option<T>, result: Option<T>) -> bool {
    &&& native ==> result == hosted
    &&& !native ==> result == local
}

pub open spec fn native_finality_scope_rule<T>(native: bool, scope: Option<T>, result: Option<T>) -> bool {
    &&& native ==> result == scope
    &&& !native ==> result.is_none()
}

pub open spec fn home_scope_matches_rule(recorded: Option<&str>, requested: &str, result: bool) -> bool {
    result <==> recorded.is_some() && recorded.unwrap()@ == requested@
}

pub open spec fn home_scope_observed_rule(observed: Option<bool>, result: bool) -> bool {
    result <==> observed == Some(true)
}

}
