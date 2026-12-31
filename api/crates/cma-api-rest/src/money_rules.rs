//! Local financial admission and platform settings replacement rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("money_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SpendAdmissionError<E> {
    Authority(E),
    Unavailable,
    InvalidBody,
}

/// Authorization wins over service availability, which wins over body decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_admission_rule(authority, service, body, result)))]
pub fn spend_admission<S, B, E, D>(
    authority: Result<(), E>,
    service: Option<S>,
    body: Result<B, D>,
) -> Result<(S, B), SpendAdmissionError<E>> {
    if let Err(error) = authority {
        return Err(SpendAdmissionError::Authority(error));
    }
    let Some(service) = service else {
        return Err(SpendAdmissionError::Unavailable);
    };
    match body {
        Ok(body) => Ok((service, body)),
        Err(_) => Err(SpendAdmissionError::InvalidBody),
    }
}

// ECMAScript 2026, Number.MAX_SAFE_INTEGER: https://tc39.es/ecma262/#sec-number.max_safe_integer
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAXIMUM_OBSERVATION_UNITS: u64 = 9_007_199_254_740_991;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationError {
    Unavailable,
    Invalid,
}

/// A missing server time is unavailable. A parsed observation must be no later
/// than server time and its units must fit the exact JSON integer limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_observation_rule(observed, now, units, result)))]
pub fn cloud_observation(
    observed: u64,
    now: Option<u64>,
    units: u64,
) -> Result<(u64, u64), ObservationError> {
    let Some(now) = now else {
        return Err(ObservationError::Unavailable);
    };
    if units > MAXIMUM_OBSERVATION_UNITS || observed > now {
        return Err(ObservationError::Invalid);
    }
    Ok((observed, units))
}

/// The ledger uses zero as the absence of an evaluation timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evaluated_time_rule(seconds, result)))]
pub fn evaluated_time(seconds: u64) -> Option<u64> {
    if seconds > 0 {
        Some(seconds)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConcurrencyReplacement {
    RetainAll,
    RetainAgentOpen,
    UseSubmitted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplacementPlan {
    Configure,
    Edit {
        retain_budget: bool,
        concurrency: ConcurrencyReplacement,
    },
}

/// The whole settings replacement must retain anything omitted by older readers.
/// Concurrency has three distinct observations: no section, no Agent-open field,
/// or a supplied field (explicit null is supplied).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_replacement_rule(concurrency, budget, result)))]
pub fn settings_replacement(
    concurrency: Option<Option<Option<u16>>>,
    budget: bool,
) -> ReplacementPlan {
    let concurrency = match concurrency {
        None => ConcurrencyReplacement::RetainAll,
        Some(None) => ConcurrencyReplacement::RetainAgentOpen,
        Some(Some(_)) => {
            if budget {
                return ReplacementPlan::Configure;
            }
            ConcurrencyReplacement::UseSubmitted
        }
    };
    ReplacementPlan::Edit {
        retain_budget: !budget,
        concurrency,
    }
}

/// A present Agent-open value, including null, replaces the current value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_open_patch_rule(submitted, current, result)))]
pub fn agent_open_patch(submitted: Option<Option<u16>>, current: Option<u16>) -> Option<u16> {
    match submitted {
        Some(value) => value,
        None => current,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Default)]
pub enum PatchField<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

/// A deserialized field was supplied; decoded null and value stay distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_patch_field_rule(value, result)))]
pub fn decoded_patch_field<T>(value: Option<T>) -> PatchField<T> {
    match value {
        Some(value) => PatchField::Value(value),
        None => PatchField::Null,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchPresence {
    Missing,
    Null,
    Value,
}

/// Keep the tag of the exact supplied field for validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures patch_presence_rule(field, result)))]
pub fn patch_presence<T>(field: &PatchField<T>) -> PatchPresence {
    match field {
        PatchField::Missing => PatchPresence::Missing,
        PatchField::Null => PatchPresence::Null,
        PatchField::Value(_) => PatchPresence::Value,
    }
}

/// A validated supplied value is the only operation that changes a field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures patch_value_rule(field, result)))]
pub fn patch_value<T>(field: PatchField<T>) -> Option<T> {
    match field {
        PatchField::Value(value) => Some(value),
        PatchField::Missing | PatchField::Null => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SettingsPatchPresence {
    pub concurrency: PatchPresence,
    pub model_budget: PatchPresence,
    pub usage_reporting: PatchPresence,
    pub defaults: PatchPresence,
    pub inactivity: PatchPresence,
    pub retention: PatchPresence,
    pub limits: PatchPresence,
    pub triggers: PatchPresence,
    pub marketplace: PatchPresence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PatchRefusal {
    Null(&'static str),
    Empty,
}

/// Validate the named patch sections in their documented refusal order before
/// applying a replacement. At least one non-null section is required.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_patch_rule(fields, result)))]
pub fn settings_patch(fields: SettingsPatchPresence) -> Result<(), PatchRefusal> {
    if matches!(fields.concurrency, PatchPresence::Null) {
        return Err(PatchRefusal::Null("concurrency"));
    }
    let sections = [
        (fields.model_budget, "model_budget"),
        (fields.usage_reporting, "usage_reporting"),
        (fields.defaults, "defaults"),
        (fields.inactivity, "inactivity"),
        (fields.retention, "retention"),
        (fields.limits, "limits"),
        (fields.triggers, "triggers"),
        (fields.marketplace, "marketplace"),
    ];
    let mut index = 0;
    let mut changed = matches!(fields.concurrency, PatchPresence::Value);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sections.len(), sections@ == patch_sections(fields),
            !(fields.concurrency is Null),
            forall|i: int| 0 <= i < index ==> !(#[trigger] sections@[i].0 is Null),
            changed <==> (fields.concurrency is Value || exists|i: int| 0 <= i < index && #[trigger] sections@[i].0 is Value),
        decreases sections.len() - index
    ))]
    while index < sections.len() {
        let (presence, name) = sections[index];
        match presence {
            PatchPresence::Null => return Err(PatchRefusal::Null(name)),
            PatchPresence::Value => changed = true,
            PatchPresence::Missing => (),
        }
        index += 1;
    }
    if changed {
        Ok(())
    } else {
        Err(PatchRefusal::Empty)
    }
}
