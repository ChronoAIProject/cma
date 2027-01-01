//! Qualify each durable control in the original Sandbox and credit episode.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("episode_receipts_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditEpisodeReceipt<'a> {
    pub agent: &'a str,
    pub born_at: &'a str,
    pub turn: u64,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditEpisodeReceiptRoute {
    WrongPayer,
    UndispatchedRefusal,
    ReceiptChanged,
    ConsumeReceipt,
    UnlistedControl,
}

// Rule — Wrong custody is corrupt. An undispatched refusal cannot consume a settled expectation.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_episode_receipt_rule(payer, stored_payer, undispatched, expected, actual, route)))]
pub fn credit_episode_receipt_route(
    payer: &str,
    stored_payer: &str,
    undispatched: bool,
    expected: Option<CreditEpisodeReceipt<'_>>,
    actual: CreditEpisodeReceipt<'_>,
) -> CreditEpisodeReceiptRoute {
    if payer != stored_payer {
        return CreditEpisodeReceiptRoute::WrongPayer;
    }
    if undispatched {
        return CreditEpisodeReceiptRoute::UndispatchedRefusal;
    }
    let Some(expected) = expected else {
        return CreditEpisodeReceiptRoute::UnlistedControl;
    };
    if expected.agent != actual.agent
        || expected.born_at != actual.born_at
        || expected.turn != actual.turn
        || expected.generation != actual.generation
    {
        return CreditEpisodeReceiptRoute::ReceiptChanged;
    }
    CreditEpisodeReceiptRoute::ConsumeReceipt
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditEpisodeEvidence<T> {
    Cutoff(T),
    TerminalSource,
    Pending,
}

// Rule — Use the exact retained cutoff when present. A terminal control alone still needs its source evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_episode_evidence_rule(cutoff, terminal, route)))]
pub fn credit_episode_evidence<T>(cutoff: Option<T>, terminal: bool) -> CreditEpisodeEvidence<T> {
    match cutoff {
        Some(proof) => CreditEpisodeEvidence::Cutoff(proof),
        None if terminal => CreditEpisodeEvidence::TerminalSource,
        None => CreditEpisodeEvidence::Pending,
    }
}

// Rule — No duplicate expected command ID may be submitted for a credit Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(distinct => ensures credit_episode_distinct_rule(submitted, indexed, distinct)))]
pub fn credit_episode_expectations_distinct(submitted: usize, indexed: usize) -> bool {
    submitted == indexed
}

// Rule — Every expected credit Interrupt must be consumed before admitting Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures credit_episode_complete_rule(remaining, complete)))]
pub fn credit_episode_expectations_complete(remaining: usize) -> bool {
    remaining == 0
}
