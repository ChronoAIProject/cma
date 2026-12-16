//! Generic, secret-safe activity records.

use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{now_rfc3339, ActivityDetail, DetailKey, ServiceId, SkillId, SubjectId};

pub const DEFAULT_ACTIVITY_LIMIT: u32 = 50;
pub const MAX_ACTIVITY_LIMIT: u32 = 200;
pub const ACTIVITY_OUTCOME_UNCONFIRMED: &str = "outcome_unconfirmed";

tokio::task_local! {
    static REQUEST_ID: String;
}

pub async fn with_request_id<F: std::future::Future>(id: String, future: F) -> F::Output {
    REQUEST_ID.scope(id, future).await
}

/// Opaque activity-record identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActivityId(pub String);

impl ActivityId {
    pub fn generate() -> Self {
        Self(format!("act_{}", uuid::Uuid::new_v4().simple()))
    }
}

/// High-level action recorded without carrying a resource-specific command model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityResult {
    Succeeded,
    Refused,
    Failed,
}

impl ActivityResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityChannel {
    Web,
    Api,
    Cli,
    Sdk,
    Service,
    Unknown,
}

impl ActivityChannel {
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

/// One bounded activity record. Request bodies and credentials never appear here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityRecord {
    pub id: ActivityId,
    pub at: String,
    /// Record time supplied by the list adapter. The persisted envelope owns it.
    #[serde(skip)]
    pub recorded_at: Option<String>,
    pub actor: Option<SubjectId>,
    pub action: ActivityAction,
    pub target: Option<ActivityTarget>,
    pub outcome: ActivityOutcome,
    pub detail: ActivityDetail,
}

impl ActivityRecord {
    pub fn new(action: ActivityAction, outcome: ActivityOutcome) -> Self {
        let mut detail = ActivityDetail::new();
        if let Ok(id) = REQUEST_ID.try_with(Clone::clone) {
            detail.record(DetailKey::RequestId, id);
        }
        Self {
            id: ActivityId::generate(),
            at: now_rfc3339(),
            recorded_at: None,
            actor: None,
            action,
            target: None,
            outcome,
            detail,
        }
    }

    pub fn by(mut self, actor: SubjectId) -> Self {
        self.actor = Some(actor);
        self
    }

    pub fn on(mut self, target: ActivityTarget) -> Self {
        self.target = Some(target);
        self
    }
}

/// Displayed Activity fields; omission of detail is explicit in the list contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivitySummary {
    pub id: ActivityId,
    pub at: String,
    #[serde(skip)]
    pub recorded_at: Option<String>,
    pub actor: Option<SubjectId>,
    pub action: ActivityAction,
    pub target: Option<ActivityTarget>,
    pub outcome: ActivityOutcome,
    #[serde(default)]
    pub detail: ActivityDetail,
}

impl From<ActivityRecord> for ActivitySummary {
    fn from(record: ActivityRecord) -> Self {
        Self {
            id: record.id,
            at: record.at,
            recorded_at: record.recorded_at,
            actor: record.actor,
            action: record.action,
            target: record.target,
            outcome: record.outcome,
            detail: record.detail.request_summary(),
        }
    }
}

/// Bounded activity-list filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityQuery {
    pub actor: Option<SubjectId>,
    pub action: Option<ActivityAction>,
    pub result: Option<ActivityResult>,
    pub channel: Option<ActivityChannel>,
    pub recorded_from: Option<String>,
    pub recorded_before: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_successful_reads: bool,
    /// Require one identified actor and request metadata before pagination.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requests_only: bool,
    pub limit: u32,
    pub cursor: Option<String>,
}

impl Default for ActivityQuery {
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

impl ActivityQuery {
    pub fn validate(&self) -> Result<(), crate::CoreError> {
        if self.requests_only
            && self.actor.as_ref().is_none_or(|subject| {
                let actor = subject.as_str();
                actor.is_empty()
                    || actor.len() > 256
                    || actor.trim() != actor
                    || actor.chars().any(char::is_control)
            })
        {
            return Err(crate::CoreError::InvalidRequest(
                "request history requires one exact actor".into(),
            ));
        }
        if !(1..=MAX_ACTIVITY_LIMIT).contains(&self.limit) {
            return Err(crate::CoreError::InvalidRequest(format!(
                "activity limit must be between 1 and {MAX_ACTIVITY_LIMIT}"
            )));
        }
        if let Some(cursor) = &self.cursor {
            let valid = cursor.len() <= 256
                && cursor
                    .split_once(':')
                    .is_some_and(|(at, id)| at.parse::<i64>().is_ok() && !id.is_empty());
            if !valid {
                return Err(crate::CoreError::InvalidRequest(
                    "activity cursor is invalid".into(),
                ));
            }
        }
        self.recorded_bounds_ms()?;
        Ok(())
    }

    /// The inclusive lower and exclusive upper bounds on millisecond timestamps.
    pub fn recorded_bounds_ms(&self) -> Result<(Option<i64>, Option<i64>), crate::CoreError> {
        let from = self
            .recorded_from
            .as_deref()
            .map(parse_recorded_bound)
            .transpose()?;
        let before = self
            .recorded_before
            .as_deref()
            .map(parse_recorded_bound)
            .transpose()?;
        if from
            .zip(before)
            .is_some_and(|(from, before)| from >= before)
        {
            return Err(crate::CoreError::InvalidRequest(
                "activity start must precede its end".into(),
            ));
        }
        // For a stored millisecond t, both t >= from and t < before
        // preserve their meaning when the respective bound is rounded up.
        let to_millis = |(nanos, subnanosecond): (i128, &str)| {
            i64::try_from(recorded_millis_at_or_after(
                nanos + i128::from(!subnanosecond.is_empty()),
            ))
            .map_err(|_| crate::CoreError::InvalidRequest("activity time must be RFC 3339".into()))
        };
        Ok((
            from.map(to_millis).transpose()?,
            before.map(to_millis).transpose()?,
        ))
    }
}

fn parse_recorded_bound(value: &str) -> Result<(i128, &str), crate::CoreError> {
    let instant = OffsetDateTime::parse(value, &Rfc3339)
        .map_err(|_| crate::CoreError::InvalidRequest("activity time must be RFC 3339".into()))?;
    // The parser accepts extra fractional digits but truncates to nanoseconds.
    // Keep the significant tail so comparisons can distinguish those instants.
    let fraction = value
        .split_once('.')
        .and_then(|(_, fraction)| fraction.split(['Z', 'z', '+', '-']).next())
        .unwrap_or_default();
    let subnanosecond = fraction.get(9..).unwrap_or_default().trim_end_matches('0');
    Ok((instant.unix_timestamp_nanos(), subnanosecond))
}

pub(crate) fn recorded_millis_at_or_after(nanos: i128) -> i128 {
    const NANOS_PER_MILLISECOND: i128 = 1_000_000;
    nanos.div_euclid(NANOS_PER_MILLISECOND)
        + i128::from(nanos.rem_euclid(NANOS_PER_MILLISECOND) != 0)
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

    #[test]
    fn a_record_carries_only_explicit_safe_detail() {
        let record = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
            .by(SubjectId::new("subject-a"))
            .on(ActivityTarget::Resource("resource-a".into()));
        let encoded = serde_json::to_string(&record).unwrap();
        assert!(encoded.contains("resource-a"));
        assert!(!encoded.contains("credential"));
    }
}
