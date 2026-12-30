use cma_usage::credit_standing::{
    bind_standing_response, low_checkpoint, may_start, must_pause, observe_answer, observe_hint, refresh_pending,
    CreditStanding, CreditState, StandingEvidence, StandingRead, StandingResponseIdentity, StandingUpdate,
};
use vstd::prelude::*;

verus! {

exec fn sample(state: CreditState, revision: u64, low: bool) -> (evidence: StandingEvidence)
    ensures evidence.state == state, evidence.revision == revision, evidence.low == low,
        evidence.observed_at_ms == 1_000, evidence.valid_until_ms == 31_000,
{
    StandingEvidence { revision, observed_at_ms: 1_000, valid_until_ms: 31_000, state, low }
}

pub fn check_pending_refresh() {
    let current = sample(CreditState::Normal, 8, false);
    let due = refresh_pending(CreditStanding { highest_revision: 9, last: Some(current) });
    assert(due);
    let covered = refresh_pending(CreditStanding { highest_revision: 8, last: Some(current) });
    assert(!covered); // checks refresh_pending_rule as credit_standing_pending with check_pending_refresh in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let unseen = refresh_pending(CreditStanding { highest_revision: 8, last: None });
    assert(unseen);
}

pub fn check_hint() {
    let zero = sample(CreditState::Restricted, 7, true);
    let higher = observe_hint(CreditStanding { highest_revision: 7, last: Some(zero) }, 8);
    assert(higher.highest_revision == 8 && higher.last == Some(zero)); // checks standing_hint_rule as credit_standing_hint with check_hint in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let lower = observe_hint(higher, 6);
    assert(lower.highest_revision == 8 && lower.last == Some(zero));
}

pub fn check_standing_response() {
    let restricted = bind_standing_response(
        StandingResponseIdentity { service: "service", issuer: "issuer", payer: "payer" },
        StandingResponseIdentity { service: "service", issuer: "issuer", payer: "payer" },
        1, "user", "restricted", "used_up", true);
    assert(restricted == Some(CreditState::Restricted));
    let foreign = bind_standing_response(
        StandingResponseIdentity { service: "service", issuer: "issuer", payer: "payer" },
        StandingResponseIdentity { service: "service", issuer: "issuer", payer: "other" },
        1, "user", "restricted", "used_up", true);
    assert(foreign is None); // checks standing_response_rule as credit_standing_response with check_standing_response in credit_standing::tests::response_binds_the_exact_payer_and_rollout_state
}

pub fn check_answer() {
    let normal = sample(CreditState::Normal, 8, true);
    let current = CreditStanding { highest_revision: 8, last: Some(normal) };
    let old = observe_answer(current, sample(CreditState::Restricted, 7, true), 2_000);
    assert(old is Stale); // checks standing_update_rule as credit_standing_answer with check_answer in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let reordered = observe_answer(current, sample(CreditState::Normal, 8, false), 2_000);
    assert(reordered is Conflicting);
    let expired = observe_answer(current, normal, 31_000);
    assert(expired is Invalid);
    let newest = sample(CreditState::Restricted, 9, true);
    let accepted = observe_answer(current, newest, 2_000);
    assert(accepted matches StandingUpdate::Stored(next) && next.highest_revision == 9 && next.last == Some(newest));
}

pub fn check_start() {
    let sensitive = sample(CreditState::Restricted, 7, true);
    let standing = CreditStanding { highest_revision: 7, last: Some(sensitive) };
    let cached = may_start(true, StandingRead::Cached(standing), 2_000, false);
    assert(cached is Refresh); // checks may_start_rule as credit_standing_start with check_start in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let confirmed = may_start(true, StandingRead::Refreshed(standing), 2_000, false);
    assert(confirmed is Refuse);
    let normal = CreditStanding { highest_revision: 8, last: Some(sample(CreditState::Normal, 8, true)) };
    let old_yes = may_start(true, StandingRead::Unknown(normal), 32_000, false);
    assert(old_yes is Allow);
    let resume = may_start(true, StandingRead::Unknown(normal), 32_000, true);
    assert(resume is Unavailable);
    let outside = CreditStanding { highest_revision: 8, last: Some(sample(CreditState::NotBilled, 8, false)) };
    let cached_resume = may_start(true, StandingRead::Cached(outside), 2_000, true);
    assert(cached_resume is Refresh);
    let unknown_resume = may_start(true, StandingRead::Unknown(outside), 2_000, true);
    assert(unknown_resume is Unavailable);
    let confirmed_resume = may_start(true, StandingRead::Refreshed(outside), 2_000, true);
    assert(confirmed_resume is Allow);
}

pub fn check_pause() {
    let zero = sample(CreditState::Restricted, 7, true);
    let known = CreditStanding { highest_revision: 7, last: Some(zero) };
    let permitted = must_pause(true, StandingRead::Refreshed(known), 11_000);
    assert(permitted);
    let unknown = must_pause(true, StandingRead::Unknown(known), 2_000);
    assert(!unknown); // checks must_pause_rule as credit_standing_pause with check_pause in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let stale = must_pause(true, StandingRead::Refreshed(known), 11_001);
    assert(!stale);
    let hinted = observe_hint(known, 8);
    let overtaken = must_pause(true, StandingRead::Refreshed(hinted), 2_000);
    assert(!overtaken);
}

pub fn check_low() {
    let current = CreditStanding { highest_revision: 7, last: Some(sample(CreditState::Normal, 7, true)) };
    let active = low_checkpoint(current, 2_000);
    assert(active);
    let expired = low_checkpoint(current, 31_000);
    assert(!expired); // checks low_checkpoint_rule as credit_standing_low with check_low in credit_standing::tests::standing_keeps_latest_hint_and_unknown_never_pauses
    let hinted = observe_hint(current, 8);
    let obsolete = low_checkpoint(hinted, 2_000);
    assert(!obsolete);
    let outside = CreditStanding { highest_revision: 7, last: Some(sample(CreditState::NotBilled, 7, true)) };
    let outside = low_checkpoint(outside, 2_000);
    assert(!outside);
}

}
