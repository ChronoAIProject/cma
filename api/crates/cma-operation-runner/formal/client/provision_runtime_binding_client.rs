use cma_operation_runner::fenced_timeout::provision_runtime_binding_rules::{
    provision_runtime_binding, provision_runtime_saved, provision_runtime_status_action,
    ProvisionRuntimeStatusAction as Action,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use vstd::prelude::*;

verus! {

pub fn check_provision_runtime_status(observed: Result<Option<u64>, u64>) {
    let actual = provision_runtime_status_action(observed);
    assert((actual is Missing) == (observed == Ok(None))); // checks provision_runtime_status_result with provision_runtime_binding_client::check_provision_runtime_status in fenced_timeout::provision_runtime_binding::post_pod_binding_reads_before_sampling_and_returns_only_the_saved_parent
    assert((actual is Bind) == (observed matches Ok(Some(_))));
    assert((actual is ProviderFailure) == (observed is Err));
    assert(actual matches Action::Bind(boot) ==> observed == Ok(Some(boot)));
    assert(actual matches Action::ProviderFailure(error) ==> observed == Err(error));

    let missing = provision_runtime_status_action(Ok::<Option<u64>, u64>(None));
    assert(missing is Missing);
    let present = provision_runtime_status_action(Ok::<Option<u64>, u64>(Some(29)));
    assert(present matches Action::Bind(boot) && boot == 29);
    let failed = provision_runtime_status_action(Err::<Option<u64>, u64>(41));
    assert(failed matches Action::ProviderFailure(error) && error == 41);
}

pub fn check_provision_runtime_binding(
    handle: RuntimeHandle, boot: String, image: String, generation: u64, time: String,
) {
    let (binding, high_water) = provision_runtime_binding(handle, boot, image, generation, time);
    assert(high_water == generation); // checks provision_runtime_binding_result with provision_runtime_binding_client::check_provision_runtime_binding in fenced_timeout::provision_runtime_binding::post_pod_binding_reads_before_sampling_and_returns_only_the_saved_parent
    assert(binding.provision_generation == Some(generation));
    assert(binding.boot_id == Some(boot));
    assert(binding.runtime_id == handle.0);
    assert(binding.runtime_version == image);
    assert(binding.bound_at == time);
}

pub fn check_provision_runtime_saved(parent: u64, saved: Result<(), u64>) {
    let actual = provision_runtime_saved(parent, saved);
    assert((actual == Ok(parent)) == (saved == Ok(()))); // checks provision_runtime_saved_result with provision_runtime_binding_client::check_provision_runtime_saved in fenced_timeout::provision_runtime_binding::post_pod_binding_reads_before_sampling_and_returns_only_the_saved_parent
    assert((actual is Ok) == (saved is Ok));
    assert(actual matches Err(error) ==> saved == Err(error));

    let accepted = provision_runtime_saved(47u64, Ok::<(), u64>(()));
    assert(accepted == Ok(47u64));
    let refused = provision_runtime_saved(47u64, Err(17u64));
    assert(refused == Err(17u64));
}

}
