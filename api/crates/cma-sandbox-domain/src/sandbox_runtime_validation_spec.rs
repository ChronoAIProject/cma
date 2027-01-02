use crate::runtime_binding::{exact_runtime_binding_rule, runtime_boot_id_shape_rule};
use cma_types::clock::{checked::timestamp, utc_text_result};
use cma_types::resource_access::{digest_rule, has_non_whitespace};
use cma_types::{has_control, no_edge_whitespace};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn sandbox_runtime_text(text: Seq<char>) -> bool {
    1 <= encode_utf8(text).len() <= 512 && no_edge_whitespace(text) && !has_control(text)
}

pub open spec fn sandbox_runtime_binding_result(binding: &RuntimeBinding, at: &str, valid: bool) -> bool {
    valid <==> runtime_boot_id_shape_rule(binding, true)
        && sandbox_runtime_text(binding.runtime_id@)
        && sandbox_runtime_text(binding.runtime_version@)
        && binding.bound_at@ == at@ && !timestamp(encode_utf8(binding.bound_at@), None)
}

pub open spec fn sandbox_boot_home_result(runtime: Option<&RuntimeBinding>, result: Result<bool, ()>) -> bool {
    let malformed = runtime matches Some(value) && runtime_boot_id_shape_rule(value, false);
    let booted = runtime matches Some(value) && value.boot_id is Some;
    match result {
        Ok(required) => !malformed && required == booted,
        Err(()) => malformed,
    }
}

pub open spec fn sandbox_generation_result(
    runtime: Option<&RuntimeBinding>, high_water: u64, reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>, valid: bool,
) -> bool {
    let live = runtime matches Some(value) && value.provision_generation matches Some(generation);
    let accepted_runtime = !live || (runtime matches Some(value) && value.provision_generation matches Some(generation)
        && 1 <= generation <= high_water);
    let accepted_reservation = reservation is None || (reservation matches Some(reserved)
        && runtime is None && reserved.generation == high_water && high_water > 0
        && (held matches Some(lease)
            && (lease.kind is ReviveSandbox || lease.kind is UpdateSandboxImage)
            && lease.id@ == reserved.operation_id@));
    valid <==> accepted_runtime && accepted_reservation
}

pub open spec fn sandbox_capture_lease_result(lease: Option<CaptureLease<'_>>, next_fence: u64, valid: bool) -> bool {
    valid <==> lease is None || (lease matches Some(value)
        && has_non_whitespace(value.holder@) && 1 <= value.fence < next_fence
        && !utc_text_result(value.expires_at, None))
}

pub open spec fn sandbox_capture_result(
    status: SandboxStatus, runtime: Option<&RuntimeBinding>, capture: Option<Capture<'_>>, valid: bool,
) -> bool {
    valid <==> capture is None || (capture matches Some(value)
        && digest_rule(value.id.spec_bytes()) && !utc_text_result(value.started_at, None)
        && value.epoch > 0 && (runtime matches Some(live) && exact_runtime_binding_rule(live, value.runtime, true))
        && (status is Active || status is Retiring || status is Failed)
        && value.next_fence > 0 && !utc_text_result(value.ready_at, None)
        && sandbox_capture_lease_result(value.lease, value.next_fence, true))
}

#[verifier::prophetic]
pub open spec fn generation_home_one_answer<A, F: FnOnce() -> Option<A>>(
    runtime: Option<&RuntimeBinding>, attach: F,
) -> bool {
    sandbox_boot_home_result(runtime, Ok(true)) ==> {
        &&& attach.requires(())
        &&& exists |attachment: Option<A>| #[trigger] attach.ensures((), attachment)
        &&& forall |one: Option<A>, other: Option<A>|
            #[trigger] attach.ensures((), one) && #[trigger] attach.ensures((), other) ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn sandbox_runtime_generation_result<A, F: FnOnce() -> Option<A>>(
    runtime: Option<&RuntimeBinding>, high_water: u64, reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>, attach: F, valid: bool,
) -> bool {
    let attached = exists |home: A| #[trigger] attach.ensures((), Some(home));
    valid <==> sandbox_generation_result(runtime, high_water, reservation, held, true)
        && (sandbox_boot_home_result(runtime, Ok(false))
            || (sandbox_boot_home_result(runtime, Ok(true)) && attached))
}

}
