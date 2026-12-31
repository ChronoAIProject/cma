verus! {

pub open spec fn recovery_generation_rule(
    observed: Option<u64>, reserved: Option<u64>, current: u64, result: u64,
) -> bool {
    &&& observed is Some ==> result == observed->0
    &&& observed is None && reserved is Some ==> result == reserved->0
    &&& observed is None && reserved is None ==> result == current
}

}
