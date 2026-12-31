verus! {
    pub open spec fn unoccupied_name_rule<T, R>(
        candidate: T, live_row: Option<R>, choice: Option<T>,
    ) -> bool {
        &&& ((choice is None) <==> (live_row is Some))
        &&& match choice { Some(name) => name == candidate, None => true }
    }

    pub open spec fn name_lookup_result_rule<T, R, E>(
        candidate: T, observed: Result<Option<R>, E>, result: Result<Option<T>, E>,
    ) -> bool {
        match observed {
            Err(error) => result == Err(error),
            Ok(None) => result == Ok(Some(candidate)),
            Ok(Some(_)) => result == Ok(None),
        }
    }

    pub open spec fn live_name_lookup_rule(owner: &str, name: &str, plan: LiveNameLookup) -> bool {
        &&& plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
        &&& plan.name.0@ == "name"@ && plan.name.1@ == name@
        &&& plan.retired_at@ == "retired_at"@
        &&& plan.projection.0@ == "_id"@ && plan.projection.1 == 1
    }
}
