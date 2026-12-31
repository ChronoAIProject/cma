//! Generic, secret-safe activity records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_spec.rs");
use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{ActivityDetail, ServiceId, SkillId, SubjectId};

pub(crate) mod filters;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_ACTIVITY_LIMIT: u32 = 50;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ACTIVITY_LIMIT: u32 = 200;
pub const ACTIVITY_OUTCOME_UNCONFIRMED: &str = "outcome_unconfirmed";

/// Opaque activity-record identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActivityId(pub String);

impl ActivityId {
    // formal: core — Mint a fresh activity identifier with the activity prefix. | activity::activity_id_text
    pub fn generate() -> Self {
        let mut buffer = uuid::Uuid::encode_buffer();
        let suffix = uuid::Uuid::new_v4().simple().encode_lower(&mut buffer);
        Self(activity_id_text(suffix))
    }
}

/// Attach the activity prefix to the exact simple UUID spelling.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures activity_id_text_result(suffix, text@)))]
pub fn activity_id_text(suffix: &str) -> String {
    let mut text = String::new();
    text.push_str("act_");
    text.push_str(suffix);
    text
}

/// High-level action recorded without carrying a resource-specific command model.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ActivityAction {
    Authenticate,
    Create,
    Read,
    List,
    Update,
    Delete,
    Configure,
    GatewayRecordWrite,
    GatewayRecordRead,
    GatewayRecordDelete,
}

/// Safe identity of the thing an action reached.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", content = "id", rename_all = "snake_case")
)]
pub enum ActivityTarget {
    Subject(SubjectId),
    Service(ServiceId),
    Skill(SkillId),
    Resource(String),
}

/// Whether the request completed and the stable refusal code when it did not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "code", rename_all = "snake_case")]
pub enum ActivityOutcome {
    Succeeded,
    Refused(String),
    Failed(String),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ActivityResult {
    Succeeded,
    Refused,
    Failed,
}

impl ActivityResult {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures result_label(self, r)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ActivityChannel {
    Web,
    Api,
    Cli,
    Sdk,
    Service,
    Unknown,
}

impl ActivityChannel {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures channel_label(self, r)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Api => "api",
            Self::Cli => "cli",
            Self::Sdk => "sdk",
            Self::Service => "service",
            Self::Unknown => "unknown",
        }
    }
}

/// Displayed Activity fields; omission of detail is explicit in the list contract.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActivitySummary {
    pub id: ActivityId,
    pub at: String,
    #[cfg_attr(not(verus_keep_ghost), serde(skip))]
    pub recorded_at: Option<String>,
    pub actor: Option<SubjectId>,
    pub action: ActivityAction,
    pub target: Option<ActivityTarget>,
    pub outcome: ActivityOutcome,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub detail: ActivityDetail,
}

/// Bounded activity-list filter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActivityQuery {
    pub actor: Option<SubjectId>,
    pub action: Option<ActivityAction>,
    pub result: Option<ActivityResult>,
    pub channel: Option<ActivityChannel>,
    pub recorded_from: Option<String>,
    pub recorded_before: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub exclude_successful_reads: bool,
    /// Require one identified actor and request metadata before pagination.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub requests_only: bool,
    pub limit: u32,
    pub cursor: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Default for ActivityQuery {
    // Projection — Default ActivityQuery selects the first 50 records with no filters.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures unfiltered(r)))]
    fn default() -> Self {
        Self {
            actor: None,
            action: None,
            result: None,
            channel: None,
            recorded_from: None,
            recorded_before: None,
            exclude_successful_reads: false,
            requests_only: false,
            limit: DEFAULT_ACTIVITY_LIMIT,
            cursor: None,
        }
    }
}

mod query_validation {
    use super::*;
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures activity_query_validation(query, times, r)))]
    pub fn validate_with_bounds(
        query: &ActivityQuery,
        times: Result<(), filters::TimeError>,
    ) -> Result<(), crate::CoreError> {
        let actor = match &query.actor {
            Some(id) => {
                let text = id.as_str();
                Some(filters::Text {
                    bytes: crate::text::byte_len(text),
                    trimmed: crate::text::trimmed(text),
                    control: crate::text::contains_control(text),
                })
            }
            None => None,
        };
        let cursor = query.cursor.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (&[u8]) => ensures out@ == vstd::utf8::encode_utf8(value@)))]
            |value: &String| value.as_str().as_bytes(),
        );
        match filters::query(query.requests_only, actor, query.limit, cursor, times) {
            Ok(()) => Ok(()),
            Err(error) => Err(crate::CoreError::InvalidRequest(
                time_refusal::query_refusal_text(error).to_owned(),
            )),
        }
    }
}

impl ActivityQuery {
    // formal: core — Verify the query after parsing the dates with the time library. | activity::query_validation::validate_with_bounds
    pub fn validate(&self) -> Result<(), crate::CoreError> {
        query_validation::validate_with_bounds(self, self.time_bounds().map(|_| ()))
    }

