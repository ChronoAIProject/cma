verus! {

pub open spec fn application_pool_rule(
    maximum: Option<u32>, minimum: Option<u32>, limits: (u32, u32),
) -> bool {
    &&& limits.0 == match maximum { Some(value) => value, None => 64u32 }
    &&& (minimum is Some ==> minimum == Some(limits.1))
    &&& (minimum is None ==> limits.1 <= limits.0 && limits.1 <= 24
        && (limits.1 == limits.0 || limits.1 == 24))
}

} // verus!
