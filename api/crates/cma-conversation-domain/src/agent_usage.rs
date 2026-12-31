//! Token usage of an Agent, kept across runtime generations and context compaction.

use cma_types::{seconds_from_rfc3339, AgentId};
use serde::{Deserialize, Serialize};

use crate::agent_log_event::AgentLogRecord;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_usage_spec.rs");

/// A committed log entry that can carry the Agent's cumulative usage.
pub trait UsageRecord: AgentLogRecord {
    type Usage;

    /// The cumulative usage of a usage summary, and nothing for any other entry.
    fn cumulative_usage(&self) -> Option<Self::Usage>;
}

/// The usage that a log without a cumulative observation shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_used: u64,
    pub context_window: Option<u64>,
}

/// The counters of the current runtime generation and the sums of the closed ones.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageCounters {
    pub closed_input: u64,
    pub closed_output: u64,
    pub generation: Option<u64>,
    pub input_peak: u64,
    pub output_peak: u64,
    pub context_used: u64,
    pub context_window: Option<u64>,
}

// Rule — Two token counts add up, and stop at the largest number instead of wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures usage_sum_rule(left, right, total)))]
pub fn usage_sum(left: u64, right: u64) -> u64 {
    if left > u64::MAX - right {
        u64::MAX
    } else {
        left + right
    }
}

// Rule — Only a later runtime generation opens. It adds the current generation to the closed sums and starts from zero.
#[cfg_attr(verus_keep_ghost, verus_spec(opened => ensures usage_generation_opened_rule(counters, generation, opened)))]
pub fn usage_generation_opened(counters: UsageCounters, generation: u64) -> Option<UsageCounters> {
    let (closed_input, closed_output) = match counters.generation {
        Some(current) => {
            if generation <= current {
                return None;
            }
            (
                usage_sum(counters.closed_input, counters.input_peak),
                usage_sum(counters.closed_output, counters.output_peak),
            )
        }
        None => (counters.closed_input, counters.closed_output),
    };
    Some(UsageCounters {
        closed_input,
        closed_output,
        generation: Some(generation),
        input_peak: 0,
        output_peak: 0,
        context_used: 0,
        context_window: None,
    })
}

// Rule — Only an open generation counts usage. Its token counters never fall, and a report without context keeps the last context.
#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures usage_observed_rule(counters, report, observed)))]
pub fn usage_observed(counters: UsageCounters, report: UsageTotals) -> Option<UsageCounters> {
    let generation = counters.generation?;
    Some(UsageCounters {
        closed_input: counters.closed_input,
        closed_output: counters.closed_output,
        generation: Some(generation),
        input_peak: if report.input_tokens > counters.input_peak {
            report.input_tokens
        } else {
            counters.input_peak
        },
        output_peak: if report.output_tokens > counters.output_peak {
            report.output_tokens
        } else {
            counters.output_peak
        },
        context_used: if report.context_used > 0 {
            report.context_used
        } else {
            counters.context_used
        },
        context_window: if report.context_window.is_some() {
            report.context_window
        } else {
            counters.context_window
        },
    })
}

// Rule — Show the closed generations together with the current one, and the context of the current one only.
#[cfg_attr(verus_keep_ghost, verus_spec(totals => ensures usage_totals_rule(counters, totals)))]
pub fn usage_totals(counters: UsageCounters) -> UsageTotals {
    UsageTotals {
        input_tokens: usage_sum(counters.closed_input, counters.input_peak),
        output_tokens: usage_sum(counters.closed_output, counters.output_peak),
        context_used: counters.context_used,
        context_window: counters.context_window,
    }
}

// Rule — A usage summary counts only when it is a timed entry of the same Agent within its committed log.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures usage_summary_source_valid_rule(same_agent, sequence, last_sequence, timed, valid)))]
pub fn usage_summary_source_valid(
    same_agent: bool,
    sequence: u64,
    last_sequence: u64,
    timed: bool,
) -> bool {
    same_agent && timed && sequence > 0 && sequence <= last_sequence
}

/// The usage that an Agent's committed log adds up to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageFold<Usage> {
    pub observed: Option<Usage>,
    closed_input: u64,
    closed_output: u64,
    generation: Option<u64>,
    input_peak: u64,
    output_peak: u64,
    context_used: u64,
    context_window: Option<u64>,
}

impl<Usage: Copy + From<UsageTotals>> UsageFold<Usage> {
    // formal: core — Open the next generation or refuse one that does not increase. | agent_usage::usage_generation_opened
    pub fn open_generation(&mut self, generation: u64) -> Result<(), String> {
        let next = usage_generation_opened(self.counters(), generation)
            .ok_or("agent usage generation is not increasing")?;
        self.keep(next);
        Ok(())
    }

    // formal: core — Count one usage report of the open generation. | agent_usage::usage_observed
    pub fn observe(
        &mut self,
        input_tokens: u64,
        output_tokens: u64,
        context_used: u64,
        context_window: Option<u64>,
    ) -> Result<(), String> {
        let report = UsageTotals {
            input_tokens,
            output_tokens,
            context_used,
            context_window,
        };
        let next = usage_observed(self.counters(), report)
            .ok_or("agent usage precedes its conversation")?;
        self.keep(next);
        Ok(())
    }

    // formal: core — A cumulative observation wins over the generation counters. | agent_usage::usage_totals
    pub fn reading(&self) -> Usage {
        match self.observed {
            Some(observed) => observed,
            None => usage_totals(self.counters()).into(),
        }
    }

