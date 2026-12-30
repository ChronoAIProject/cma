use crate::{
    descriptor_validity::valid_descriptor,
    observation_rules::{descriptor_protected, scope_applies},
};
use serde::Serialize;
use std::marker::PhantomData;
use std::time::Duration;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Mode {
    Execution,
    BackendFree,
    OperatorCommand,
    Build,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Scope {
    Serve,
    Execution,
    BackendFree,
    OperatorCommand,
    Build,
}

impl Scope {
    // formal: core — Apply the descriptor scope to the recorder mode. | observation_rules::scope_applies
    pub(crate) const fn applies(self, mode: Mode) -> bool {
        scope_applies(self, mode)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum ReadPhase {
    Startup,
    Conditional,
    Deferred,
    OperatorCommand,
    Build,
}

impl Serialize for ReadPhase {
    // formal: blocked — Serialize the original phase using the legacy enum index and name. | Serde dispatch | Generic serialization is opaque to the verifier. | generated::typed_setting_constructors_keep_the_supplied_scope_and_phase
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, tag) = match self {
            Self::Startup => (0, "startup"),
            Self::Conditional => (1, "conditional"),
            Self::Deferred => (2, "deferred"),
            Self::OperatorCommand => (3, "operator_command"),
            Self::Build => (4, "build"),
        };
        serializer.serialize_unit_variant("ReadPhase", index, tag)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Bool,
    Integer,
    Duration,
    Float32,
    Float64,
    Enum,
    HttpOrigin,
    HttpOriginList,
    Protected,
    Bundle,
    OptionalBool,
    OptionalInteger,
    OptionalDuration,
}

#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures crate::checked_descriptor_validity::kind_name_rule(kind, name)))]
pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Bool => "bool",
        Kind::Integer => "integer",
        Kind::Duration => "duration_ns",
        Kind::Float32 => "f32",
        Kind::Float64 => "f64",
        Kind::Enum => "enum",
        Kind::HttpOrigin => "http_origin",
        Kind::HttpOriginList => "http_origin_list",
        Kind::Protected => "secret",
        Kind::Bundle => "bundle",
        Kind::OptionalBool => "optional_bool",
        Kind::OptionalInteger => "optional_integer",
        Kind::OptionalDuration => "optional_duration_ns",
    }
}

pub struct Protected;
pub struct SecretSlot;
pub struct HttpOrigin;
pub struct HttpOriginList;
pub struct Labels;
pub struct Bundle;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Descriptor {
    pub(crate) name: &'static str,
    pub(crate) kind: Kind,
    pub(crate) phase: ReadPhase,
    pub(crate) scope: Scope,
    pub(crate) dependencies: &'static [&'static str],
    pub(crate) labels: &'static [&'static str],
    pub(crate) effect: bool,
    pub(crate) deferred_reason: Option<crate::Reason>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DescriptorFields {
    pub name: &'static str,
    pub kind: Kind,
    pub phase: ReadPhase,
    pub scope: Scope,
    pub dependencies: &'static [&'static str],
    pub labels: &'static [&'static str],
    pub effect: bool,
    pub deferred_reason: Option<crate::Reason>,
}

// Rule — Expose all fields of the same original descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures descriptor_fields_rule(descriptor, fields)))]
pub fn descriptor_fields(descriptor: &Descriptor) -> DescriptorFields {
    DescriptorFields {
        name: descriptor.name,
        kind: descriptor.kind,
        phase: descriptor.phase,
        scope: descriptor.scope,
        dependencies: descriptor.dependencies,
        labels: descriptor.labels,
        effect: descriptor.effect,
        deferred_reason: descriptor.deferred_reason,
    }
}

impl Descriptor {
    // formal: no decision — Return the stored descriptor spelling exactly.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    // formal: core — Apply the exact name and kind protection rule to the original descriptor. | observation_rules::descriptor_protected
    pub(crate) fn protected(&self) -> bool {
        is_protected(self)
    }

    // formal: core — Validate the original descriptor. | descriptor::validate_descriptor
    pub(crate) fn valid(&self) -> bool {
        validate_descriptor(self)
    }
}

// Rule — Compute protection for the original descriptor name and kind.
#[cfg_attr(verus_keep_ghost, verus_spec(protected => ensures descriptor_protection(descriptor, protected)))]
pub fn is_protected(descriptor: &Descriptor) -> bool {
    descriptor_protected(descriptor.kind, descriptor.name.as_bytes())
}

// Rule — Validate the exact name, dependencies, labels and deferred reason of this descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures valid_descriptor_instance(descriptor, accepted)))]
pub fn validate_descriptor(descriptor: &Descriptor) -> bool {
    valid_descriptor(
        descriptor.name,
        descriptor.dependencies,
        descriptor.labels,
        matches!(descriptor.phase, ReadPhase::Deferred),
        descriptor.deferred_reason.is_some(),
    )
}

