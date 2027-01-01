//! The stored forms of a timeout and of an approval result.
use serde::{ser::SerializeStruct as _, Deserialize, Serialize};

use super::approval::resolution::ApprovalResolution;
use super::state::{TimeoutDisposition, TimeoutEffectState, TurnTimeoutCause};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_forms_spec.rs");

/// The stored forms under the names of their types, so that every refusal keeps its words.
mod stored {
    use serde::Deserialize;

    /// Reads the stored forms of the cause. Its variants stand in the order of `TurnTimeoutCause`.
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum TurnTimeoutCause {
        ServiceDeadline,
        ApprovalBudget,
        ApprovalDenied,
        ApprovalExpired,
        ApprovalDisconnected,
    }

    /// Reads the stored forms of the effect knowledge. Its variants stand in the order of `TimeoutEffectState`.
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum TimeoutEffectState {
        Unknown,
        Dispatched,
        NotSent,
    }

    /// Reads the stored forms of the resolution. Its variants stand in the order of `ApprovalResolution`.
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum ApprovalResolution {
        Approved,
        Denied,
        Expired,
        Disconnected,
    }

    /// Reads the tagged form of a disposition.
    #[derive(Deserialize)]
    #[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
    pub(super) enum TimeoutDisposition {
        Dormant,
        Armed,
        Terminal {
            committed_at_ms: i64,
            effect: super::TimeoutEffectState,
        },
        Superseded,
    }
}

impl Serialize for TurnTimeoutCause {
    // formal: core — Write the tag of the cause with its place in the order. | turn_timeout::stored_forms::cause_form
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (place, tag) = cause_form(*self);
        serializer.serialize_unit_variant("TurnTimeoutCause", place, tag)
    }
}

impl<'de> Deserialize<'de> for TurnTimeoutCause {
    // formal: core — Give the cause at the place that the stored form names. | turn_timeout::stored_forms::stored_cause
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = cause_place(deserializer)?;
        stored_cause(place).ok_or_else(|| serde::de::Error::custom("unknown cause place"))
    }
}

// formal: blocked — Read a stored tag or place and give its place in the order of the private enum. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_timeout_tags_are_unchanged
fn cause_place<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    stored::TurnTimeoutCause::deserialize(deserializer).map(|stored| stored as u32)
}

// Rule — Each cause is stored with its own place and tag.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures cause_form_rule(cause, form)))]
pub const fn cause_form(cause: TurnTimeoutCause) -> (u32, &'static str) {
    match cause {
        TurnTimeoutCause::ServiceDeadline => (0, "service_deadline"),
        TurnTimeoutCause::ApprovalBudget => (1, "approval_budget"),
        TurnTimeoutCause::ApprovalDenied => (2, "approval_denied"),
        TurnTimeoutCause::ApprovalExpired => (3, "approval_expired"),
        TurnTimeoutCause::ApprovalDisconnected => (4, "approval_disconnected"),
    }
}

// Rule — Each stored place gives back its own cause, and no other place gives one.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures stored_cause_rule(place, cause)))]
pub const fn stored_cause(place: u32) -> Option<TurnTimeoutCause> {
    match place {
        0 => Some(TurnTimeoutCause::ServiceDeadline),
        1 => Some(TurnTimeoutCause::ApprovalBudget),
        2 => Some(TurnTimeoutCause::ApprovalDenied),
        3 => Some(TurnTimeoutCause::ApprovalExpired),
        4 => Some(TurnTimeoutCause::ApprovalDisconnected),
        _ => None,
    }
}

impl Serialize for TimeoutEffectState {
    // formal: core — Write the tag of the effect knowledge with its place in the order. | turn_timeout::stored_forms::effect_form
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (place, tag) = effect_form(*self);
        serializer.serialize_unit_variant("TimeoutEffectState", place, tag)
    }
}

impl<'de> Deserialize<'de> for TimeoutEffectState {
    // formal: core — Give the effect knowledge at the place that the stored form names. | turn_timeout::stored_forms::stored_effect
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = effect_place(deserializer)?;
        stored_effect(place)
            .ok_or_else(|| serde::de::Error::custom("unknown effect knowledge place"))
    }
}

// formal: blocked — Read a stored tag or place and give its place in the order of the private enum. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_timeout_tags_are_unchanged
fn effect_place<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    stored::TimeoutEffectState::deserialize(deserializer).map(|stored| stored as u32)
}

// Rule — Each effect knowledge is stored with its own place and tag.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures effect_form_rule(effect, form)))]
pub const fn effect_form(effect: TimeoutEffectState) -> (u32, &'static str) {
    match effect {
        TimeoutEffectState::Unknown => (0, "unknown"),
        TimeoutEffectState::Dispatched => (1, "dispatched"),
        TimeoutEffectState::NotSent => (2, "not_sent"),
    }
}

// Rule — Each stored place gives back its own effect knowledge, and no other place gives one.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures stored_effect_rule(place, effect)))]
pub const fn stored_effect(place: u32) -> Option<TimeoutEffectState> {
    match place {
        0 => Some(TimeoutEffectState::Unknown),
        1 => Some(TimeoutEffectState::Dispatched),
        2 => Some(TimeoutEffectState::NotSent),
        _ => None,
    }
}

