use serde::Serialize;
use std::marker::PhantomData;
use std::time::Duration;

const SENSITIVE: &[&str] = &[
    "secret",
    "token",
    "key",
    "credential",
    "password",
    "passwd",
    "authorization",
    "private",
    "certificate",
];

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Execution,
    BackendFree,
    OperatorCommand,
    Build,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Serve,
    Execution,
    BackendFree,
    OperatorCommand,
    Build,
}

impl Scope {
    pub(crate) const fn applies(self, mode: Mode) -> bool {
        matches!(
            (self, mode),
            (Self::Serve, Mode::Execution | Mode::BackendFree)
                | (Self::Execution, Mode::Execution)
                | (Self::BackendFree, Mode::BackendFree)
                | (Self::OperatorCommand, Mode::OperatorCommand)
                | (Self::Build, Mode::Build)
        )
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

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Kind {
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
    Optional(&'static Kind),
}

impl Kind {
    pub(crate) fn name(self) -> String {
        match self {
            Self::Optional(inner) => format!("optional_{}", inner.name()),
            _ => match self {
                Self::Bool => "bool",
                Self::Integer => "integer",
                Self::Duration => "duration_ns",
                Self::Float32 => "f32",
                Self::Float64 => "f64",
                Self::Enum => "enum",
                Self::HttpOrigin => "http_origin",
                Self::HttpOriginList => "http_origin_list",
                Self::Protected => "secret",
                Self::Bundle => "bundle",
                Self::Optional(_) => unreachable!(),
            }
            .into(),
        }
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
    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn protected(&self) -> bool {
        let name = self.name.to_ascii_lowercase();
        self.kind == Kind::Protected
            || name.ends_with("_file")
            || SENSITIVE.iter().any(|part| name.contains(part))
    }

    pub(crate) fn valid(&self) -> bool {
        valid_name(self.name)
            && self.dependencies.iter().all(|name| valid_name(name))
            && self
                .labels
                .iter()
                .all(|label| valid_name(label) && label.len() <= 32)
            && (self.phase == ReadPhase::Deferred) == self.deferred_reason.is_some()
    }
}

pub(crate) fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub struct Setting<T> {
    descriptor: Descriptor,
    marker: PhantomData<fn() -> T>,
}

impl<T> Setting<T> {
    const fn new(name: &'static str, kind: Kind, scope: Scope, phase: ReadPhase) -> Self {
        Self {
            descriptor: Descriptor {
                name,
                kind,
                scope,
                phase,
                dependencies: &[],
                labels: &[],
                effect: false,
                deferred_reason: None,
            },
            marker: PhantomData,
        }
    }

    pub const fn with_dependencies(mut self, dependencies: &'static [&'static str]) -> Self {
        self.descriptor.dependencies = dependencies;
        self
    }

    pub const fn as_effect(mut self) -> Self {
        self.descriptor.effect = true;
        self
    }

    pub const fn deferred(mut self, reason: crate::Reason) -> Self {
        self.descriptor.phase = ReadPhase::Deferred;
        self.descriptor.deferred_reason = Some(reason);
        self
    }

    pub const fn descriptor(&'static self) -> &'static Descriptor {
        &self.descriptor
    }
}

macro_rules! setting_kind {
    ($ctor:ident, $type:ty, $kind:expr) => {
        impl Setting<$type> {
            pub const fn $ctor(name: &'static str, scope: Scope, phase: ReadPhase) -> Self {
                Self::new(name, $kind, scope, phase)
            }
        }
    };
}

setting_kind!(protected, Protected, Kind::Protected);
setting_kind!(secret_slot, SecretSlot, Kind::Protected);
setting_kind!(bundle, Bundle, Kind::Bundle);
setting_kind!(boolean, bool, Kind::Bool);
setting_kind!(optional_boolean, Option<bool>, Kind::Optional(&Kind::Bool));
setting_kind!(integer, i64, Kind::Integer);
setting_kind!(
    optional_integer,
    Option<i64>,
    Kind::Optional(&Kind::Integer)
);
setting_kind!(unsigned, u64, Kind::Integer);
setting_kind!(
    optional_unsigned,
    Option<u64>,
    Kind::Optional(&Kind::Integer)
);
setting_kind!(duration, Duration, Kind::Duration);
setting_kind!(
    optional_duration,
    Option<Duration>,
    Kind::Optional(&Kind::Duration)
);
setting_kind!(float32, f32, Kind::Float32);
setting_kind!(float64, f64, Kind::Float64);
setting_kind!(http_origin, HttpOrigin, Kind::HttpOrigin);
setting_kind!(http_origins, HttpOriginList, Kind::HttpOriginList);

impl Setting<Labels> {
    pub const fn labels(
        name: &'static str,
        scope: Scope,
        phase: ReadPhase,
        options: &'static [&'static str],
    ) -> Self {
        let mut setting = Self::new(name, Kind::Enum, scope, phase);
        setting.descriptor.labels = options;
        setting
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
    pub const fn new(service: Service, descriptors: &'static [&'static Descriptor]) -> Self {
        Self {
            service,
            descriptors,
        }
    }

    pub(crate) fn owns(self, descriptor: &Descriptor) -> bool {
        self.descriptors
            .iter()
            .any(|registered| std::ptr::eq(*registered, descriptor))
    }
}
