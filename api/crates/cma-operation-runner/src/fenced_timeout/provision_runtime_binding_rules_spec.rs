verus! {

pub open spec fn provision_runtime_status_result<Status, ProviderError>(
    observed: Result<Option<Status>, ProviderError>,
    action: ProvisionRuntimeStatusAction<Status, ProviderError>,
) -> bool {
    match action {
        ProvisionRuntimeStatusAction::Bind(status) => observed == Ok(Some(status)),
        ProvisionRuntimeStatusAction::Missing => observed == Ok(None),
        ProvisionRuntimeStatusAction::ProviderFailure(error) => observed == Err(error),
    }
}

pub open spec fn provision_runtime_binding_result(
    handle: RuntimeHandle,
    boot_id: String,
    image: String,
    generation: u64,
    bound_at: String,
    result: (RuntimeBinding, u64),
) -> bool {
    let (binding, high_water) = result;
    &&& binding.boot_id == Some(boot_id)
    &&& binding.runtime_id == handle.0
    &&& binding.runtime_version == image
    &&& binding.provision_generation == Some(generation)
    &&& binding.bound_at == bound_at
    &&& high_water == generation
}

pub open spec fn provision_runtime_saved_result<Parent, Error>(
    parent: Parent,
    saved: Result<(), Error>,
    result: Result<Parent, Error>,
) -> bool {
    match result {
        Ok(current) => saved is Ok && current == parent,
        Err(error) => saved == Err(error),
    }
}

}
