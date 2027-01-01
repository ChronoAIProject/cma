//! Startup observation decisions over the evidence supplied by the recorder.

use crate::descriptor::{Descriptor, Kind};
use crate::observation::{Code, Observed};
use crate::redaction::PublicValue;
use crate::{BundleId, Mode, Origin, Reason, Scope, State};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(applies => ensures crate::checked_observation::scope_rule(scope, mode, applies)))]
pub const fn scope_applies(scope: Scope, mode: Mode) -> bool {
    matches!(
        (scope, mode),
        (Scope::Serve, Mode::Execution | Mode::BackendFree)
            | (Scope::Execution, Mode::Execution)
            | (Scope::BackendFree, Mode::BackendFree)
            | (Scope::OperatorCommand, Mode::OperatorCommand)
            | (Scope::Build, Mode::Build)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures crate::checked_observation::entry_rule(owned, valid, refusal)))]
pub fn entry_refusal(owned: bool, valid: bool) -> Option<Code> {
    if !owned {
        Some(Code::Unregistered)
    } else if !valid {
        Some(Code::InvalidDescriptor)
    } else {
        None
    }
}

// Rule — A resolved read conflicts when an existing observation differs in state, origin, or value.
#[cfg_attr(verus_keep_ghost, verus_spec(reject => ensures crate::checked_observation::conflict_rule(pending, stored, offered, reject)))]
pub fn reject_conflict(pending: bool, stored: Option<&Observed>, offered: &Observed) -> bool {
    if pending {
        return false;
    }
    let Some(previous) = stored else {
        return false;
    };
    if previous.state != offered.state || previous.origin != offered.origin {
        return true;
    }
    match (&previous.value, &offered.value) {
        (None, None) | (Some(PublicValue::Null), Some(PublicValue::Null)) => false,
        (Some(PublicValue::Boolean(left)), Some(PublicValue::Boolean(right))) => left != right,
        (Some(PublicValue::Text(left)), Some(PublicValue::Text(right))) => {
            left.as_str() != right.as_str()
        }
        (Some(PublicValue::List(left)), Some(PublicValue::List(right))) => {
            if left.len() != right.len() {
                return true;
            }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    !pending,
                    stored == Some(previous),
                    previous.value == Some(PublicValue::List(*left)),
                    offered.value == Some(PublicValue::List(*right)),
                    previous.state == offered.state,
                    previous.origin == offered.origin,
                    index <= left.len() == right.len(),
                    forall |i: int| 0 <= i < index ==> (#[trigger] left@[i])@ == right@[i]@,
                decreases left.len() - index
            ))]
            while index < left.len() {
                if left[index].as_str() != right[index].as_str() {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        let position = index as int;
                        assert(left@[position]@ != right@[position]@);
                        assert(!(forall |i: int| 0 <= i < left@.len() ==>
                            (#[trigger] left@[i])@ == right@[i]@));
                        assert(!crate::checked_observation::same_observation(previous, offered));
                    }
                    return true;
                }
                index += 1;
            }
            false
        }
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationUpdate<T> {
    Report(Code),
    Store { pending: bool, observation: T },
}

// Rule — Report a conflicting claim or store the original observation and clear its pending read.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures crate::checked_observation::observation_update_rule(pending, stored, observation, update)))]
pub fn plan_observation_update(
    pending: bool,
    stored: Option<&Observed>,
    observation: Observed,
) -> ObservationUpdate<Observed> {
    if reject_conflict(pending, stored, &observation) {
        ObservationUpdate::Report(Code::ConflictingObservation)
    } else {
        ObservationUpdate::Store {
            pending: false,
            observation,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures crate::checked_observation::projection_rule(protected, produced_value, report)))]
pub fn missing_public_projection(protected: bool, produced_value: bool) -> bool {
    !protected && !produced_value
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures crate::checked_observation::bundle_rule(protected, value)))]
pub fn bundle_value(protected: bool) -> Option<&'static str> {
    if protected {
        None
    } else {
        Some("[EXPANDED]")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_observation::mark_rule(effective, deferred_matches, allowed)))]
