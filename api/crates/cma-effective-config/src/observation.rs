use crate::descriptor::{Bundle, Descriptor, Kind};
use crate::redaction::{self, PublicValue};
use crate::{
    HttpOrigin, HttpOriginList, Labels, Mode, Protected, PublicProjection, Registry, SecretSlot,
    Setting,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleId {
    FeatureSwitches,
    RepositoryRuntimeImages,
}

impl BundleId {
    fn name(self) -> &'static str {
        match self {
            Self::FeatureSwitches => "CHRONO_FEATURE_SWITCHES",
            Self::RepositoryRuntimeImages => "CHRONO_REPOSITORY_RUNTIME_IMAGES",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Origin {
    Default,
    Env,
    SecretFile,
    FeatureBundle(BundleId),
    StandaloneOverride(BundleId),
    Derived,
}

impl Origin {
    fn wire(self) -> &'static str {
        match self {
            Self::Default | Self::Derived => "default",
            Self::Env | Self::SecretFile => "env",
            Self::FeatureBundle(_) => "feature_bundle",
            Self::StandaloneOverride(_) => "standalone_override",
        }
    }

    fn bundle(self) -> Option<BundleId> {
        match self {
            Self::FeatureBundle(id) | Self::StandaloneOverride(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    OutsideScope,
    ConditionDisabled,
    CompatibilityInput,
    StagingOnly,
    BackgroundRead,
    RequestRead,
    Rotation,
    OperatorOnly,
    BuildOnly,
    MissingObservation,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum State {
    Effective,
    NotApplicable(Reason),
    IgnoredCompat(Reason),
    Deferred(Reason),
}

impl State {
    fn wire(self) -> &'static str {
        match self {
            Self::Effective => "effective",
            Self::NotApplicable(_) => "not_applicable",
            Self::IgnoredCompat(_) => "ignored_compat",
            Self::Deferred(_) => "deferred",
        }
    }

    fn reason(self) -> Option<Reason> {
        match self {
            Self::Effective => None,
            Self::NotApplicable(reason) | Self::IgnoredCompat(reason) | Self::Deferred(reason) => {
                Some(reason)
            }
        }
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Code {
    Unregistered,
    InvalidDescriptor,
    MissingObservation,
    UnresolvedRead,
    ConflictingObservation,
    ProjectionRefused,
    InvalidState,
}

#[derive(PartialEq)]
struct Observed {
    state: State,
    origin: Option<Origin>,
    value: Option<PublicValue>,
}

pub(crate) struct Entry {
    observation: Option<Observed>,
    pending: bool,
}

pub struct Recorder {
    pub(crate) registry: Registry,
    pub(crate) mode: Mode,
    entries: BTreeMap<&'static str, Entry>,
    pub(crate) errors: BTreeSet<(Option<&'static str>, Code)>,
}

impl Recorder {
    pub fn new(registry: Registry, mode: Mode) -> Self {
        Self {
            registry,
            mode,
            entries: BTreeMap::new(),
            errors: BTreeSet::new(),
        }
    }

    fn entry(&mut self, descriptor: &'static Descriptor) -> Option<&mut Entry> {
        if !self.registry.owns(descriptor) {
            self.errors.insert((None, Code::Unregistered));
            return None;
        }
        if !descriptor.valid() {
            self.errors.insert((None, Code::InvalidDescriptor));
            return None;
        }
        Some(self.entries.entry(descriptor.name).or_insert(Entry {
            observation: None,
            pending: false,
        }))
    }

    pub(crate) fn note_read(&mut self, descriptor: &'static Descriptor) {
        if let Some(entry) = self.entry(descriptor) {
            entry.pending = true;
        }
    }

    fn store(&mut self, descriptor: &'static Descriptor, observation: Observed) {
        let Some(entry) = self.entry(descriptor) else {
            return;
        };
        // A fresh read can adopt a new resolution. Two conflicting claims for
        // the same read leave the snapshot incomplete rather than choosing one.
        if !entry.pending
            && entry
                .observation
                .as_ref()
                .is_some_and(|old| old != &observation)
        {
            self.errors
                .insert((Some(descriptor.name), Code::ConflictingObservation));
            return;
        }
        entry.pending = false;
        entry.observation = Some(observation);
    }

    fn public(
        &mut self,
        descriptor: &'static Descriptor,
        origin: Origin,
        projector: impl FnOnce() -> Option<PublicValue>,
    ) {
        let protected = descriptor.protected();
        let value = (!protected).then(projector).flatten();
        if !protected && value.is_none() && self.registry.owns(descriptor) {
            self.errors
                .insert((Some(descriptor.name), Code::ProjectionRefused));
        }
        self.store(
            descriptor,
            Observed {
                state: State::Effective,
                origin: Some(origin),
                value,
            },
        );
    }

    pub fn resolve<T: PublicProjection>(
        &mut self,
        setting: &'static Setting<T>,
        value: T,
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || value.project());
    }

    pub fn resolve_label(
        &mut self,
        setting: &'static Setting<Labels>,
        index: usize,
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || {
            redaction::label(setting.descriptor(), index)
        });
    }

    pub fn resolve_http_origin(
        &mut self,
        setting: &'static Setting<HttpOrigin>,
        value: &str,
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || redaction::origin(value));
    }

    pub fn resolve_http_origins(
        &mut self,
        setting: &'static Setting<HttpOriginList>,
        values: &[impl AsRef<str>],
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || redaction::origins(values));
    }

    pub fn observe_secret(&mut self, setting: &'static Setting<Protected>, origin: Origin) {
        self.masked(setting.descriptor(), origin);
    }

    pub fn observe_dynamic_secret(
        &mut self,
        setting: &'static Setting<SecretSlot>,
        origin: Origin,
    ) {
        self.masked(setting.descriptor(), origin);
    }

    fn masked(&mut self, descriptor: &'static Descriptor, origin: Origin) {
        self.store(
            descriptor,
            Observed {
                state: State::Effective,
                origin: Some(origin),
                value: None,
            },
        );
    }

    pub fn observe_bundle(&mut self, setting: &'static Setting<Bundle>, origin: Origin) {
        let descriptor = setting.descriptor();
        let value = (!descriptor.protected()).then(|| PublicValue::Text("[EXPANDED]".into()));
        self.store(
            descriptor,
            Observed {
                state: State::Effective,
                origin: Some(origin),
                value,
            },
        );
    }

    pub fn mark<T>(&mut self, setting: &'static Setting<T>, state: State) {
        let descriptor = setting.descriptor();
        if state == State::Effective
            || matches!(state, State::Deferred(reason) if Some(reason) != descriptor.deferred_reason)
        {
            if self.entry(descriptor).is_some() {
                self.errors
                    .insert((Some(descriptor.name), Code::InvalidState));
            }
            return;
        }
        self.store(
            descriptor,
            Observed {
                state,
                origin: None,
                value: None,
            },
        );
    }

    pub(crate) fn row(&mut self, descriptor: &'static Descriptor) -> Row {
        let entry = self.entries.remove(descriptor.name);
        let applies = descriptor.scope.applies(self.mode);
        let observed = match entry {
            Some(Entry { pending: true, .. }) if applies => {
                self.errors
                    .insert((Some(descriptor.name), Code::UnresolvedRead));
                missing()
            }
            _ if !applies => Observed {
                state: State::NotApplicable(Reason::OutsideScope),
                origin: None,
                value: None,
            },
            Some(Entry {
                observation: Some(observed),
                ..
            }) => observed,
            _ => match descriptor.deferred_reason {
                Some(reason) => Observed {
                    state: State::Deferred(reason),
                    origin: None,
                    value: None,
                },
                None => {
                    self.errors
                        .insert((Some(descriptor.name), Code::MissingObservation));
                    missing()
                }
            },
        };
        Row::new(descriptor, observed)
    }
}

fn missing() -> Observed {
    Observed {
        state: State::Deferred(Reason::MissingObservation),
        origin: None,
        value: None,
    }
}

#[derive(Serialize)]
pub(crate) struct Row {
    pub name: &'static str,
    pub kind: String,
    pub state: &'static str,
    pub value: PublicValue,
    pub source: Option<&'static str>,
    pub redacted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    via: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle: Option<&'static str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    depends_on: &'static [&'static str],
    #[serde(skip)]
    pub effect: bool,
    #[serde(skip)]
    pub container: bool,
}

impl Row {
    fn new(descriptor: &Descriptor, observed: Observed) -> Self {
        let public = !descriptor.protected();
        let redacted = !public || (observed.state == State::Effective && observed.value.is_none());
        let origin = observed.origin;
        let bundle = origin.and_then(Origin::bundle);
        let via = match origin {
            Some(Origin::SecretFile) => Some("secret_file"),
            Some(Origin::Derived) => Some("derived"),
            _ => match bundle {
                Some(BundleId::FeatureSwitches) => Some("feature_switches"),
                Some(BundleId::RepositoryRuntimeImages) => Some("repository_runtime_images"),
                None => None,
            },
        };
        Self {
            name: descriptor.name,
            kind: if public {
                descriptor.kind.name()
            } else {
                Kind::Protected.name()
            },
            state: observed.state.wire(),
            value: if redacted {
                PublicValue::Text("[REDACTED]".into())
            } else {
                observed.value.unwrap_or(PublicValue::Null)
            },
            source: origin.map(Origin::wire),
            redacted,
            reason: observed.state.reason(),
            via,
            bundle: bundle.map(BundleId::name),
            depends_on: descriptor.dependencies,
            effect: descriptor.effect,
            container: descriptor.kind == Kind::Bundle,
        }
    }
}
