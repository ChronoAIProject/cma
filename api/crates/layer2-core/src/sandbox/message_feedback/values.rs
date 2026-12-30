//! Retained owner feedback values shared by the read boundary and its storage.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageVote {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackReason {
    Inaccurate,
    Unanswered,
    UnusableSteps,
    Incomplete,
    Unclear,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackReasonRequest {
    pub expected_version: u64,
    pub request_id: String,
    pub reasons: Vec<FeedbackReason>,
    #[serde(default)]
    pub comment: String,
}
