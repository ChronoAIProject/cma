//! Generic, secret-safe activity records.

use serde::{Deserialize, Serialize};

use crate::{now_rfc3339, ActivityDetail, DetailKey, SubjectId};

pub use cma_types::activity::{
    ActivityAction, ActivityChannel, ActivityId, ActivityOutcome, ActivityQuery, ActivityResult,
    ActivitySummary, ActivityTarget, ACTIVITY_OUTCOME_UNCONFIRMED, DEFAULT_ACTIVITY_LIMIT,
    MAX_ACTIVITY_LIMIT,
};

tokio::task_local! {
    static REQUEST_ID: String;
}

pub async fn with_request_id<F: std::future::Future>(id: String, future: F) -> F::Output {
    REQUEST_ID.scope(id, future).await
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

    // formal: no decision — Replace only the actor with the supplied subject.
    pub fn by(mut self, actor: SubjectId) -> Self {
        self.actor = Some(actor);
        self
    }

    // formal: no decision — Replace only the target with the supplied value.
    pub fn on(mut self, target: ActivityTarget) -> Self {
        self.target = Some(target);
        self
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
