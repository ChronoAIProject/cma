use cma_usage::credit_standing::{
    bind_standing_response, episode_follows, exhausted_credit_reason, exhaustion_notice, low_checkpoint,
    may_start, must_pause, notice_clock_write, observe_answer, observe_hint, pause_episode, refresh_pending,
    standing_revision_admitted, unknown_start, valid_restricted_episode,
    CreditStanding, CreditState, StandingEvidence, StandingRead, StandingResponseIdentity, StandingUpdate,
};
use vstd::prelude::*;

verus! {

exec fn sample(state: CreditState, revision: u64, low: bool) -> (evidence: StandingEvidence)
    ensures evidence.state == state, evidence.revision == revision, evidence.low == low,
        evidence.observed_at_ms == 1_000, evidence.valid_until_ms == 31_000,
        evidence.restricted_since_revision == if state is Restricted { Some(revision) } else { None },
        evidence.exhausted_credit == (state is Restricted),
{
    let restricted_since_revision = if matches!(state, CreditState::Restricted) { Some(revision) } else { None };
    StandingEvidence { revision, restricted_since_revision, exhausted_credit: restricted_since_revision.is_some(),
        observed_at_ms: 1_000, valid_until_ms: 31_000, state, low }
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
    assert(resume is Allow);
    let initial = may_start(true, StandingRead::Unknown(CreditStanding { highest_revision: 0, last: None }), 2_000, true);
    let retained_no = may_start(true, StandingRead::Unknown(standing), 2_000, true);
    assert(initial is Allow && retained_no is Unavailable);
    let outside = CreditStanding { highest_revision: 8, last: Some(sample(CreditState::NotBilled, 8, false)) };
    let cached_resume = may_start(true, StandingRead::Cached(outside), 2_000, true);
    assert(cached_resume is Refresh);
    let unknown_resume = may_start(true, StandingRead::Unknown(outside), 2_000, true);
    assert(unknown_resume is Allow);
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

pub fn check_restricted_episode_shape() {
    let valid = sample(CreditState::Restricted, 7, true);
    let orphan = StandingEvidence { restricted_since_revision: None, ..valid };
    let future = StandingEvidence { restricted_since_revision: Some(8), ..valid };
    let recovered = StandingEvidence { state: CreditState::Normal, ..valid };
    let accept = valid_restricted_episode(valid);
    let no_orphan = valid_restricted_episode(orphan);
    let no_future = valid_restricted_episode(future);
    let no_recovered = valid_restricted_episode(recovered);
    assert(accept && !no_orphan && !no_future && !no_recovered); // checks valid_restricted_episode_rule as credit_episode_shape with check_restricted_episode_shape in credit_standing::tests::credit_episode_identity_and_cooldown
}

pub fn check_episode_order() {
    let previous = sample(CreditState::Restricted, 7, true);
    let same = StandingEvidence { revision: 9, ..previous };
    let stale = StandingEvidence { revision: 9, restricted_since_revision: Some(6), ..previous };
    let new = StandingEvidence { revision: 9, restricted_since_revision: Some(8), ..previous };
    let stable = episode_follows(previous, same);
    let refused = episode_follows(previous, stale);
    let started = episode_follows(previous, new);
    assert(stable && !refused && started); // checks episode_follows_rule as credit_episode_order with check_episode_order in credit_standing::tests::credit_episode_identity_and_cooldown
}

pub fn check_pause_episode_entry() {
    let answer = StandingEvidence { restricted_since_revision: Some(5),
        ..sample(CreditState::Restricted, 7, true) };
    let standing = CreditStanding { highest_revision: 7, last: Some(answer) };
    let fresh = pause_episode(true, StandingRead::Refreshed(standing), 11_000);
    let stale = pause_episode(true, StandingRead::Refreshed(standing), 11_001);
    let unknown = pause_episode(true, StandingRead::Unknown(standing), 2_000);
    assert(fresh == Some(5) && stale.is_none() && unknown.is_none()); // checks pause_episode_rule as credit_episode_pause with check_pause_episode_entry in credit_standing::tests::credit_episode_identity_and_cooldown
}

pub fn check_exhaustion_cooldown() {
    let base = sample(CreditState::Restricted, 7, true);
    let answer = StandingEvidence { observed_at_ms: 86_401_000, valid_until_ms: 86_431_000,
        restricted_since_revision: Some(5), ..base };
    let standing = StandingUpdate::Stored(CreditStanding { highest_revision: 7, last: Some(answer) });
    let early = exhaustion_notice(standing, None, Some(2_001), 86_402_000);
    let open = exhaustion_notice(standing, None, Some(2_000), 86_402_000);
    let repeat = exhaustion_notice(standing, Some(5), Some(2_000), 86_402_000);
    let rejected = exhaustion_notice(StandingUpdate::Stale, None, None, 86_402_000);
    assert(early.is_none() && open == Some(5) && repeat.is_none() && rejected.is_none()); // checks exhaustion_notice_rule as credit_episode_notice with check_exhaustion_cooldown in credit_standing::tests::credit_episode_identity_and_cooldown
}

pub fn check_zero_standing_revision() {
    let zero = sample(CreditState::NotBilled, 0, false);
    let empty = CreditStanding { highest_revision: 0, last: None };
    let hint = CreditStanding { highest_revision: 1, last: None };
    let remembered = CreditStanding { highest_revision: 0, last: Some(sample(CreditState::Normal, 1, false)) };
    let good = standing_revision_admitted(empty, zero);
    let hinted = standing_revision_admitted(hint, zero);
    let covered = standing_revision_admitted(remembered, zero);
    let billed = standing_revision_admitted(empty, sample(CreditState::Normal, 0, false));
    let low = standing_revision_admitted(empty, sample(CreditState::NotBilled, 0, true));
    let used = standing_revision_admitted(empty, sample(CreditState::Restricted, 0, true));
    assert(good && !hinted && !covered && !billed && !low && !used); // checks standing_revision_admitted_rule as credit_zero_revision with check_zero_standing_revision in credit_standing::tests::zero_standing_cannot_supersede_prior_provider_evidence
    let outcome = observe_answer(empty, zero, 2_000);
    assert(outcome matches StandingUpdate::Stored(next) && next.highest_revision == 0 && next.last == Some(zero));
    let late = observe_answer(hint, zero, 2_000);
    assert(late is Invalid);
}

pub fn check_notice_clock_write(candidate: u64, matched_count: u64, upserted: bool) {
    let matched = notice_clock_write(5, 1, false);
    let inserted = notice_clock_write(5, 0, true);
    let missed = notice_clock_write(5, 0, false);
    let multiple = notice_clock_write(5, 2, false);
    assert(matched == Some(5) && inserted == Some(5) && missed.is_none() && multiple.is_none()); // checks notice_clock_write_rule as credit_notice_clock_write with check_notice_clock_write in credit_standing::tests::credit_episode_identity_and_cooldown
    let result = notice_clock_write(candidate, matched_count, upserted);
    assert((matched_count == 1 || upserted) ==> result == Some(candidate));
    assert((matched_count != 1 && !upserted) ==> result.is_none());
}

pub fn check_exhaustion_reason() {
    let spent = exhausted_credit_reason(CreditState::Restricted, "credits_exhausted");
    let held = exhausted_credit_reason(CreditState::Restricted, "wallet_on_hold");
    let outside = exhausted_credit_reason(CreditState::NotBilled, "credits_exhausted");
    assert(spent && !held && !outside); // checks exhausted_credit_reason_rule as credit_exhaustion_reason with check_exhaustion_reason in credit_standing::tests::credit_episode_identity_and_cooldown
}

pub fn check_unknown_start_without_prior_restriction() {
    let absent = CreditStanding { highest_revision: 0, last: None };
    let known_yes = CreditStanding { highest_revision: 2, last: Some(sample(CreditState::Normal, 1, false)) };
    let restricted = CreditStanding { highest_revision: 2, last: Some(sample(CreditState::Restricted, 2, true)) };
    let cold = unknown_start(absent, true);
    let normal = unknown_start(known_yes, true);
    let cannot_resume = unknown_start(restricted, true);
    let denied = unknown_start(restricted, false);
    assert(cold is Allow && normal is Allow && cannot_resume is Unavailable && denied is Refuse); // checks unknown_start_rule as credit_unknown_start with check_unknown_start_without_prior_restriction in credit_standing::tests::zero_standing_cannot_supersede_prior_provider_evidence
}

}