pub fn mark_allowed(effective: bool, deferred_matches: Option<bool>) -> bool {
    !effective && !matches!(deferred_matches, Some(false))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowSelection<T, R> {
    OutsideScope,
    UnresolvedRead,
    Observed(T),
    Deferred(R),
    MissingObservation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures crate::checked_observation::row_rule(applies, entry, fallback, selection)))]
pub fn select_row<T, R>(
    applies: bool,
    entry: Option<(bool, Option<T>)>,
    fallback: Option<R>,
) -> RowSelection<T, R> {
    if !applies {
        return RowSelection::OutsideScope;
    }
    match entry {
        Some((true, _)) => RowSelection::UnresolvedRead,
        Some((false, Some(value))) => RowSelection::Observed(value),
        _ => match fallback {
            Some(reason) => RowSelection::Deferred(reason),
            None => RowSelection::MissingObservation,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(redacted => ensures crate::checked_observation::redaction_rule(protected, effective, has_value, redacted)))]
pub fn row_redacted(protected: bool, effective: bool, has_value: bool) -> bool {
    protected || (effective && !has_value)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublishedValue<T> {
    Redacted,
    Null,
    Original(T),
}

// Rule — Omit protected or unresolved effective values and otherwise retain the original public value.
#[cfg_attr(verus_keep_ghost, verus_spec(output => ensures crate::checked_observation::published_value_rule(protected, effective, value, output)))]
pub fn publish_value<T>(
    protected: bool,
    effective: bool,
    value: Option<T>,
) -> (bool, PublishedValue<T>) {
    if row_redacted(protected, effective, value.is_some()) {
        return (true, PublishedValue::Redacted);
    }
    match value {
        Some(value) => (false, PublishedValue::Original(value)),
        None => (false, PublishedValue::Null),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(include => ensures crate::checked_observation::effective_rule(effective, redacted, container, include)))]
pub fn in_effective_hash(effective: bool, redacted: bool, container: bool) -> bool {
    effective && !redacted && !container
}

#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures crate::checked_observation::visibility_rule(protected, label)))]
pub fn registry_visibility(protected: bool) -> &'static str {
    if protected {
        "protected"
    } else {
        "public"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(include => ensures crate::checked_observation::unresolved_rule(protected, deferred, redacted, include)))]
pub fn unresolved_public(protected: bool, deferred: bool, redacted: bool) -> bool {
    !protected && (deferred || redacted)
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures crate::checked_observation::completion_rule(unresolved_count, error_count, complete)))]
pub fn hash_complete(unresolved_count: usize, error_count: usize) -> bool {
    unresolved_count == 0 && error_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(protected => ensures crate::checked_observation::protection_rule(explicit, file_suffix, sensitive_name, protected)))]
pub fn protect_descriptor(explicit: bool, file_suffix: bool, sensitive_name: bool) -> bool {
    explicit || file_suffix || sensitive_name
}

// Rule — Protect explicit secret kinds, the file suffix and each sensitive name spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(protected => ensures crate::checked_observation::descriptor_protection_rule(kind, name@, protected)))]
pub fn descriptor_protected(kind: Kind, name: &[u8]) -> bool {
    let sensitive: [&[u8]; 9] = [
        b"secret",
        b"token",
        b"key",
        b"credential",
        b"password",
        &[112, 97, 115, 115, 119, 100], // passwd
        b"authorization",
        b"private",
        b"certificate",
    ];
    let explicit = matches!(kind, Kind::Protected);
    let file = folded_suffix(name, b"_file");
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= sensitive.len(),
            sensitive@.map(|_i: int, word: &[u8]| word@) =~= crate::checked_observation::sensitive_words(),
            forall |i: int| 0 <= i < index ==>
                crate::checked_observation::folded_contains_rule(name@, (#[trigger] sensitive@[i])@, false),
        decreases sensitive.len() - index
    ))]
    while index < sensitive.len() {
        if folded_contains(name, sensitive[index]) {
            return protect_descriptor(explicit, file, true);
        }
        index += 1;
    }
    protect_descriptor(explicit, file, false)
}

