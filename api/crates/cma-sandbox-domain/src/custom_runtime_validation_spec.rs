use vstd::string::StringSliceAdditionalSpecFns;

verus! {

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
    sandbox: &str, requested_sandbox: &str, native: bool, equivalent: bool,
) -> bool {
    equivalent <==> sandbox@ == requested_sandbox@ && native
}

pub open spec fn custom_migration_request_rule(
    key: &str, revision: u64, current_revision: u64, valid: bool,
) -> bool {
    valid <==> {
        &&& 0 < revision <= current_revision
        &&& key.spec_bytes().len() <= 256
        &&& cma_types::resource_access::has_non_whitespace(key@)
        &&& !crate::home_recovery::has_control_character(key@)
    }
}

pub open spec fn custom_repository_size_rule(image_bytes: usize, eligible: bool) -> bool {
    eligible <==> image_bytes <= 512
}

pub open spec fn custom_repository_untagged(component: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < component.len() ==> #[trigger] component[i] != b':'
}

pub open spec fn custom_repository_rule(
    repository: Option<(&str, &[u8])>, admitted: Option<&str>,
) -> bool {
    match repository {
        Some((repository, component)) => {
            let eligible = custom_repository_untagged(component@);
            &&& (eligible ==> admitted == Some(repository))
            &&& (!eligible ==> admitted is None)
        }
        None => admitted is None,
    }
}

pub open spec fn custom_repository_match_rule(
    profile: Option<&str>, requested: Option<&str>, equivalent: bool,
) -> bool {
    equivalent <==> custom_image_identity(profile, requested)
}

pub open spec fn custom_runtime_validation_rule<E>(observed: Option<Result<(), E>>, result: Result<(), E>) -> bool {
    match observed {
        Some(validation) => result == validation,
        None => result is Ok,
    }
}

pub open spec fn custom_state_source_rule(
    source: u64, high_water: u64, expected: &str, target: &str, valid: bool,
) -> bool {
    valid == (0 < source <= high_water && expected@ != target@)
}

pub open spec fn custom_state_rule(state: CustomRuntimeState<'_>, valid: bool) -> bool {
    valid <==> {
        &&& (state.completion is None ==> state.effective@ == state.expected@)
        &&& (state.completion matches Some(parsed) ==> parsed && state.effective@ == state.target@)
    }
}

pub open spec fn custom_pending_update_rule(
    pending: bool, request: Option<RuntimeUpdateRequest<'_>>, target: &str, valid: bool,
) -> bool {
    valid == (!pending || (request matches Some(request)
        && !request.automatic && request.image@ == target@ && !request.completed))
}

pub open spec fn custom_admitted_update_rule(
    pending: bool, admitted: Option<&str>, effective: &str, target: &str, valid: bool,
) -> bool {
    valid == (admitted is None || (admitted matches Some(image)
        && (image@ == effective@ || (pending && image@ == target@))))
}

pub open spec fn custom_binding_action_rule(
    handle: &str, required: &str, image: &str, effective: &str, target: &str,
    pending: bool, action: CustomBindingAction,
) -> bool {
    if handle@ != required@ {
        action is Refuse
    } else if image@ == effective@ {
        action is Keep
    } else if pending && image@ == target@ {
        action is CheckSuccessor
    } else {
        action is Refuse
    }
}

pub open spec fn retained_custom_binding_rule(
    status: SandboxStatus, admitted: bool, started: bool, source: u64,
    generation: Option<u64>, equivalent: bool,
) -> bool {
    equivalent == ((admitted || status is Failed || status is Retiring || status is Retired)
        && started && (generation matches Some(number) && number > source))
}

}
