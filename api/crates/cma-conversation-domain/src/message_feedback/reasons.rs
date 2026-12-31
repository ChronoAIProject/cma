//! Owner votes, reasons and comments on one durable message.

use serde::{Deserialize, Serialize};

use crate::bounded_scalar_count;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reasons_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum MessageVote {
    Up,
    Down,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum FeedbackReason {
    Inaccurate,
    Unanswered,
    UnusableSteps,
    Incomplete,
    Unclear,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct FeedbackReasonRequest {
    pub expected_version: u64,
    pub request_id: String,
    pub reasons: Vec<FeedbackReason>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub comment: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct FeedbackDetails {
    pub vote: Option<MessageVote>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub version: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub reasons: Vec<FeedbackReason>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub comment: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub updated_at: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub last_request: Option<FeedbackReasonRequest>,
}

/// The stored version cannot advance and stay an exact JSON integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("feedback version exhausted")]
pub struct FeedbackVersionExhausted;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FeedbackReasonRefusal {
    #[error("feedback changed; read the current vote before saving reasons")]
    Conflict,
    #[error("feedback reasons are invalid")]
    Invalid,
    #[error(transparent)]
    Exhausted(#[from] FeedbackVersionExhausted),
}

impl FeedbackDetails {
    /// Keep an unchanged vote. A new vote starts without reasons, comment or request.
    // formal: core — Store the decided version with the new vote. | message_feedback::reasons::feedback_next_version
    pub fn with_vote(
        &self,
        vote: Option<MessageVote>,
        updated_at: String,
    ) -> Result<Self, FeedbackVersionExhausted> {
        if self.vote == vote {
            return Ok(self.clone());
        }
        let version = feedback_next_version(self.version).ok_or(FeedbackVersionExhausted)?;
        Ok(Self {
            vote,
            version,
            reasons: Vec::new(),
            comment: String::new(),
            updated_at: Some(updated_at),
            last_request: None,
        })
    }

    /// Save reasons on the current down vote, or return the state an exact retry already saved.
    // formal: core — Check the request, then store what the decided step allows. | message_feedback::reasons::feedback_reason_step
    pub fn with_reasons(
        &self,
        request: &FeedbackReasonRequest,
        updated_at: String,
    ) -> Result<Self, FeedbackReasonRefusal> {
        if !feedback_comment_fits(&request.comment)
            || !feedback_request_id_valid(&request.request_id)
            || !feedback_reasons_distinct(&request.reasons)
        {
            return Err(FeedbackReasonRefusal::Invalid);
        }
        let previous = self.last_request.as_ref();
        let step = feedback_reason_step(
            self.vote,
            self.version,
            request.expected_version,
            previous == Some(request),
            previous.is_some_and(|previous| previous.request_id == request.request_id),
        );
        match step {
            FeedbackReasonStep::Replay => Ok(self.clone()),
            FeedbackReasonStep::Conflict => Err(FeedbackReasonRefusal::Conflict),
            FeedbackReasonStep::Exhausted => Err(FeedbackVersionExhausted.into()),
            FeedbackReasonStep::Save(version) => Ok(Self {
                vote: self.vote,
                version,
                reasons: request.reasons.clone(),
                comment: request.comment.clone(),
                updated_at: Some(updated_at),
                last_request: Some(request.clone()),
            }),
        }
    }
}

// Rule — A comment holds at most 500 Unicode scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures feedback_comment_rule(comment, fits)))]
pub fn feedback_comment_fits(comment: &str) -> bool {
    bounded_scalar_count(comment, 501) <= 500
}

// Rule — A request identity has 1 to 128 bytes, each an ASCII letter, digit, hyphen, underscore, period or colon.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures feedback_request_id_rule(value, valid)))]
pub fn feedback_request_id_valid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(),
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> feedback_id_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':')
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Name each reason at most once.
#[cfg_attr(verus_keep_ghost, verus_spec(distinct => ensures feedback_reasons_rule(reasons@, distinct)))]
pub fn feedback_reasons_distinct(reasons: &[FeedbackReason]) -> bool {
    if reasons.len() > 6 {
        return false;
    }
    let mut later = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            reasons.len() <= 6,
            later <= reasons.len(),
            forall |i: int, j: int| 0 <= i < j < later ==> #[trigger] reasons@[i] != #[trigger] reasons@[j],
        decreases reasons.len() - later,
    ))]
    while later < reasons.len() {
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                later < reasons.len(),
                earlier <= later,
                forall |i: int| 0 <= i < earlier ==> #[trigger] reasons@[i] != reasons@[later as int],
            decreases later - earlier,
        ))]
        while earlier < later {
            if same_feedback_reason(reasons[earlier], reasons[later]) {
                return false;
            }
            earlier += 1;
        }
        later += 1;
    }
    true
}

// Rule — Two reasons are the same only when they are the same variant.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_feedback_reason_rule(left, right, same)))]
pub fn same_feedback_reason(left: FeedbackReason, right: FeedbackReason) -> bool {
    matches!(
        (left, right),
        (FeedbackReason::Inaccurate, FeedbackReason::Inaccurate)
            | (FeedbackReason::Unanswered, FeedbackReason::Unanswered)
            | (FeedbackReason::UnusableSteps, FeedbackReason::UnusableSteps)
            | (FeedbackReason::Incomplete, FeedbackReason::Incomplete)
            | (FeedbackReason::Unclear, FeedbackReason::Unclear)
            | (FeedbackReason::Other, FeedbackReason::Other)
    )
}

// Rule — Advance a version by one while it stays an exact JSON integer.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures feedback_next_version_rule(version, next)))]
pub fn feedback_next_version(version: u64) -> Option<u64> {
    if version < 9_007_199_254_740_991 {
        Some(version + 1)
    } else {
        None
    }
}

/// What a valid reason request may do to the stored feedback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackReasonStep {
    Replay,
    Conflict,
    Exhausted,
    Save(u64),
}

// Rule — Only a down vote takes reasons. Replay the exact request that produced this version. Otherwise save once, against the current version and under a new request identity.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures feedback_reason_step_rule(vote, version, expected, same_request, same_request_id, step)))]
pub fn feedback_reason_step(
    vote: Option<MessageVote>,
    version: u64,
    expected: u64,
    same_request: bool,
    same_request_id: bool,
) -> FeedbackReasonStep {
    if !matches!(vote, Some(MessageVote::Down)) {
        return FeedbackReasonStep::Conflict;
    }
    if same_request && expected < version && version - expected == 1 {
        return FeedbackReasonStep::Replay;
    }
    if version != expected || same_request_id {
        return FeedbackReasonStep::Conflict;
    }
    match feedback_next_version(version) {
        Some(next) => FeedbackReasonStep::Save(next),
        None => FeedbackReasonStep::Exhausted,
    }
}
