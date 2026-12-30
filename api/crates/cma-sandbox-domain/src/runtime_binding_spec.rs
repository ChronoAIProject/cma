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

pub open spec fn exact_runtime_binding_fields(value: &RuntimeBinding)
    -> (Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)
{
    let boot = match &value.boot_id {
        Some(boot) => Some(boot@),
        None => None,
    };
    (boot, value.runtime_id@, value.runtime_version@, value.provision_generation, value.bound_at@)
}

pub open spec fn exact_runtime_binding_rule(left: &RuntimeBinding, right: &RuntimeBinding, equal: bool) -> bool {
    equal == (exact_runtime_binding_fields(left) == exact_runtime_binding_fields(right))
}

} // verus!