#[cfg(verus_keep_ghost)]
include!("descriptor_spec.rs");

pub struct Setting<T> {
    descriptor: Descriptor,
    marker: PhantomData<fn() -> T>,
}

macro_rules! setting_with_descriptor {
    ($name:expr, $kind:expr, $scope:expr, $phase:expr, $labels:expr) => {
        Self {
            descriptor: Descriptor {
                name: $name,
                kind: $kind,
                scope: $scope,
                phase: $phase,
                dependencies: &[],
                labels: $labels,
                effect: false,
                deferred_reason: None,
            },
            marker: PhantomData,
        }
    };
}

impl<T> Setting<T> {
    // formal: no decision — Replace the stored dependency list with the exact supplied slice.
    pub const fn with_dependencies(mut self, dependencies: &'static [&'static str]) -> Self {
        self.descriptor.dependencies = dependencies;
        self
    }

    // formal: no decision — Set the existing effect field on the descriptor.
    pub const fn as_effect(mut self) -> Self {
        self.descriptor.effect = true;
        self
    }

    // formal: no decision — Carry the requested reason and its fixed deferred phase.
    pub const fn deferred(mut self, reason: crate::Reason) -> Self {
        self.descriptor.phase = ReadPhase::Deferred;
        self.descriptor.deferred_reason = Some(reason);
        self
    }

    // formal: no decision — Borrow the original descriptor from its typed handle.
    pub const fn descriptor(&'static self) -> &'static Descriptor {
        &self.descriptor
    }
}

macro_rules! setting_kind {
    ($ctor:ident, $type:ty, $kind:expr) => {
        impl Setting<$type> {
            // formal: no decision — Construct the typed descriptor with the fixed kind and the supplied name, scope and phase.
            pub const fn $ctor(name: &'static str, scope: Scope, phase: ReadPhase) -> Self {
                setting_with_descriptor!(name, $kind, scope, phase, &[])
            }
        }
    };
}

setting_kind!(protected, Protected, Kind::Protected);
setting_kind!(secret_slot, SecretSlot, Kind::Protected);
setting_kind!(bundle, Bundle, Kind::Bundle);
setting_kind!(boolean, bool, Kind::Bool);
setting_kind!(optional_boolean, Option<bool>, Kind::OptionalBool);
setting_kind!(integer, i64, Kind::Integer);
setting_kind!(optional_integer, Option<i64>, Kind::OptionalInteger);
setting_kind!(unsigned, u64, Kind::Integer);
setting_kind!(optional_unsigned, Option<u64>, Kind::OptionalInteger);
setting_kind!(duration, Duration, Kind::Duration);
setting_kind!(optional_duration, Option<Duration>, Kind::OptionalDuration);
setting_kind!(float32, f32, Kind::Float32);
setting_kind!(float64, f64, Kind::Float64);
setting_kind!(http_origin, HttpOrigin, Kind::HttpOrigin);
setting_kind!(http_origins, HttpOriginList, Kind::HttpOriginList);

impl Setting<Labels> {
    // formal: no decision — Construct the enum descriptor with the supplied name, scope, phase and exact label slice.
    pub const fn labels(
        name: &'static str,
        scope: Scope,
        phase: ReadPhase,
        options: &'static [&'static str],
    ) -> Self {
        setting_with_descriptor!(name, Kind::Enum, scope, phase, options)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Service {
    AgentManager,
    EventGateway,
    WebBuild,
}

impl Serialize for Service {
    // formal: blocked — Encode the original service unit variant. | Serde dispatch | The generic serializer owns the token encoding. | observation::empty_registry_keeps_distinct_digests_for_each_service
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::AgentManager => serializer.serialize_unit_variant("Service", 0, "agent-manager"),
            Self::EventGateway => serializer.serialize_unit_variant("Service", 1, "event-gateway"),
            Self::WebBuild => serializer.serialize_unit_variant("Service", 2, "web-build"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Registry {
    pub(crate) service: Service,
    pub(crate) descriptors: &'static [&'static Descriptor],
}

impl Registry {
    // formal: no decision — Carry the supplied service and descriptor slice.
    pub const fn new(service: Service, descriptors: &'static [&'static Descriptor]) -> Self {
        Self {
            service,
            descriptors,
        }
    }

    // formal: blocked — Require an exact registered descriptor identity. | std::ptr::eq | Pointer identity of the static descriptor supplies the membership evidence. The traversal over those identity results still needs its own contract. | observation::descriptor_identity_refuses_same_name_but_still_performs_the_read
    pub(crate) fn owns(self, descriptor: &Descriptor) -> bool {
        self.descriptors
            .iter()
            .any(|registered| std::ptr::eq(*registered, descriptor))
    }
}
