//! Serde unit variants for the checked descriptor and observation enums.
//!
//! Keep the variant selection separate from the serializer call so the checked
//! enum definitions and their rules do not depend on the Serde trait in Verus.
//! The indices and names are the original Serde unit-variant representation.

use crate::observation::Code;
use crate::{BundleId, Mode, ReadPhase, Reason, Scope, Service};
use serde::{Serialize, Serializer};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::mode_variant_rule(mode, variant)))]
pub fn mode_variant(mode: Mode) -> (u32, &'static str) {
    match mode {
        Mode::Execution => (0, "execution"),
        Mode::BackendFree => (1, "backend-free"),
        Mode::OperatorCommand => (2, "operator-command"),
        Mode::Build => (3, "build"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::scope_variant_rule(scope, variant)))]
pub fn scope_variant(scope: Scope) -> (u32, &'static str) {
    match scope {
        Scope::Serve => (0, "serve"),
        Scope::Execution => (1, "execution"),
        Scope::BackendFree => (2, "backend_free"),
        Scope::OperatorCommand => (3, "operator_command"),
        Scope::Build => (4, "build"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::bundle_variant_rule(bundle, variant)))]
pub fn bundle_variant(bundle: BundleId) -> (u32, &'static str) {
    match bundle {
        BundleId::FeatureSwitches => (0, "feature_switches"),
        BundleId::RepositoryRuntimeImages => (1, "repository_runtime_images"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::reason_variant_rule(reason, variant)))]
pub fn reason_variant(reason: Reason) -> (u32, &'static str) {
    match reason {
        Reason::OutsideScope => (0, "outside_scope"),
        Reason::ConditionDisabled => (1, "condition_disabled"),
        Reason::CompatibilityInput => (2, "compatibility_input"),
        Reason::StagingOnly => (3, "staging_only"),
        Reason::BackgroundRead => (4, "background_read"),
        Reason::RequestRead => (5, "request_read"),
        Reason::Rotation => (6, "rotation"),
        Reason::OperatorOnly => (7, "operator_only"),
        Reason::BuildOnly => (8, "build_only"),
        Reason::MissingObservation => (9, "missing_observation"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::code_variant_rule(code, variant)))]
pub fn code_variant(code: Code) -> (u32, &'static str) {
    match code {
        Code::Unregistered => (0, "unregistered"),
        Code::InvalidDescriptor => (1, "invalid_descriptor"),
        Code::MissingObservation => (2, "missing_observation"),
        Code::UnresolvedRead => (3, "unresolved_read"),
        Code::ConflictingObservation => (4, "conflicting_observation"),
        Code::ProjectionRefused => (5, "projection_refused"),
        Code::InvalidState => (6, "invalid_state"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::phase_variant_rule(phase, variant)))]
pub fn phase_variant(phase: ReadPhase) -> (u32, &'static str) {
    match phase {
        ReadPhase::Startup => (0, "startup"),
        ReadPhase::Conditional => (1, "conditional"),
        ReadPhase::Deferred => (2, "deferred"),
        ReadPhase::OperatorCommand => (3, "operator_command"),
        ReadPhase::Build => (4, "build"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(variant => ensures crate::checked_wire_variants::service_variant_rule(service, variant)))]
pub fn service_variant(service: Service) -> (u32, &'static str) {
    match service {
        Service::AgentManager => (0, "agent-manager"),
        Service::EventGateway => (1, "event-gateway"),
        Service::WebBuild => (2, "web-build"),
    }
}

impl Serialize for Mode {
    // formal: core — Forward the original Mode unit variant to the supplied serializer. | wire_variants::mode_variant
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = mode_variant(*self);
        serializer.serialize_unit_variant("Mode", index, name)
    }
}

impl Serialize for Scope {
    // formal: core — Forward the original Scope unit variant to the supplied serializer. | wire_variants::scope_variant
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = scope_variant(*self);
        serializer.serialize_unit_variant("Scope", index, name)
    }
}

impl Serialize for BundleId {
    // formal: core — Forward the original BundleId unit variant to the supplied serializer. | wire_variants::bundle_variant
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = bundle_variant(*self);
        serializer.serialize_unit_variant("BundleId", index, name)
    }
}

impl Serialize for Reason {
    // formal: core — Forward the original Reason unit variant to the supplied serializer. | wire_variants::reason_variant
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = reason_variant(*self);
        serializer.serialize_unit_variant("Reason", index, name)
    }
}

impl Serialize for Code {
    // formal: core — Forward the original Code unit variant to the supplied serializer. | wire_variants::code_variant
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = code_variant(*self);
        serializer.serialize_unit_variant("Code", index, name)
    }
}

#[cfg(test)]
mod serde_probe_tests;

#[cfg(test)]
mod tests {
    use super::{serde_probe_tests::UnitVariant, Code};
    use serde::Serialize;

    #[test]
    fn coverage_codes_keep_serde_unit_variants() {
        let cases = [
            (Code::Unregistered, "unregistered"),
            (Code::InvalidDescriptor, "invalid_descriptor"),
            (Code::MissingObservation, "missing_observation"),
            (Code::UnresolvedRead, "unresolved_read"),
            (Code::ConflictingObservation, "conflicting_observation"),
            (Code::ProjectionRefused, "projection_refused"),
            (Code::InvalidState, "invalid_state"),
        ];
        for (index, (code, name)) in cases.iter().enumerate() {
            assert_eq!(serde_json::to_value(code).unwrap(), *name);
            assert_eq!(
                code.serialize(UnitVariant::Capture).unwrap(),
                ("Code", index as u32, *name),
            );
            assert_eq!(
                code.serialize(UnitVariant::Refuse).unwrap_err().to_string(),
                "synthetic variant refusal",
            );
            for (other_index, (other, _)) in cases.iter().enumerate() {
                assert_eq!(code == other, index == other_index);
                assert_eq!(code.cmp(other), index.cmp(&other_index));
                assert_eq!(code.partial_cmp(other), Some(index.cmp(&other_index)));
            }
        }
    }
}
