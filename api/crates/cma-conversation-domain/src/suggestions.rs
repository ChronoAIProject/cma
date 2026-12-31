//! Follow-up suggestions for one completed answer: their records, claim and settlement.

use cma_types::{AgentId, SubjectId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suggestions_spec.rs");

mod context;
pub use context::{
    suggestion_answer_admitted, suggestion_tail_row, suggestion_turn_bounds, suggestion_turn_row,
    suggestion_work_current, work_from_turn, AgentStanding, AnswerScope, LatestOperation,
    SuggestionContext, SuggestionCurrency, SuggestionRecord, SuggestionRow, MAX_CONTEXT_EVENTS,
};

pub const STRATEGY_VERSION: &str = "contextual-v3";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const GENERATION_TIMEOUT_SECONDS: u64 = 60;

/// Published suggestions. `Scope` names the answer that they follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuggestedReplySet<Scope> {
    pub id: String,
    pub viewer_id: String,
    pub agent_id: String,
    pub answer_id: String,
    pub scope: Scope,
    pub source: SuggestionSource,
    pub items: Vec<SuggestedReply>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestionSource {
    pub kind: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedReply {
    pub id: String,
    pub text: String,
    pub rank: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionUsage {
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost: Option<ReportedSuggestionCost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportedSuggestionCost {
    pub amount: String,
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionFailure {
    Unavailable,
    Timeout,
    InvalidResponse,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionObservation {
    pub elapsed_ms: u64,
    pub usage: SuggestionUsage,
    pub failure: Option<SuggestionFailure>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SuggestionStatus {
    Pending,
    Running,
    Ready,
    Empty,
    Failed,
    Expired,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct SuggestionReading<Scope> {
    pub status: SuggestionStatus,
    pub set: Option<SuggestedReplySet<Scope>>,
    pub observation: Option<SuggestionObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct SuggestionWork<Scope> {
    pub id: String,
    pub owner: SubjectId,
    pub agent_id: AgentId,
    pub scope: Scope,
    pub completed_sequence: u64,
    pub strategy_version: String,
    pub authority: String,
    pub status: SuggestionStatus,
    pub context: SuggestionContext,
    pub set: Option<SuggestedReplySet<Scope>>,
    pub created_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
    pub observation: Option<SuggestionObservation>,
}

/// What one generation attempt reports.
pub trait SuggestionOutcome<Scope> {
    fn into_parts(
        self,
    ) -> (
        SuggestionStatus,
        Option<SuggestedReplySet<Scope>>,
        SuggestionObservation,
    );
}

impl<Scope: Clone> SuggestionWork<Scope> {
    // formal: core — Copy the published set and observation under the decided status. | suggestions::suggestion_status_now
    pub fn reading(&self, current: bool) -> SuggestionReading<Scope> {
        // Deadline settlement belongs to the claim path. A still-running
        // claim can publish a result, so a read must keep it observable.
        let status = suggestion_status_now(self.status, current);
        SuggestionReading {
            status,
            set: if suggestion_publishes_set(status) {
                self.set.clone()
            } else {
                None
            },
            observation: self.observation.clone(),
        }
    }

    // formal: core — Store the decided claim, its times or the interrupted attempt. | suggestions::suggestion_claim
    pub fn claim(&mut self, current: bool, now_ms: u64) -> bool {
        let times = SuggestionTimes {
            created_at_ms: self.created_at_ms,
            started_at_ms: self.started_at_ms,
            deadline_ms: self.deadline_ms,
        };
        let same_strategy = self.strategy_version == STRATEGY_VERSION;
        match suggestion_claim(self.status, times, now_ms, current, same_strategy) {
            SuggestionClaim::Claimed { deadline_ms } => {
                self.status = SuggestionStatus::Running;
                self.started_at_ms = Some(now_ms);
                self.deadline_ms = Some(deadline_ms);
                true
            }
            SuggestionClaim::Interrupted { elapsed_ms } => {
                self.status = SuggestionStatus::Failed;
                self.observation = Some(SuggestionObservation {
                    elapsed_ms,
                    failure: Some(SuggestionFailure::Interrupted),
                    usage: SuggestionUsage::default(),
                });
                false
            }
            SuggestionClaim::Expired => {
                self.status = SuggestionStatus::Expired;
                false
            }
            SuggestionClaim::Unchanged => false,
        }
    }

    // formal: core — Store the reported observation and the set that the decided status publishes. | suggestions::suggestion_status_now
    pub fn complete<Outcome: SuggestionOutcome<Scope>>(
        &mut self,
        current: bool,
        completion: Outcome,
    ) {
        let (status, set, observation) = completion.into_parts();
        self.observation = Some(observation);
        self.status = suggestion_status_now(status, current);
        self.set = if suggestion_publishes_set(self.status) {
            set
        } else {
            None
        };
    }
}

// Rule — Work whose answer is no longer current reads as expired. Current work keeps its status, also after its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(shown => ensures suggestion_status_now_rule(status, current, shown)))]
pub fn suggestion_status_now(status: SuggestionStatus, current: bool) -> SuggestionStatus {
    if current {
        status
    } else {
        SuggestionStatus::Expired
    }
}

// Rule — Only ready work publishes its suggestions.
#[cfg_attr(verus_keep_ghost, verus_spec(publishes => ensures suggestion_publishes_set_rule(status, publishes)))]
pub fn suggestion_publishes_set(status: SuggestionStatus) -> bool {
    matches!(status, SuggestionStatus::Ready)
}

/// The stored times of one piece of work, in milliseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestionTimes {
    pub created_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
}

/// What a claim does to the stored work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionClaim {
    Claimed { deadline_ms: u64 },
    Interrupted { elapsed_ms: u64 },
    Expired,
    Unchanged,
}

// Rule — Claim only pending work that is current, uses this strategy and waited at most two minutes, with ten seconds beyond the generation timeout. An attempt that reached its deadline is interrupted, and every other status stays.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures suggestion_claim_rule(status, times, now_ms, current, same_strategy, claim)))]
pub fn suggestion_claim(
    status: SuggestionStatus,
    times: SuggestionTimes,
    now_ms: u64,
    current: bool,
    same_strategy: bool,
) -> SuggestionClaim {
    match status {
        SuggestionStatus::Running => match times.deadline_ms {
            Some(deadline) if deadline <= now_ms => SuggestionClaim::Interrupted {
                elapsed_ms: match times.started_at_ms {
                    Some(started) if started < now_ms => now_ms - started,
                    _ => 0,
                },
            },
            _ => SuggestionClaim::Unchanged,
        },
        SuggestionStatus::Pending => {
            let waited = now_ms > times.created_at_ms && now_ms - times.created_at_ms > 120_000;
            if !current || !same_strategy || waited {
                return SuggestionClaim::Expired;
            }
            let allowed = (GENERATION_TIMEOUT_SECONDS + 10) * 1000;
            SuggestionClaim::Claimed {
                deadline_ms: if now_ms > u64::MAX - allowed {
                    u64::MAX
                } else {
                    now_ms + allowed
                },
            }
        }
        _ => SuggestionClaim::Unchanged,
    }
}