    // formal: no decision — Name the stored counters.
    fn counters(&self) -> UsageCounters {
        UsageCounters {
            closed_input: self.closed_input,
            closed_output: self.closed_output,
            generation: self.generation,
            input_peak: self.input_peak,
            output_peak: self.output_peak,
            context_used: self.context_used,
            context_window: self.context_window,
        }
    }

    // formal: no decision — Store the counters that a rule returned.
    fn keep(&mut self, next: UsageCounters) {
        self.closed_input = next.closed_input;
        self.closed_output = next.closed_output;
        self.generation = next.generation;
        self.input_peak = next.input_peak;
        self.output_peak = next.output_peak;
        self.context_used = next.context_used;
        self.context_window = next.context_window;
    }
}

/// The last durable cumulative observation is authoritative even when older
/// generation counters or later raw usage events remain in the log. Callers
/// must first prove the complete prefix and select its last usage summary.
// formal: core — Read the usage only from a valid summary entry. | agent_usage::usage_summary_source_valid
pub fn usage_from_summary<Entry: UsageRecord>(
    agent_id: &AgentId,
    last_sequence: u64,
    entry: &Entry,
) -> Result<Entry::Usage, String> {
    let timed = seconds_from_rfc3339(entry.appended_at()).is_some();
    if !usage_summary_source_valid(
        entry.agent_id() == agent_id,
        entry.sequence(),
        last_sequence,
        timed,
    ) {
        return Err("usage summary source identity is invalid".into());
    }
    entry
        .cumulative_usage()
        .ok_or_else(|| "usage summary has no cumulative observation".into())
}

/// The tokens that one turn used.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnUsage {
    pub turn_sequence: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// The cumulative usage of an Agent and the source counters it was last read from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageProgress {
    pub source_input: u64,
    pub source_output: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub turn: Option<TurnUsage>,
}

/// One usage snapshot of the runtime. Its last counters cover the last request only.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageSnapshot {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub last_input_tokens: u64,
    pub last_output_tokens: u64,
    pub counters_reset: bool,
}

// Rule — Count what a snapshot adds to the last one of the same conversation, and count another conversation in full. An explicit reset to zero counts nothing. A fall without a reset is ambiguous and is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(consumed => ensures usage_consumed_rule(previous, same_conversation, snapshot, consumed)))]
pub fn usage_consumed(
    previous: Option<UsageProgress>,
    same_conversation: bool,
    snapshot: UsageSnapshot,
) -> Option<(u64, u64)> {
    if snapshot.counters_reset && snapshot.input_tokens == 0 && snapshot.output_tokens == 0 {
        return Some((0, 0));
    }
    let (input, output) = match previous {
        Some(previous) if same_conversation => (previous.source_input, previous.source_output),
        _ => (0, 0),
    };
    if snapshot.input_tokens < input || snapshot.output_tokens < output {
        return None;
    }
    Some((
        snapshot.input_tokens - input,
        snapshot.output_tokens - output,
    ))
}

// Rule — Add consumed tokens to the active turn. The first snapshot adds its last request only. A snapshot that still belongs to the source turn before a newly admitted turn adds nothing to it.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures turn_usage_counted_rule(previous, active_turn, same_source_turn, consumed, snapshot, turn)))]
pub fn turn_usage_counted(
    previous: Option<UsageProgress>,
    active_turn: Option<u64>,
    same_source_turn: bool,
    consumed: (u64, u64),
    snapshot: UsageSnapshot,
) -> Option<TurnUsage> {
    let first = previous.is_none();
    let kept = match previous {
        Some(previous) => previous.turn,
        None => None,
    };
    let Some(turn_sequence) = active_turn else {
        return kept;
    };
    let (continues, input, output) = match kept {
        Some(turn) if turn.turn_sequence == turn_sequence => {
            (true, turn.input_tokens, turn.output_tokens)
        }
        _ => (false, 0, 0),
    };
    let (added_input, added_output) = if first {
        (snapshot.last_input_tokens, snapshot.last_output_tokens)
    } else if continues || !same_source_turn {
        consumed
    } else {
        (0, 0)
    };
    Some(TurnUsage {
        turn_sequence,
        input_tokens: usage_sum(input, added_input),
        output_tokens: usage_sum(output, added_output),
    })
}

// Rule — A snapshot moves the source counters, adds its consumption to the cumulative usage and the active turn, and is refused when its consumption is ambiguous.
#[cfg_attr(verus_keep_ghost, verus_spec(advanced => ensures usage_advanced_rule(previous, same_conversation, same_source_turn, active_turn, snapshot, advanced)))]
pub fn usage_advanced(
    previous: Option<UsageProgress>,
    same_conversation: bool,
    same_source_turn: bool,
    active_turn: Option<u64>,
    snapshot: UsageSnapshot,
) -> Option<UsageProgress> {
    let consumed = usage_consumed(previous, same_conversation, snapshot)?;
    let turn = turn_usage_counted(previous, active_turn, same_source_turn, consumed, snapshot);
    let (input, output) = match previous {
        Some(previous) => (previous.input_tokens, previous.output_tokens),
        None => (0, 0),
    };
    Some(UsageProgress {
        source_input: snapshot.input_tokens,
        source_output: snapshot.output_tokens,
        input_tokens: usage_sum(input, consumed.0),
        output_tokens: usage_sum(output, consumed.1),
        turn,
    })
}