impl Serialize for ApprovalResolution {
    // formal: core — Write the tag of the resolution with its place in the order. | turn_timeout::stored_forms::resolution_form
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (place, tag) = resolution_form(*self);
        serializer.serialize_unit_variant("ApprovalResolution", place, tag)
    }
}

impl<'de> Deserialize<'de> for ApprovalResolution {
    // formal: core — Give the resolution at the place that the stored form names. | turn_timeout::stored_forms::stored_resolution
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = resolution_place(deserializer)?;
        stored_resolution(place).ok_or_else(|| serde::de::Error::custom("unknown resolution place"))
    }
}

// formal: blocked — Read a stored tag or place and give its place in the order of the private enum. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_timeout_tags_are_unchanged
fn resolution_place<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    stored::ApprovalResolution::deserialize(deserializer).map(|stored| stored as u32)
}

// Rule — Each resolution is stored with its own place and tag.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures resolution_form_rule(resolution, form)))]
pub const fn resolution_form(resolution: ApprovalResolution) -> (u32, &'static str) {
    match resolution {
        ApprovalResolution::Approved => (0, "approved"),
        ApprovalResolution::Denied => (1, "denied"),
        ApprovalResolution::Expired => (2, "expired"),
        ApprovalResolution::Disconnected => (3, "disconnected"),
    }
}

// Rule — Each stored place gives back its own resolution, and no other place gives one.
#[cfg_attr(verus_keep_ghost, verus_spec(resolution => ensures stored_resolution_rule(place, resolution)))]
pub const fn stored_resolution(place: u32) -> Option<ApprovalResolution> {
    match place {
        0 => Some(ApprovalResolution::Approved),
        1 => Some(ApprovalResolution::Denied),
        2 => Some(ApprovalResolution::Expired),
        3 => Some(ApprovalResolution::Disconnected),
        _ => None,
    }
}

impl Serialize for TimeoutDisposition {
    // formal: core — Write the tag of the disposition, and for a terminal one its time and its effect. | turn_timeout::stored_forms::disposition_form
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (tag, terminal) = disposition_form(*self);
        let fields = if terminal.is_some() { 3 } else { 1 };
        let mut record = serializer.serialize_struct("TimeoutDisposition", fields)?;
        record.serialize_field("state", tag)?;
        if let Some((committed_at_ms, effect)) = terminal {
            record.serialize_field("committed_at_ms", &committed_at_ms)?;
            record.serialize_field("effect", &effect)?;
        }
        record.end()
    }
}

impl<'de> Deserialize<'de> for TimeoutDisposition {
    // formal: core — Give the disposition at the place that the stored form names, with its time and effect. | turn_timeout::stored_forms::stored_disposition
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (place, terminal) = disposition_place(deserializer)?;
        stored_disposition(place, terminal)
            .ok_or_else(|| serde::de::Error::custom("unknown disposition place"))
    }
}

// formal: blocked — Read the tagged form and give the place of its variant, and the time and effect of a terminal one. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_timeout_tags_are_unchanged
fn disposition_place<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<(u32, Option<(i64, TimeoutEffectState)>), D::Error> {
    stored::TimeoutDisposition::deserialize(deserializer).map(|stored| match stored {
        stored::TimeoutDisposition::Dormant => (0, None),
        stored::TimeoutDisposition::Armed => (1, None),
        stored::TimeoutDisposition::Terminal {
            committed_at_ms,
            effect,
        } => (2, Some((committed_at_ms, effect))),
        stored::TimeoutDisposition::Superseded => (3, None),
    })
}

// Rule — Each disposition is stored with its own tag. Only a terminal one also stores its time and its effect.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures disposition_form_rule(disposition, form)))]
pub const fn disposition_form(
    disposition: TimeoutDisposition,
) -> (&'static str, Option<(i64, TimeoutEffectState)>) {
    match disposition {
        TimeoutDisposition::Dormant => ("dormant", None),
        TimeoutDisposition::Armed => ("armed", None),
        TimeoutDisposition::Terminal {
            committed_at_ms,
            effect,
        } => ("terminal", Some((committed_at_ms, effect))),
        TimeoutDisposition::Superseded => ("superseded", None),
    }
}

// Rule — Each stored place gives back its own disposition. A terminal one needs its time and its effect.
#[cfg_attr(verus_keep_ghost, verus_spec(disposition => ensures stored_disposition_rule(place, terminal, disposition)))]
pub const fn stored_disposition(
    place: u32,
    terminal: Option<(i64, TimeoutEffectState)>,
) -> Option<TimeoutDisposition> {
    match (place, terminal) {
        (0, _) => Some(TimeoutDisposition::Dormant),
        (1, _) => Some(TimeoutDisposition::Armed),
        (2, Some((committed_at_ms, effect))) => Some(TimeoutDisposition::Terminal {
            committed_at_ms,
            effect,
        }),
        (3, _) => Some(TimeoutDisposition::Superseded),
        _ => None,
    }
}