// Rule — Match a lowercase pattern at the given byte offset, folding ASCII capitals in the name.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures crate::checked_observation::folded_match_rule(name@, pattern@, start, matched)))]
pub fn folded_match_at(name: &[u8], pattern: &[u8], start: usize) -> bool {
    if start > name.len() || pattern.len() > name.len() - start {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= name.len(),
            start as int + pattern.len() <= name.len(),
            index <= pattern.len(),
            forall |i: int| 0 <= i < index ==> crate::checked_observation::fold_ascii(name@[start + i]) == #[trigger] pattern@[i],
        decreases pattern.len() - index
    ))]
    while index < pattern.len() {
        let byte = name[start + index];
        let folded = if byte.is_ascii_uppercase() {
            byte + 32
        } else {
            byte
        };
        if folded != pattern[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Admit a folded suffix exactly when its last byte aligns with the end of the name.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures crate::checked_observation::folded_suffix_rule(name@, pattern@, matched)))]
pub fn folded_suffix(name: &[u8], pattern: &[u8]) -> bool {
    if pattern.len() > name.len() {
        return false;
    }
    folded_match_at(name, pattern, name.len() - pattern.len())
}

// Rule — Admit a folded substring if a full match exists at any byte offset.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures crate::checked_observation::folded_contains_rule(name@, pattern@, matched)))]
pub fn folded_contains(name: &[u8], pattern: &[u8]) -> bool {
    if pattern.len() > name.len() {
        return false;
    }
    let last = name.len() - pattern.len();
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= last as int == name.len() - pattern.len(),
            start <= last,
            forall |i: int| 0 <= i < start ==> !crate::checked_observation::match_at(name@, pattern@, i),
        decreases last - start
    ))]
    loop {
        if folded_match_at(name, pattern, start) {
            return true;
        }
        if start == last {
            return false;
        }
        start += 1;
    }
}

/// Call the projector only for a public descriptor, preserving its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires crate::checked_observation::projection_available(protected, projector), ensures crate::checked_observation::projection_result(protected, projector, result)))]
pub fn project_if_public<T, F: FnOnce() -> Option<T>>(protected: bool, projector: F) -> Option<T> {
    if protected {
        None
    } else {
        projector()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OriginFields {
    pub source: Option<&'static str>,
    pub via: Option<&'static str>,
    pub bundle: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures crate::checked_observation::origin_fields_rule(origin, fields)))]
pub fn origin_fields(origin: Option<Origin>) -> OriginFields {
    let (source, via, bundle) = match origin {
        None => (None, None, None),
        Some(Origin::Default) => (Some("default"), None, None),
        Some(Origin::Env) => (Some("env"), None, None),
        Some(Origin::Derived) => (Some("default"), Some("derived"), None),
        Some(Origin::SecretFile) => (Some("env"), Some("secret_file"), None),
        Some(Origin::FeatureBundle(id)) | Some(Origin::StandaloneOverride(id)) => {
            let source = if matches!(origin, Some(Origin::FeatureBundle(_))) {
                "feature_bundle"
            } else {
                "standalone_override"
            };
            let (via, bundle) = match id {
                BundleId::FeatureSwitches => ("feature_switches", "CHRONO_FEATURE_SWITCHES"),
                BundleId::RepositoryRuntimeImages => (
                    "repository_runtime_images",
                    "CHRONO_REPOSITORY_RUNTIME_IMAGES",
                ),
            };
            (Some(source), Some(via), Some(bundle))
        }
    };
    OriginFields {
        source,
        via,
        bundle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures crate::checked_observation::state_fields_rule(state, fields)))]
