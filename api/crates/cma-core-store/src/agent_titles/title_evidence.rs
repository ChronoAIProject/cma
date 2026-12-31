#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("title_evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IndexedTitleFacts {
    pub turn: u64,
    pub eligible: bool,
    pub completed: bool,
    pub owner: Option<u64>,
    pub answer: Option<TitleMessage>,
    pub end: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleMessage {
    Owner,
    Agent(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedTitlePlan {
    Corrupt,
    Skip,
    Read([u64; 4]),
}

// Rule — Reject a foreign certified turn before deciding whether it has a title transcript.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_title_plan_rule(turn, facts, result)))]
pub fn indexed_title_plan(turn: u64, facts: IndexedTitleFacts) -> IndexedTitlePlan {
    if facts.turn != turn {
        return IndexedTitlePlan::Corrupt;
    }
    if !facts.eligible || !facts.completed {
        return IndexedTitlePlan::Skip;
    }
    match (facts.owner, facts.answer, facts.end) {
        (Some(owner), Some(TitleMessage::Agent(answer)), Some(end)) => {
            IndexedTitlePlan::Read([turn, owner, answer, end])
        }
        _ => IndexedTitlePlan::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleStart<'a> {
    pub turn: u64,
    pub origin: Option<&'a str>,
    pub model: Option<&'a str>,
    pub appended_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleSourceRow<'a> {
    Started(TitleStart<'a>),
    Owner,
    Agent,
    Completed(u64),
    Other,
}

// Rule — The four source rows must witness the certified turn in the original order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_title_source_rule(expected, rows@, result)))]
pub fn indexed_title_source(expected: TitleStart<'_>, rows: &[TitleSourceRow<'_>]) -> bool {
    if rows.len() != 4 {
        return false;
    }
    let TitleSourceRow::Started(first) = rows[0] else {
        return false;
    };
    first.turn == expected.turn
        && match (first.origin, expected.origin) {
            (None, None) => true,
            (Some(first), Some(expected)) => first == expected,
            _ => false,
        }
        && match (first.model, expected.model) {
            (None, None) => true,
            (Some(first), Some(expected)) => first == expected,
            _ => false,
        }
        && first.appended_at == expected.appended_at
        && matches!(rows[1], TitleSourceRow::Owner)
        && matches!(rows[2], TitleSourceRow::Agent)
        && matches!(rows[3], TitleSourceRow::Completed(turn) if turn == expected.turn)
}
