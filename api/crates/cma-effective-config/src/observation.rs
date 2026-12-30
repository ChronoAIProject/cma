use crate::descriptor::{descriptor_fields, kind_name, Bundle, Descriptor, Kind};
use crate::observation_rules::{self, ObservationUpdate, PublishedValue, RowSelection};
use crate::redaction::{self, PublicValue};
use crate::{
    HttpOrigin, HttpOriginList, Labels, Mode, Protected, PublicProjection, Registry, SecretSlot,
    Setting,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("row_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum BundleId {
    FeatureSwitches,
    RepositoryRuntimeImages,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Origin {
    Default,
    Env,
    SecretFile,
    FeatureBundle(BundleId),
    StandaloneOverride(BundleId),
    Derived,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum State {
    Effective,
    NotApplicable(Reason),
    IgnoredCompat(Reason),
    Deferred(Reason),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum Code {
    Unregistered,
    InvalidDescriptor,
    MissingObservation,
    UnresolvedRead,
    ConflictingObservation,
    ProjectionRefused,
    InvalidState,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq)]
pub struct Observed {
    pub state: State,
    pub origin: Option<Origin>,
    pub value: Option<PublicValue>,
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
    const EMPTY_ENTRIES: BTreeMap<&'static str, Entry> = BTreeMap::new();
    const NO_ERRORS: BTreeSet<(Option<&'static str>, Code)> = BTreeSet::new();

    // formal: no decision — Carry the supplied registry and mode into an empty recorder.
    pub fn new(registry: Registry, mode: Mode) -> Self {
        Self {
            registry,
            mode,
            entries: Self::EMPTY_ENTRIES,
            errors: Self::NO_ERRORS,
        }
    }

    // formal: core — Check descriptor identity before validity and record an unnamed refusal before looking up the entry. | observation_rules::entry_refusal
    fn entry(&mut self, descriptor: &'static Descriptor) -> Option<&mut Entry> {
        let owned = self.registry.owns(descriptor);
        if let Some(refusal) = observation_rules::entry_refusal(owned, owned && descriptor.valid())
        {
            self.errors.insert((None, refusal));
            return None;
        }
        Some(self.entries.entry(descriptor.name).or_insert(Entry {
            observation: None,
            pending: false,
        }))
    }

    // formal: core — Mark a read pending only for an admitted descriptor. | observation_rules::entry_refusal
    pub(crate) fn note_read(&mut self, descriptor: &'static Descriptor) {
        if let Some(entry) = self.entry(descriptor) {
            entry.pending = true;
        }
    }

    // formal: core — Store the proposed observation or report the named conflict while preserving the previous state. | observation_rules::plan_observation_update
    fn store(&mut self, descriptor: &'static Descriptor, observation: Observed) {
        let Some(entry) = self.entry(descriptor) else {
            return;
        };
        // A fresh read can adopt a new resolution. Two conflicting claims for
        // the same read leave the snapshot incomplete rather than choosing one.
        let differs = entry
            .observation
            .as_ref()
            .is_some_and(|old| old != &observation);
        match observation_rules::plan_observation_update(entry.pending, differs, observation) {
            ObservationUpdate::Report(code) => {
                self.errors.insert((Some(descriptor.name), code));
            }
            ObservationUpdate::Store {
                pending,
                observation,
            } => {
                entry.pending = pending;
                entry.observation = Some(observation);
            }
        }
    }

    // formal: core — Project only eligible public values and record a named refusal for a missing registered public projection. | observation_rules::project_if_public
    fn public(
        &mut self,
        descriptor: &'static Descriptor,
        origin: Origin,
        projector: impl FnOnce() -> Option<PublicValue>,
    ) {
        let protected = descriptor.protected();
        let value = observation_rules::project_if_public(protected, projector);
        if observation_rules::missing_public_projection(protected, value.is_some())
            && self.registry.owns(descriptor)
        {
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

    // formal: core — Supply the typed projection of the original resolved value to the recorder's public observation path. | observation_rules::missing_public_projection
    pub fn resolve<T: PublicProjection>(
        &mut self,
        setting: &'static Setting<T>,
        value: T,
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || value.project());
    }

    // formal: core — Supply the exact indexed label to the recorder's public observation path. | observation_rules::missing_public_projection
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

    // formal: core — Supply the checked origin to the recorder's public observation path. | observation_rules::missing_public_projection
    pub fn resolve_http_origin(
        &mut self,
        setting: &'static Setting<HttpOrigin>,
        value: &str,
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || redaction::origin(value));
    }

    // formal: core — Supply the checked origin list to the recorder's public observation path. | observation_rules::missing_public_projection
    pub fn resolve_http_origins(
        &mut self,
        setting: &'static Setting<HttpOriginList>,
        values: &[impl AsRef<str>],
        origin: Origin,
    ) {
        self.public(setting.descriptor(), origin, || redaction::origins(values));
    }

    // formal: core — Submit an effective protected observation with its origin and no value to the normal conflict check. | observation_rules::reject_conflict
    pub fn observe_secret(&mut self, setting: &'static Setting<Protected>, origin: Origin) {
        self.masked(setting.descriptor(), origin);
    }

    // formal: core — Submit only the slot and origin to the normal conflict check. | observation_rules::reject_conflict
    pub fn observe_dynamic_secret(
        &mut self,
        setting: &'static Setting<SecretSlot>,
        origin: Origin,
    ) {
        self.masked(setting.descriptor(), origin);
    }

    // formal: core — Record the supplied origin and an absent value using the normal conflict check. | observation_rules::reject_conflict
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

    // formal: core — Store the expansion marker only for a public bundle and use the normal observation path. | observation_rules::bundle_value
    pub fn observe_bundle(&mut self, setting: &'static Setting<Bundle>, origin: Origin) {
        let descriptor = setting.descriptor();
        let value = observation_rules::bundle_value(descriptor.protected())
            .map(|text| PublicValue::Text(text.into()));
        self.store(
            descriptor,
            Observed {
                state: State::Effective,
                origin: Some(origin),
                value,
            },
        );
    }

    // formal: core — Refuse an effective mark or a deferred-reason mismatch and validate the descriptor before naming the refusal. | observation_rules::mark_allowed
    pub fn mark<T>(&mut self, setting: &'static Setting<T>, state: State) {
        let descriptor = setting.descriptor();
        let deferred_matches = match state {
            State::Deferred(reason) => Some(Some(reason) == descriptor.deferred_reason),
            _ => None,
        };
        if !observation_rules::mark_allowed(state == State::Effective, deferred_matches) {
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

    // formal: core — Select the row from scope, pending read, saved observation and deferred metadata in that order. | observation_rules::select_row
    pub(crate) fn row(&mut self, descriptor: &'static Descriptor) -> Row {
        let entry = self.entries.remove(descriptor.name);
        let applies = descriptor.scope.applies(self.mode);
        let evidence = entry.map(|entry| (entry.pending, entry.observation));
        let selected = observation_rules::select_row(applies, evidence, descriptor.deferred_reason);
        let observed = match selected {
            RowSelection::OutsideScope => Observed {
                state: State::NotApplicable(Reason::OutsideScope),
                origin: None,
                value: None,
            },
            RowSelection::UnresolvedRead => {
                self.errors
                    .insert((Some(descriptor.name), Code::UnresolvedRead));
                missing()
            }
            RowSelection::Observed(observed) => observed,
            RowSelection::Deferred(reason) => Observed {
                state: State::Deferred(reason),
                origin: None,
                value: None,
            },
            RowSelection::MissingObservation => {
                self.errors
                    .insert((Some(descriptor.name), Code::MissingObservation));
                missing()
            }
        };
        Row::new(descriptor, observed)
    }
}

// formal: no decision — Carry the fixed missing-observation state with no origin or value.
fn missing() -> Observed {
    Observed {
        state: State::Deferred(Reason::MissingObservation),
        origin: None,
        value: None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowValue {
    Redacted(&'static str),
    Original(PublicValue),
}

impl Serialize for RowValue {
    // formal: blocked — Encode the redaction token or the original sanitized value. | Serde dispatch | The serializer supplies the token encoding. | observation::projection_refusals_distinguish_missing_value_and_protected_input
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Redacted(text) => serializer.serialize_str(text),
            Self::Original(value) => value.serialize(serializer),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Row {
    pub name: &'static str,
    pub kind: &'static str,
    pub state: &'static str,
    pub value: RowValue,
    pub source: Option<&'static str>,
    pub redacted: bool,
    pub reason: Option<Reason>,
    pub via: Option<&'static str>,
    pub bundle: Option<&'static str>,
    pub depends_on: &'static [&'static str],
    pub effect: bool,
    pub container: bool,
    pub protected: bool,
}

#[derive(Serialize)]
#[serde(rename = "Row")]
struct WireRow<'a> {
    name: &'static str,
    kind: &'static str,
    state: &'static str,
    value: &'a RowValue,
    source: Option<&'static str>,
    redacted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<Reason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    via: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle: Option<&'static str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    depends_on: &'static [&'static str],
}

impl Serialize for Row {
    // formal: blocked — Encode the original published fields in wire order. | Serde dispatch | The generic serializer controls field omission and writes the JSON object. | observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WireRow {
            name: self.name,
            kind: self.kind,
            state: self.state,
            value: &self.value,
            source: self.source,
            redacted: self.redacted,
            reason: self.reason,
            via: self.via,
            bundle: self.bundle,
            depends_on: self.depends_on,
        }
        .serialize(serializer)
    }
}

impl Row {
    #[cfg_attr(verus_keep_ghost, verus_spec(row => ensures publication_row(descriptor, observed, &row)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(descriptor: &Descriptor, observed: Observed) -> Self {
        let fields = descriptor_fields(descriptor);
        let protected = crate::descriptor::is_protected(descriptor);
        let (redacted, publication) = observation_rules::publish_value(
            protected,
            matches!(observed.state, State::Effective),
            observed.value,
        );
        let value = match publication {
            PublishedValue::Redacted => RowValue::Redacted("[REDACTED]"),
            PublishedValue::Null => RowValue::Original(PublicValue::Null),
            PublishedValue::Original(value) => RowValue::Original(value),
        };
        let origin = observation_rules::origin_fields(observed.origin);
        let (state, reason) = observation_rules::state_fields(observed.state);
        Self {
            name: fields.name,
            kind: if protected {
                kind_name(Kind::Protected)
            } else {
                kind_name(fields.kind)
            },
            state,
            value,
            source: origin.source,
            redacted,
            reason,
            via: origin.via,
            bundle: origin.bundle,
            depends_on: fields.dependencies,
            effect: fields.effect,
            container: matches!(fields.kind, Kind::Bundle),
            protected,
        }
    }
}

// Rule — Collect precisely the unresolved public row names in snapshot order.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures unresolved_names(rows@, names@)))]
pub fn collect_unresolved(rows: &[Row]) -> Vec<&'static str> {
    let mut names = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            names@ =~= unresolved_prefix(rows@, index as int),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if observation_rules::unresolved_public(
            row.protected,
            row.state == "deferred",
            row.redacted,
        ) {
            names.push(row.name);
        }
        index += 1;
    }
    names
}
