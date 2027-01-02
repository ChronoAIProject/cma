use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    runtime_binding::RuntimeBinding,
    sandbox_runtime_validation::*,
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_runtime_binding(binding: &RuntimeBinding, at: &str) {
    let valid = sandbox_runtime_binding(binding, at);
    assert(binding.bound_at@ != at@ ==> !valid); // checks sandbox_runtime_binding_result with check_sandbox_runtime_binding in sandbox_runtime_validation::sandbox_runtime_requires_exact_text_and_boot
}

pub fn check_sandbox_boot_home(runtime: Option<&RuntimeBinding>) {
    let required = sandbox_boot_home(runtime);
    assert(runtime is None ==> (required matches Ok(value) && !value)); // checks sandbox_boot_home_result with check_sandbox_boot_home in sandbox_runtime_validation::sandbox_runtime_requires_exact_text_and_boot
    assert((runtime matches Some(binding) && binding.boot_id is None) ==> (required matches Ok(value) && !value));
}

pub fn check_sandbox_generation(
    runtime: Option<&RuntimeBinding>, high_water: u64, reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>,
) {
    let ghost has_reservation = reservation is Some;
    let valid = sandbox_generation(runtime, high_water, reservation, held);
    assert(has_reservation && held is None ==> !valid); // checks sandbox_generation_result with check_sandbox_generation in sandbox_runtime_validation::sandbox_generation_binds_original_revive_or_image_operation
    assert(has_reservation && runtime is Some ==> !valid);
    assert(!has_reservation && runtime is None ==> valid);
}

pub fn check_sandbox_capture_lease(lease: Option<CaptureLease<'_>>, next_fence: u64) {
    let ghost at_fence = lease is Some && lease->0.fence == next_fence;
    let valid = sandbox_capture_lease(lease, next_fence);
    assert(at_fence ==> !valid); // checks sandbox_capture_lease_result with check_sandbox_capture_lease in sandbox_runtime_validation::sandbox_capture_keeps_exact_runtime_and_original_writer_hold
}

pub fn check_sandbox_capture(status: SandboxStatus, runtime: Option<&RuntimeBinding>, capture: Option<Capture<'_>>) {
    let ghost has_capture = capture is Some;
    let valid = sandbox_capture(status, runtime, capture);
    assert(has_capture && status is Paused ==> !valid); // checks sandbox_capture_result with check_sandbox_capture in sandbox_runtime_validation::sandbox_capture_keeps_exact_runtime_and_original_writer_hold
    assert(has_capture && runtime is None ==> !valid);
    assert(!has_capture ==> valid);
}

pub fn check_sandbox_runtime_generation(runtime: Option<&RuntimeBinding>, high_water: u64) {
    let absent = || -> (answer: Option<u8>)
        ensures answer is None
    { None };
    assert(absent.requires(()));
    assert(absent.ensures((), None::<u8>));
    assert forall |one: Option<u8>, other: Option<u8>|
        #[trigger] absent.ensures((), one) && #[trigger] absent.ensures((), other)
        implies one == other by {}
    assert(generation_home_one_answer(runtime, absent));
    let valid = sandbox_runtime_generation(runtime, high_water, None, None, absent);
    assert((runtime matches Some(binding) && binding.boot_id is Some) ==> !valid); // checks sandbox_runtime_generation_result with check_sandbox_runtime_generation in sandbox_runtime_validation::sandbox_generation_checks_boot_before_the_exact_home
    assert(runtime is None ==> valid);
}

pub proof fn sandbox_runtime_generation_has_one_answer<A, F: FnOnce() -> Option<A>>(
    runtime: Option<&RuntimeBinding>, high_water: u64, reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>, attach: F, one: bool, other: bool,
)
    requires
        generation_home_one_answer(runtime, attach),
        sandbox_runtime_generation_result(runtime, high_water, reservation, held, attach, one),
        sandbox_runtime_generation_result(runtime, high_water, reservation, held, attach, other),
    ensures one == other,
{
}

}