    /// The inclusive lower and exclusive upper bounds on millisecond timestamps.
    // formal: core — Return the inclusive start and exclusive end in ceiling milliseconds, translating the time refusal. | activity::filters::bounds
    pub fn recorded_bounds_ms(&self) -> Result<(Option<i64>, Option<i64>), crate::CoreError> {
        self.time_bounds().map_err(time_refusal::time_error)
    }

    // formal: core — Parse each present bound and keep missing bounds distinct from invalid timestamps. | activity::filters::bounds
    pub(crate) fn time_bounds(&self) -> filters::Bounds {
        filters::bounds(
            self.recorded_from
                .as_deref()
                .map_or(filters::Bound::Missing, parse_recorded_bound),
            self.recorded_before
                .as_deref()
                .map_or(filters::Bound::Missing, parse_recorded_bound),
        )
    }
}

// formal: core — Parse RFC 3339 to epoch nanoseconds and retain significant digits after nanosecond precision. | activity::filters::bound
fn parse_recorded_bound(value: &str) -> filters::Bound<'_> {
    let nanos = OffsetDateTime::parse(value, &Rfc3339)
        .ok()
        .map(OffsetDateTime::unix_timestamp_nanos);
    filters::bound(nanos, value.as_bytes())
}

mod time_refusal {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;

    use super::filters::{QueryError, TimeError};

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures super::activity_time_error(error, r)))]
    pub fn time_error(error: TimeError) -> crate::CoreError {
        crate::CoreError::InvalidRequest(activity_time_refusal_text(error).to_owned())
    }

    const _: () = assert!(super::MAX_ACTIVITY_LIMIT == 200);

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures super::activity_query_refusal_message(error, r)))]
    pub fn query_refusal_text(error: QueryError) -> &'static str {
        match error {
            QueryError::Actor => "request history requires one exact actor",
            QueryError::Limit => "activity limit must be between 1 and 200",
            QueryError::Cursor => "activity cursor is invalid",
            QueryError::Time(error) => activity_time_refusal_text(error),
        }
    }

    // Rule — Select the exact public text for each activity time refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures super::activity_time_refusal_message(error, r)))]
    pub fn activity_time_refusal_text(error: TimeError) -> &'static str {
        match error {
            TimeError::Format => "activity time must be RFC 3339",
            TimeError::Order => "activity start must precede its end",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_time_bounds_preserve_fractional_instants() {
        let recorded_at = 0;
        for after_record in [
            "1970-01-01T00:00:00.000001Z",
            "1970-01-01T00:00:00.0000000001Z",
        ] {
            let mut query = ActivityQuery {
                recorded_before: Some(after_record.into()),
                ..Default::default()
            };
            let (_, before) = query.recorded_bounds_ms().unwrap();
            assert!(recorded_at < before.unwrap());

            query.recorded_from = query.recorded_before.take();
            let (from, _) = query.recorded_bounds_ms().unwrap();
            assert!(recorded_at < from.unwrap());
        }
    }

    #[test]
    fn activity_time_bounds_keep_exact_milliseconds_and_ceil_negative_values() {
        let query = ActivityQuery {
            recorded_from: Some("1969-12-31T23:59:59.998999Z".into()),
            recorded_before: Some("1970-01-01T08:00:00.000+08:00".into()),
            ..Default::default()
        };
        assert_eq!(query.recorded_bounds_ms().unwrap(), (Some(-1), Some(0)));
    }

    #[test]
    fn activity_time_bounds_validate_order_before_reducing_precision() {
        for (from, before) in [
            (
                "1970-01-01T00:00:00.000001Z",
                "1970-01-01T08:00:00.000002+08:00",
            ),
            (
                "1970-01-01T00:00:00.0000000001Z",
                "1970-01-01T08:00:00.00000000011+08:00",
            ),
        ] {
            let mut query = ActivityQuery {
                recorded_from: Some(from.into()),
                recorded_before: Some(before.into()),
                ..Default::default()
            };
            assert_eq!(query.recorded_bounds_ms().unwrap(), (Some(1), Some(1)));

            (query.recorded_from, query.recorded_before) =
                (query.recorded_before, query.recorded_from);
            assert!(matches!(
                query.recorded_bounds_ms(),
                Err(crate::CoreError::InvalidRequest(_))
            ));
        }
    }

    #[test]
    fn activity_time_bounds_reject_equal_instants_and_invalid_dates() {
        let mut query = ActivityQuery {
            recorded_from: Some("1970-01-01T00:00:00.00000000010Z".into()),
            recorded_before: Some("1970-01-01T08:00:00.0000000001+08:00".into()),
            ..Default::default()
        };
        assert!(matches!(
            query.recorded_bounds_ms(),
            Err(crate::CoreError::InvalidRequest(_))
        ));
        query.recorded_from = Some("1970-02-30T00:00:00Z".into());
        assert!(matches!(
            query.recorded_bounds_ms(),
            Err(crate::CoreError::InvalidRequest(_))
        ));
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivityAction { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivityAction { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivityTarget { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivityTarget { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivityResult { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivityResult { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivityChannel { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivityChannel { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivitySummary { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivitySummary { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivityQuery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivityQuery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
