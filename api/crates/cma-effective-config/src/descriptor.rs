use crate::{
    descriptor_validity::valid_descriptor,
    observation_rules::{folded_contains, folded_suffix, protect_descriptor, scope_applies},
};
use serde::Serialize;
use std::marker::PhantomData;
use std::time::Duration;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

const FILE_SUFFIX: &[u8] = b"_file";
const SENSITIVE: &[&[u8]] = &[
    b"secret",
    b"token",
    b"key",
    b"credential",
    b"password",
    b"passwd",
    b"authorization",
    b"private",
    b"certificate",
];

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

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadPhase {
    Startup,
    Conditional,
    Deferred,
    OperatorCommand,
    Build,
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

impl Descriptor {
    // formal: no decision — Return the stored descriptor spelling exactly.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    // formal: core — Protect explicit secret kinds, ASCII-insensitive file suffixes and names containing a sensitive word. | observation_rules::protect_descriptor
    pub(crate) fn protected(&self) -> bool {
        let name = self.name.as_bytes();
        protect_descriptor(
            self.kind == Kind::Protected,
            folded_suffix(name, FILE_SUFFIX),
            SENSITIVE.iter().any(|part| folded_contains(name, part)),
        )
    }

    // formal: core — Check the spelling of descriptor names, dependencies and labels and require a reason exactly for the deferred phase. | descriptor_validity::valid_descriptor
    pub(crate) fn valid(&self) -> bool {
        valid_descriptor(
            self.name,
            self.dependencies,
            self.labels,
            self.phase == ReadPhase::Deferred,
            self.deferred_reason.is_some(),
        )
    }
}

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

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Service {
    AgentManager,
    EventGateway,
    WebBuild,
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

    // formal: blocked — Require an exact registered descriptor identity. | pointer identity | Static pointer equality supplies the registration evidence. | observation::descriptor_identity_refuses_same_name_but_still_performs_the_read
    pub(crate) fn owns(self, descriptor: &Descriptor) -> bool {
        self.descriptors
            .iter()
            .any(|registered| std::ptr::eq(*registered, descriptor))
    }
}
