use crate::descriptor::{descriptor_fields, kind_name, Bundle, Descriptor, Kind};
use crate::observation_rules::{self, ObservationUpdate, PublishedValue};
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

    // formal: core — Check descriptor identity before validity and record an unnamed refusal before looking up the entry. | observation_rules::descriptor_entry_refusal
    fn entry(&mut self, descriptor: &'static Descriptor) -> Option<&mut Entry> {
        let owned = self.registry.owns(descriptor);
        if let Some(refusal) = observation_rules::descriptor_entry_refusal(owned, descriptor) {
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
        match observation_rules::plan_observation_update(
            entry.pending,
            entry.observation.as_ref(),
            observation,
        ) {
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

    // formal: core — Publish the planned observation and any named projection refusal. | observation_rules::plan_public_observation
    fn public(
        &mut self,
        descriptor: &'static Descriptor,
        origin: Origin,
        projector: impl FnOnce() -> Option<PublicValue>,
    ) {
        let (observation, refusal) = observation_rules::plan_public_observation(
            descriptor, origin, projector, |input| self.registry.owns(input),
        );
        if let Some(code) = refusal {
            self.errors.insert((Some(descriptor.name), code));
        }
        self.store(descriptor, observation);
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

    // formal: core — Store the checked expansion marker for the original bundle. | observation_rules::descriptor_bundle_value
    pub fn observe_bundle(&mut self, setting: &'static Setting<Bundle>, origin: Origin) {
        let descriptor = setting.descriptor();
        let value = observation_rules::descriptor_bundle_value(descriptor)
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

    // formal: core — Refuse an effective mark or a deferred-reason mismatch and validate the descriptor before naming the refusal. | observation_rules::accepts_descriptor_mark
    pub fn mark<T>(&mut self, setting: &'static Setting<T>, state: State) {
        let descriptor = setting.descriptor();
        if !observation_rules::accepts_descriptor_mark(state, descriptor.deferred_reason) {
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

    // formal: core — Select the row from scope, pending read, saved observation and deferred metadata in that order. | observation_rules::plan_published_observation
    pub(crate) fn row(&mut self, descriptor: &'static Descriptor) -> Row {
        let entry = self.entries.remove(descriptor.name);
        let evidence = entry.map(|entry| (entry.pending, entry.observation));
        let (observed, refusal) = observation_rules::plan_published_observation(
            descriptor.scope,
            self.mode,
            evidence,
            descriptor.deferred_reason,
        );
        if let Some(refusal) = refusal {
            self.errors.insert((Some(descriptor.name), refusal));
        }
        Row::new(descriptor, observed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowValue {
    Redacted(&'static str),
    Original(PublicValue),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowValueWire<'a> {
    Redacted(&'static str),
    Original(&'a PublicValue),
}

#[cfg_attr(verus_keep_ghost, verus_spec(wire => ensures row_value_wire_rule(value, wire)))]
pub fn row_value_wire(value: &RowValue) -> RowValueWire<'_> {
    match value {
        RowValue::Redacted(text) => RowValueWire::Redacted(text),
        RowValue::Original(value) => RowValueWire::Original(value),
    }
}

impl Serialize for RowValue {
    // formal: core — Serialize the checked redaction token or original sanitized value. | observation::row_value_wire
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match row_value_wire(self) {
            RowValueWire::Redacted(text) => serializer.serialize_str(text),
            RowValueWire::Original(value) => value.serialize(serializer),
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
