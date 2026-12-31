pub mod checked_wire_variants {
    use crate::observation::Code;
    pub use crate::wire_variants::{
        bundle_variant, code_variant, mode_variant, phase_variant, reason_variant, scope_variant,
        service_variant,
    };
    use crate::{BundleId, Mode, ReadPhase, Reason, Scope, Service};
    use vstd::prelude::*;

    verus! {

    pub open spec fn phase_variant_rule(phase: ReadPhase, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => phase == ReadPhase::Startup && variant.1@ == "startup"@,
            1u32 => phase == ReadPhase::Conditional && variant.1@ == "conditional"@,
            2u32 => phase == ReadPhase::Deferred && variant.1@ == "deferred"@,
            3u32 => phase == ReadPhase::OperatorCommand && variant.1@ == "operator_command"@,
            4u32 => phase == ReadPhase::Build && variant.1@ == "build"@,
            _ => false,
        }
    }

    pub open spec fn service_variant_rule(service: Service, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => service == Service::AgentManager && variant.1@ == "agent-manager"@,
            1u32 => service == Service::EventGateway && variant.1@ == "event-gateway"@,
            2u32 => service == Service::WebBuild && variant.1@ == "web-build"@,
            _ => false,
        }
    }

    pub open spec fn mode_variant_rule(mode: Mode, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => mode == Mode::Execution && variant.1@ == "execution"@,
            1u32 => mode == Mode::BackendFree && variant.1@ == "backend-free"@,
            2u32 => mode == Mode::OperatorCommand && variant.1@ == "operator-command"@,
            3u32 => mode == Mode::Build && variant.1@ == "build"@,
            _ => false,
        }
    }

    pub open spec fn scope_variant_rule(scope: Scope, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => scope == Scope::Serve && variant.1@ == "serve"@,
            1u32 => scope == Scope::Execution && variant.1@ == "execution"@,
            2u32 => scope == Scope::BackendFree && variant.1@ == "backend_free"@,
            3u32 => scope == Scope::OperatorCommand && variant.1@ == "operator_command"@,
            4u32 => scope == Scope::Build && variant.1@ == "build"@,
            _ => false,
        }
    }

    pub open spec fn bundle_variant_rule(bundle: BundleId, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => bundle == BundleId::FeatureSwitches && variant.1@ == "feature_switches"@,
            1u32 => bundle == BundleId::RepositoryRuntimeImages
                && variant.1@ == "repository_runtime_images"@,
            _ => false,
        }
    }

    pub open spec fn reason_variant_rule(reason: Reason, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => reason == Reason::OutsideScope && variant.1@ == "outside_scope"@,
            1u32 => reason == Reason::ConditionDisabled && variant.1@ == "condition_disabled"@,
            2u32 => reason == Reason::CompatibilityInput && variant.1@ == "compatibility_input"@,
            3u32 => reason == Reason::StagingOnly && variant.1@ == "staging_only"@,
            4u32 => reason == Reason::BackgroundRead && variant.1@ == "background_read"@,
            5u32 => reason == Reason::RequestRead && variant.1@ == "request_read"@,
            6u32 => reason == Reason::Rotation && variant.1@ == "rotation"@,
            7u32 => reason == Reason::OperatorOnly && variant.1@ == "operator_only"@,
            8u32 => reason == Reason::BuildOnly && variant.1@ == "build_only"@,
            9u32 => reason == Reason::MissingObservation && variant.1@ == "missing_observation"@,
            _ => false,
        }
    }

    pub open spec fn code_variant_rule(code: Code, variant: (u32, &str)) -> bool {
        match variant.0 {
            0u32 => code == Code::Unregistered && variant.1@ == "unregistered"@,
            1u32 => code == Code::InvalidDescriptor && variant.1@ == "invalid_descriptor"@,
            2u32 => code == Code::MissingObservation && variant.1@ == "missing_observation"@,
            3u32 => code == Code::UnresolvedRead && variant.1@ == "unresolved_read"@,
            4u32 => code == Code::ConflictingObservation && variant.1@ == "conflicting_observation"@,
            5u32 => code == Code::ProjectionRefused && variant.1@ == "projection_refused"@,
            6u32 => code == Code::InvalidState && variant.1@ == "invalid_state"@,
            _ => false,
        }
    }

    }
}
