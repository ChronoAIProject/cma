//! When a retained title request may be sent, confirmed or answered.

use crate::agent_title_state::mutation::rules::{Effect, Source};
use crate::agent_titles::rules::TitleFailure;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — With custody, an Agent without a retained effect is shown as ready. Every other state is shown as stored.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures title_shown_ready_rule(effect, custody, ready)))]
pub fn title_shown_ready(effect: Effect<'_>, custody: bool) -> bool {
    custody && matches!(effect, Effect::Legacy)
}

/// What an Agent row retains about one title request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedRequest {
    /// No custody, or an old attempt without evidence.
    Unknown,
    Ready,
    Retained {
        same: bool,
        answered: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleBegin {
    Write,
    Confirm,
    Refuse,
}

// Rule — Only a ready Agent retains a new request. The same request without an answer is confirmed and not written again. Anything else refuses the send.
#[cfg_attr(verus_keep_ghost, verus_spec(begin => ensures title_begin_rule(request, begin)))]
pub fn title_begin(request: RetainedRequest) -> TitleBegin {
    match request {
        RetainedRequest::Ready => TitleBegin::Write,
        RetainedRequest::Retained {
            same: true,
            answered: false,
        } => TitleBegin::Confirm,
        RetainedRequest::Unknown | RetainedRequest::Retained { .. } => TitleBegin::Refuse,
    }
}

// Rule — A request may be sent while the row retains exactly this request without an answer and it belongs to the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures title_request_open_rule(request, own_claim, open)))]
pub fn title_request_open(request: RetainedRequest, own_claim: bool) -> bool {
    own_claim
        && matches!(
            request,
            RetainedRequest::Retained {
                same: true,
                answered: false,
            }
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleAccept {
    Write,
    Settled(bool),
}

// Rule — The first answer to the retained request is written. A repeated answer is accepted only when it is the stored one. An answer to another request is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(accept => ensures title_accept_rule(request, same_answer, accept)))]
pub fn title_accept(request: RetainedRequest, same_answer: bool) -> TitleAccept {
    match request {
        RetainedRequest::Retained {
            same: true,
            answered: false,
        } => TitleAccept::Write,
        RetainedRequest::Retained {
            same: true,
            answered: true,
        } => TitleAccept::Settled(same_answer),
        RetainedRequest::Unknown
        | RetainedRequest::Ready
        | RetainedRequest::Retained { same: false, .. } => TitleAccept::Settled(false),
    }
}

/// The Agent row that a claim names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimedAgent {
    pub same_agent: bool,
    pub deleted: bool,
    pub stored: Option<Source>,
    /// Whether the stored lease is exactly the claim.
    pub leased: bool,
}

// Rule — A claim is live while its own Agent is not deleted, has no title beyond the fallback and stores exactly this lease.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures title_claim_live_rule(agent, live)))]
pub fn title_claim_live(agent: ClaimedAgent) -> bool {
    agent.same_agent
        && !agent.deleted
        && agent.leased
        && matches!(agent.stored, None | Some(Source::Fallback))
}

// Rule — A missing Agent row is NotFound and never permits another send.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures title_effect_row_rule(row, found)))]
pub fn title_effect_row<T>(row: Option<T>) -> Result<T, TitleFailure> {
    match row {
        Some(row) => Ok(row),
        None => Err(TitleFailure::NotFound),
    }
}
