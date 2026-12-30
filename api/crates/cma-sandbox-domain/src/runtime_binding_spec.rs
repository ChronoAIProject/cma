verus! {

pub open spec fn runtime_environment_rule(
    retained: &RuntimeBinding,
    current: &RuntimeBinding,
    matches: bool,
) -> bool {
    matches <==> (
        retained.runtime_id@,
        retained.runtime_version@,
        retained.provision_generation,
    ) == (
        current.runtime_id@,
        current.runtime_version@,
        current.provision_generation,
    )
}

} // verus!
