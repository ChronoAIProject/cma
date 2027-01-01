verus! {

pub open spec fn pool_generation_zero_rule(generation: &u64, result: bool) -> bool {
    result <==> *generation == 0
}

pub open spec fn pool_logical_shape_rule(
    original: (bool, u32, u32),
    observed: (bool, u32, u32),
    image_matches: bool,
    home_matches: bool,
    result: bool,
) -> bool {
    !result <==> original.0 != observed.0 || original.1 != observed.1
        || original.2 != observed.2 || !image_matches || !home_matches
}

}
