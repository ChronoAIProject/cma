//! Retained owner feedback values shared by the read boundary and its storage.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("feedback_spec.rs");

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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

// ECMA-262 §21.1.2.6 defines Number.MAX_SAFE_INTEGER as 2^53 - 1.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_FEEDBACK_VERSION: u64 = 9_007_199_254_740_991;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackVotePlan {
    Keep,
    Replace { version: u64 },
    VersionExhausted,
}

// Rule — An unchanged vote preserves feedback without reading the clock; a changed vote needs the next safe version.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures vote_change_rule(current, requested, version, plan)))]
pub fn plan_feedback_vote(
    current: Option<MessageVote>,
    requested: Option<MessageVote>,
    version: u64,
) -> FeedbackVotePlan {
    if matches!(
        (current, requested),
        (None, None)
            | (Some(MessageVote::Up), Some(MessageVote::Up))
            | (Some(MessageVote::Down), Some(MessageVote::Down))
    ) {
        return FeedbackVotePlan::Keep;
    }
    match next_feedback_version(version) {
        Some(version) => FeedbackVotePlan::Replace { version },
        None => FeedbackVotePlan::VersionExhausted,
    }
}

// Rule — A replacement takes the first version above the current one within the exact public integer range.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures feedback_version_rule(version, next)))]
pub fn next_feedback_version(version: u64) -> Option<u64> {
    if version < MAX_FEEDBACK_VERSION {
        Some(version + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackReasonPlan {
    Invalid,
    Conflict,
    Replay,
    Replace { version: u64 },
    VersionExhausted,
}

// Rule — Qualify the request before checking the vote, replay only an exact committed request, and reserve a safe successor for new reasons.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures feedback_reason_plan_rule(vote, version, previous, request, plan),
))]
pub fn plan_feedback_reasons(
    vote: Option<MessageVote>,
    version: u64,
    previous: Option<&FeedbackReasonRequest>,
    request: &FeedbackReasonRequest,
) -> FeedbackReasonPlan {
    if !valid_feedback_request(request) {
        return FeedbackReasonPlan::Invalid;
    }
    if !matches!(vote, Some(MessageVote::Down)) {
        return FeedbackReasonPlan::Conflict;
    }
    if let Some(previous) = previous {
        if previous.request_id.as_str() == request.request_id.as_str() {
            if request.expected_version.checked_add(1) == Some(version)
                && previous.expected_version == request.expected_version
                && previous.comment.as_str() == request.comment.as_str()
                && same_feedback_reasons(&previous.reasons, &request.reasons)
            {
                return FeedbackReasonPlan::Replay;
            }
            return FeedbackReasonPlan::Conflict;
        }
    }
    if version != request.expected_version {
        return FeedbackReasonPlan::Conflict;
    }
    match next_feedback_version(version) {
        Some(version) => FeedbackReasonPlan::Replace { version },
        None => FeedbackReasonPlan::VersionExhausted,
    }
}

// Rule — The comment fits the scalar limit, the request key is 1–128 ASCII identifier bytes, and at most six distinct reason tags are supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures feedback_request_rule(request, valid)))]
pub fn valid_feedback_request(request: &FeedbackReasonRequest) -> bool {
    let comment = request.comment.as_str();
    let request_id = request.request_id.as_str().as_bytes();
    if comment.chars().count() > 500
        || request_id.is_empty()
        || request_id.len() > 128
        || request.reasons.len() > 6
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            comment@.len() <= 500,
            1 <= request_id@.len() <= 128,
            request_id@ == vstd::utf8::encode_utf8(request.request_id@),
            request.reasons@.len() <= 6,
            forall |i: int| 0 <= i < index ==> feedback_key_byte(#[trigger] request_id@[i]),
    ))]
    for index in 0..request_id.len() {
        let byte = request_id[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':')) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(request_id@[index as int] == byte);
                assert(!feedback_key_byte(request_id@[index as int]));
                assert(exists |i: int| 0 <= i < request_id@.len()
                    && !feedback_key_byte(#[trigger] request_id@[i]));
            }
            return false;
        }
    }
    let reasons = request.reasons.as_slice();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            comment@.len() <= 500,
            1 <= request_id@.len() <= 128,
            request_id@ == vstd::utf8::encode_utf8(request.request_id@),
            reasons@ == request.reasons@,
            reasons@.len() <= 6,
            forall |i: int| 0 <= i < request_id@.len() ==> feedback_key_byte(#[trigger] request_id@[i]),
            forall |i: int, j: int| #![trigger reasons@[i], reasons@[j]]
                0 <= i < j < right ==> reasons@[i] != reasons@[j],
    ))]
    for right in 0..reasons.len() {
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                right < reasons@.len(),
                reasons@ == request.reasons@,
                forall |i: int| 0 <= i < left ==> (#[trigger] reasons@[i]) != reasons@[right as int],
        ))]
        for left in 0..right {
            if reasons[left] as u8 == reasons[right] as u8 {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(reasons@[left as int] == reasons@[right as int]);
                    assert(!reasons@.no_duplicates());
                }
                return false;
            }
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i: int, j: int| 0 <= i < reasons@.len() && 0 <= j < reasons@.len() && i != j
            implies reasons@[i] != reasons@[j] by {
            if i < j {
                assert(reasons@[i] != reasons@[j]);
            } else {
                assert(reasons@[j] != reasons@[i]);
            }
        }
    }
    true
}

// Rule — Replay keeps every requested reason in its original order.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures feedback_reason_order_rule(left, right, same)))]
pub fn same_feedback_reasons(left: &[FeedbackReason], right: &[FeedbackReason]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant left@.len() == right@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] left@[i]) == right@[i],
    ))]
    for index in 0..left.len() {
        if left[index] as u8 != right[index] as u8 {
            return false;
        }
    }
    true
}

impl MessageVote {
    // Rule — An up vote is reported as up, a down vote as not up.
    #[cfg_attr(verus_keep_ghost, verus_spec(up => ensures vote_direction_rule(self, up)))]
    pub fn is_up(self) -> bool {
        matches!(self, Self::Up)
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for MessageVote { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for MessageVote { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for FeedbackReason { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for FeedbackReason { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for FeedbackReasonRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for FeedbackReasonRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
