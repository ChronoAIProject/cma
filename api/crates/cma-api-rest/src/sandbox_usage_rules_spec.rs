verus! {

pub open spec fn sandbox_usage_observation_rule(requested: u64, observed: u64, result: u64) -> bool {
    &&& requested <= result
    &&& observed <= result
    &&& (result == requested || result == observed)
}

pub open spec fn sandbox_usage_page_rule<T>(
    limit: Option<u16>, cursor: &Option<T>, result: (u16, &Option<T>),
) -> bool {
    &&& result.1 == cursor
    &&& (limit.is_none() ==> result.0 == 50)
    &&& (limit.is_some() ==> result.0 == limit.unwrap())
}

}