pub fn state_fields(state: State) -> (&'static str, Option<Reason>) {
    match state {
        State::Effective => ("effective", None),
        State::NotApplicable(reason) => ("not_applicable", Some(reason)),
        State::IgnoredCompat(reason) => ("ignored_compat", Some(reason)),
        State::Deferred(reason) => ("deferred", Some(reason)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires crate::checked_observation::descriptor_observations(registry@, requested, same),
    ensures crate::checked_observation::registered_identity(registry@, requested, same, found),
))]
pub fn contains_descriptor<'a, T>(
    registry: &[&'a T],
    requested: &'a T,
    same: impl Fn((&'a T, &'a T)) -> bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= registry.len(),
            crate::checked_observation::descriptor_observations(registry@, requested, same),
            forall |i: int| 0 <= i < index ==>
                #[trigger] same.ensures(((registry@[i], requested),), false),
        decreases registry.len() - index,
    ))]
    while index < registry.len() {
        let candidate = registry[index];
        if same((candidate, requested)) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(same.ensures(((registry@[index as int], requested),), true));
                assert(exists |i: int| 0 <= i < registry@.len()
                    && #[trigger] same.ensures(((registry@[i], requested),), true));
            }
            return true;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i: int| 0 <= i < registry@.len() implies
            !#[trigger] same.ensures(((registry@[i], requested),), true) by {
            assert(same.ensures(((registry@[i], requested),), false));
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures crate::checked_observation::descriptor_entry_rule(owned, descriptor, refusal),
))]
pub fn descriptor_entry_refusal(owned: bool, descriptor: &Descriptor) -> Option<Code> {
    entry_refusal(
        owned,
        owned && crate::descriptor::validate_descriptor(descriptor),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures crate::checked_observation::descriptor_mark_rule(state, expected, allowed),
))]
pub fn accepts_descriptor_mark(state: State, expected: Option<Reason>) -> bool {
    let deferred_matches = match state {
        State::Deferred(reason) => Some(Some(reason) == expected),
        _ => None,
    };
    mark_allowed(matches!(state, State::Effective), deferred_matches)
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures crate::checked_observation::published_observation_rule(scope, mode, entry, fallback, plan),
))]
pub fn plan_published_observation(
    scope: Scope,
    mode: Mode,
    entry: Option<(bool, Option<Observed>)>,
    fallback: Option<Reason>,
) -> (Observed, Option<Code>) {
    let (state, refusal) = match select_row(scope_applies(scope, mode), entry, fallback) {
        RowSelection::OutsideScope => (State::NotApplicable(Reason::OutsideScope), None),
        RowSelection::UnresolvedRead => (
            State::Deferred(Reason::MissingObservation),
            Some(Code::UnresolvedRead),
        ),
        RowSelection::Observed(observed) => return (observed, None),
        RowSelection::Deferred(reason) => (State::Deferred(reason), None),
        RowSelection::MissingObservation => (
            State::Deferred(Reason::MissingObservation),
            Some(Code::MissingObservation),
        ),
    };
    (
        Observed {
            state,
            origin: None,
            value: None,
        },
        refusal,
    )
}

/// Decide the projected observation and the optional named refusal together.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires crate::checked_observation::public_observation_available(descriptor, projector, registered),
    ensures crate::checked_observation::public_observation_rule(descriptor, origin, projector, registered, &plan),
))]
pub fn plan_public_observation<'a>(
    descriptor: &'a Descriptor,
    origin: Origin,
    projector: impl FnOnce() -> Option<PublicValue>,
    registered: impl FnOnce(&'a Descriptor) -> bool,
) -> (Observed, Option<Code>) {
    let protected = crate::descriptor::is_protected(descriptor);
    let value = project_if_public(protected, projector);
    let refusal = if missing_public_projection(protected, value.is_some()) && registered(descriptor) {
        Some(Code::ProjectionRefused)
    } else {
        None
    };
    (Observed { state: State::Effective, origin: Some(origin), value }, refusal)
}

/// A public bundle receives the same expansion marker as before.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures crate::checked_observation::descriptor_bundle_rule(descriptor, value)))]
pub fn descriptor_bundle_value(descriptor: &Descriptor) -> Option<&'static str> {
    bundle_value(crate::descriptor::is_protected(descriptor))
}
