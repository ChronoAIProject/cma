use cma_effective_config::checked_wire_variants as variants;

verus! {

pub fn check_mode_variant(mode: Mode) {
    let actual = variants::mode_variant(mode);
    let ghost valid = match mode {
        Mode::Execution => actual.0 == 0 && actual.1@ == "execution"@,
        Mode::BackendFree => actual.0 == 1 && actual.1@ == "backend-free"@,
        Mode::OperatorCommand => actual.0 == 2 && actual.1@ == "operator-command"@,
        Mode::Build => actual.0 == 3 && actual.1@ == "build"@,
    };
    assert(valid); // checks mode_variant_rule as mode_variant with check_mode_variant in generated::public_enums_keep_generated_tags_and_payload_equality
}

pub fn check_scope_variant(scope: Scope) {
    let actual = variants::scope_variant(scope);
    let ghost valid = match scope {
        Scope::Serve => actual.0 == 0 && actual.1@ == "serve"@,
        Scope::Execution => actual.0 == 1 && actual.1@ == "execution"@,
        Scope::BackendFree => actual.0 == 2 && actual.1@ == "backend_free"@,
        Scope::OperatorCommand => actual.0 == 3 && actual.1@ == "operator_command"@,
        Scope::Build => actual.0 == 4 && actual.1@ == "build"@,
    };
    assert(valid); // checks scope_variant_rule as scope_variant with check_scope_variant in generated::public_enums_keep_generated_tags_and_payload_equality
}

pub fn check_bundle_variant(bundle: BundleId) {
    let actual = variants::bundle_variant(bundle);
    let ghost valid = match bundle {
        BundleId::FeatureSwitches => actual.0 == 0 && actual.1@ == "feature_switches"@,
        BundleId::RepositoryRuntimeImages =>
            actual.0 == 1 && actual.1@ == "repository_runtime_images"@,
    };
    assert(valid); // checks bundle_variant_rule as bundle_variant with check_bundle_variant in generated::public_enums_keep_generated_tags_and_payload_equality
}

pub fn check_reason_variant(reason: Reason) {
    let actual = variants::reason_variant(reason);
    let ghost valid = match reason {
        Reason::OutsideScope => actual.0 == 0 && actual.1@ == "outside_scope"@,
        Reason::ConditionDisabled => actual.0 == 1 && actual.1@ == "condition_disabled"@,
        Reason::CompatibilityInput => actual.0 == 2 && actual.1@ == "compatibility_input"@,
        Reason::StagingOnly => actual.0 == 3 && actual.1@ == "staging_only"@,
        Reason::BackgroundRead => actual.0 == 4 && actual.1@ == "background_read"@,
        Reason::RequestRead => actual.0 == 5 && actual.1@ == "request_read"@,
        Reason::Rotation => actual.0 == 6 && actual.1@ == "rotation"@,
        Reason::OperatorOnly => actual.0 == 7 && actual.1@ == "operator_only"@,
        Reason::BuildOnly => actual.0 == 8 && actual.1@ == "build_only"@,
        Reason::MissingObservation => actual.0 == 9 && actual.1@ == "missing_observation"@,
    };
    assert(valid); // checks reason_variant_rule as reason_variant with check_reason_variant in generated::public_enums_keep_generated_tags_and_payload_equality
}

pub fn check_code_variant(code: Code) {
    let actual = variants::code_variant(code);
    let ghost valid = match code {
        Code::Unregistered => actual.0 == 0 && actual.1@ == "unregistered"@,
        Code::InvalidDescriptor => actual.0 == 1 && actual.1@ == "invalid_descriptor"@,
        Code::MissingObservation => actual.0 == 2 && actual.1@ == "missing_observation"@,
        Code::UnresolvedRead => actual.0 == 3 && actual.1@ == "unresolved_read"@,
        Code::ConflictingObservation => actual.0 == 4 && actual.1@ == "conflicting_observation"@,
        Code::ProjectionRefused => actual.0 == 5 && actual.1@ == "projection_refused"@,
        Code::InvalidState => actual.0 == 6 && actual.1@ == "invalid_state"@,
    };
    assert(valid); // checks code_variant_rule as code_variant with check_code_variant in observation::encoded_coverage_is_bounded_after_the_registry_budget
}

pub fn check_phase_variant(phase: cma_effective_config::ReadPhase) {
    use cma_effective_config::ReadPhase;
    let actual = variants::phase_variant(phase);
    let ghost exact = match phase {
        ReadPhase::Startup => actual.0 == 0 && actual.1@ == "startup"@,
        ReadPhase::Conditional => actual.0 == 1 && actual.1@ == "conditional"@,
        ReadPhase::Deferred => actual.0 == 2 && actual.1@ == "deferred"@,
        ReadPhase::OperatorCommand => actual.0 == 3 && actual.1@ == "operator_command"@,
        ReadPhase::Build => actual.0 == 4 && actual.1@ == "build"@,
    };
    assert(exact); // checks phase_variant_rule as phase-variant with check_phase_variant in generated::typed_setting_constructors_keep_the_supplied_scope_and_phase
}

pub fn check_service_variant(service: Service) {
    let actual = variants::service_variant(service);
    let ghost exact = match service {
        Service::AgentManager => actual.0 == 0 && actual.1@ == "agent-manager"@,
        Service::EventGateway => actual.0 == 1 && actual.1@ == "event-gateway"@,
        Service::WebBuild => actual.0 == 2 && actual.1@ == "web-build"@,
    };
    assert(exact); // checks service_variant_rule as service-variant with check_service_variant in observation::empty_registry_keeps_distinct_digests_for_each_service
}

proof fn unit_variant_literals() {
    assert(variants::mode_variant_rule(Mode::Execution, (0u32, "execution")));
    assert(variants::mode_variant_rule(Mode::Build, (3u32, "build")));
    assert(!variants::mode_variant_rule(Mode::Build, (4u32, "build")));
    assert(variants::scope_variant_rule(Scope::Serve, (0u32, "serve")));
    assert(variants::scope_variant_rule(Scope::Build, (4u32, "build")));
    assert(!variants::scope_variant_rule(Scope::Build, (5u32, "build")));
    assert(variants::bundle_variant_rule(BundleId::FeatureSwitches, (0u32, "feature_switches")));
    assert(variants::bundle_variant_rule(BundleId::RepositoryRuntimeImages, (1u32, "repository_runtime_images")));
    assert(!variants::bundle_variant_rule(BundleId::RepositoryRuntimeImages, (2u32, "repository_runtime_images")));
    assert(variants::reason_variant_rule(Reason::OutsideScope, (0u32, "outside_scope")));
    assert(variants::reason_variant_rule(Reason::MissingObservation, (9u32, "missing_observation")));
    assert(!variants::reason_variant_rule(Reason::MissingObservation, (10u32, "missing_observation")));
    assert(variants::code_variant_rule(Code::Unregistered, (0u32, "unregistered")));
    assert(variants::code_variant_rule(Code::InvalidState, (6u32, "invalid_state")));
    assert(!variants::code_variant_rule(Code::InvalidState, (7u32, "invalid_state")));
}

}
