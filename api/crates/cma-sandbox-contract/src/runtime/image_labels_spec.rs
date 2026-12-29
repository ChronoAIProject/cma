verus! {

pub open spec fn pool_image_label_rule(
    runtime: Option<&str>,
    bootstrap: Option<&str>,
    runtime_version: &str,
    bootstrap_version: &str,
    refusal: Option<PoolImageLabelRefusal>,
) -> bool {
    let runtime_ok = runtime is Some && runtime->Some_0@ == runtime_version@;
    let bootstrap_ok = bootstrap is Some && bootstrap->Some_0@ == bootstrap_version@;
    &&& (refusal == Some(PoolImageLabelRefusal::RuntimeContract)) == !runtime_ok
    &&& (refusal == Some(PoolImageLabelRefusal::BootstrapContract)) == (runtime_ok && !bootstrap_ok)
    &&& refusal.is_none() == (runtime_ok && bootstrap_ok)
}

}
