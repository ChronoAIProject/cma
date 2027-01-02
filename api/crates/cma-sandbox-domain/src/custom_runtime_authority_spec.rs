use crate::home_recovery::{control_character, has_control_character};
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn effective_image_rule(
    managed: bool, effective: Option<&str>, profile: Option<&str>, image: Option<&str>,
) -> bool {
    &&& (managed ==> image is None)
    &&& (!managed && effective is Some ==> image == effective)
    &&& (!managed && effective is None ==> image == profile)
}

pub open spec fn binding_image_rule(
    managed: bool, bound: Option<&str>, machine: Option<&str>, effective: Option<&str>,
    profile: Option<&str>, image: Option<&str>,
) -> bool {
    &&& (managed && bound is Some ==> image == bound)
    &&& (managed && bound is None && machine is Some ==> image == machine)
    &&& (managed && bound is None && machine is None ==> image == profile)
    &&& (!managed && effective is None ==> image == profile)
    &&& (!managed && effective is Some && bound is Some ==> image == bound)
    &&& (!managed && effective is Some && bound is None ==> image == effective)
}

pub open spec fn custom_capture_image_rule(managed: bool, profile: Option<&str>, selected: Option<&str>) -> bool {
    &&& (managed ==> selected is None)
    &&& (!managed ==> selected == profile)
}

pub open spec fn custom_image_identity(held: Option<&str>, observed: Option<&str>) -> bool {
    match (held, observed) {
        (Some(held), Some(observed)) => held@ == observed@,
        _ => held is None && observed is None,
    }
}

pub open spec fn custom_origin_identity_rule(
    saved: RuntimeProfileIdentity<'_>, observed: RuntimeProfileIdentity<'_>, equivalent: bool,
) -> bool {
    equivalent <==> {
        &&& saved.sandbox@ == observed.sandbox@
        &&& saved.owner@ == observed.owner@
        &&& saved.profile@ == observed.profile@
        &&& saved.revision == observed.revision
        &&& saved.digest@ == observed.digest@
        &&& custom_image_identity(saved.image, observed.image)
    }
}

pub open spec fn custom_home_identity_rule(
    sandbox: &str, requested_sandbox: &str, native: bool, same_request: bool,
    same_receipt: bool, same_claim: bool, equivalent: bool,
) -> bool {
    equivalent <==> sandbox@ == requested_sandbox@ && native && same_request && same_receipt && same_claim
}

pub open spec fn custom_migration_request_rule(
    key: &str, revision: u64, current_revision: u64, valid: bool,
) -> bool {
    valid <==> {
        &&& 0 < revision <= current_revision
        &&& key.spec_bytes().len() <= 256
        &&& has_non_whitespace(key@)
        &&& !has_control_character(key@)
    }
}

pub open spec fn custom_repository_size_rule(image_bytes: usize, eligible: bool) -> bool {
    eligible <==> image_bytes <= 512
}

pub open spec fn custom_repository_rule(
    repository: Option<(&str, &[u8])>, admitted: Option<&str>,
) -> bool {
    let eligible = repository matches Some((_, component))
        && (forall |i: int| 0 <= i < component@.len() ==> #[trigger] component@[i] != b':');
    &&& (eligible ==> admitted == Some(repository.unwrap().0))
    &&& (!eligible ==> admitted is None)
}

pub open spec fn custom_repository_match_rule(
    profile: Option<&str>, expected: Option<&str>, target: Option<&str>, equivalent: bool,
) -> bool {
    equivalent <==> custom_image_identity(profile, expected) && custom_image_identity(profile, target)
}

pub open spec fn custom_runtime_validation_rule<E>(observed: Option<Result<(), E>>, result: Result<(), E>) -> bool {
    match observed {
        Some(validation) => result == validation,
        None => result == Ok(()),
    }
}

pub open spec fn custom_state_rule(state: CustomRuntimeState<'_>, valid: bool) -> bool {
    valid <==> {
        &&& 0 < state.source_generation <= state.high_water
        &&& state.expected@ != state.target@
        &&& (state.completion is None ==> state.effective@ == state.expected@)
        &&& (state.completion matches Some(parsed) ==> parsed && state.effective@ == state.target@)
    }
}

pub open spec fn custom_update_request_rule(
    pending: bool, request: Option<RuntimeUpdateRequest<'_>>, admitted: Option<&str>,
    effective: &str, target: &str, valid: bool,
) -> bool {
    valid <==> {
        &&& (pending ==> (request matches Some(request)
            && !request.automatic && request.image@ == target@ && !request.completed))
        &&& (admitted matches Some(image) ==> image@ == effective@ || (pending && image@ == target@))
    }
}

pub open spec fn retained_custom_binding_rule(binding: RetainedCustomBinding<'_>, equivalent: bool) -> bool {
    equivalent <==> {
        &&& binding.handle@ == binding.required_handle@
        &&& (binding.image@ != binding.effective@ ==> {
            &&& binding.pending
            &&& binding.image@ == binding.target@
            &&& (binding.target_admitted || binding.status is Failed
                || binding.status is Retiring || binding.status is Retired)
            &&& binding.started
            &&& (binding.generation matches Some(generation) && generation > binding.source_generation)
        })
    }
}


pub open spec fn legacy_recovery_coordinates_rule(coordinates: LegacyRecoveryCoordinates<'_>, eligible: bool) -> bool {
    eligible <==> {
        &&& coordinates.status is Failed
        &&& !(coordinates.has_runtime || coordinates.has_operation || coordinates.has_work_lease)
        &&& coordinates.failure_class matches Some(class) && class@ == "provisioning_failed"@
        &&& !(coordinates.has_failed_provision || coordinates.has_runtime_provision
            || coordinates.has_home_recovery || coordinates.has_checkpoint
            || coordinates.has_recovery || coordinates.recovery_attempted)
        &&& coordinates.suspended_generation matches Some(generation)
            && 0 < generation < coordinates.high_water
    }
}

}
