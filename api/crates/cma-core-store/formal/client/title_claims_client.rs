use cma_core_store::agent_title_state::mutation::rules::{ClaimMode, Effect, Source};
use cma_core_store::agent_titles::{attempts::rules::*, claims::rules::*};
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

verus! {

fn check_title_attempt_next(answer: u64, written: u64, error: u64, at: u64) {
    let settled = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Settled(answer));
    let refused = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Refused(error));
    assert(settled == TitleAttemptNext::<u64, u64, u64, u64>::Settled(answer) && refused == TitleAttemptNext::<u64, u64, u64, u64>::Refuse(error));
    let conflict = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Driver { transient: true });
    let broken = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Driver { transient: false });
    assert(conflict is Again && broken is Unavailable);
    let committed = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Sent { written, outcome: CommitResolution::Committed, at: None });
    let aborted = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Sent { written, outcome: CommitResolution::Retry(error), at: Some(at) });
    let failed = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Sent { written, outcome: CommitResolution::Failed(error), at: Some(at) });
    assert(committed == TitleAttemptNext::<u64, u64, u64, u64>::Committed(written) && aborted is Again && failed is Unavailable);
    let lost = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Sent { written, outcome: CommitResolution::Unknown(error), at: Some(at) });
    let untimed = title_attempt_next(TitleAttemptEnd::<u64, u64, u64, u64, u64>::Sent { written, outcome: CommitResolution::Unknown(error), at: None });
    assert(lost == (TitleAttemptNext::<u64, u64, u64, u64>::Prove { written, at }) && untimed is Unavailable); // checks title_attempt_next_rule with check_title_attempt_next in title_claims::an_unknown_commit_is_proved_and_never_repeated
}

fn check_title_holder(blank: bool, bytes: usize) {
    let longest = title_holder_allowed(false, 256);
    let longer = title_holder_allowed(false, 257);
    assert(longest && !longer); // checks title_holder_rule with check_title_holder in title_claims::a_holder_needs_a_usable_name
    let allowed = title_holder_allowed(blank, bytes);
    assert(allowed == (!blank && bytes < 257));
}

fn check_title_claim_clock(effect: Effect<'_>) {
    let before = title_claim_server_time(false, Effect::Legacy);
    let retained = title_claim_server_time(false, Effect::Ready);
    assert(!before && retained); // checks title_claim_clock_rule with check_title_claim_clock in title_claims::retained_effects_use_the_database_clock
    let custody = title_claim_server_time(true, effect);
    assert(custody);
}

fn check_title_claim_end(start: i64, duration: u128) {
    let exact = title_claim_end(1_000, 45_000);
    let beyond = title_claim_end(i64::MAX, 1);
    assert(exact == Some(46_000i64) && beyond is None); // checks title_claim_end_rule with check_title_claim_end in title_claims::a_claim_ends_after_its_exact_duration
    let end = title_claim_end(start, duration);
    assert(end is Some ==> end->0 - start == duration);
}

fn check_title_admission(stored: Option<Source>, effect: Effect<'_>) {
    let unresolved = title_admission(AgentStatus::Ready, Some(Source::Fallback), Effect::Unresolved);
    let first = title_admission(AgentStatus::Ready, None, Effect::Unresolved);
    assert(unresolved is Settled && first is ReadTranscript); // checks title_admission_rule with check_title_admission in title_claims::only_an_open_title_is_admitted
    let deleted = title_admission(AgentStatus::Deleted, stored, effect);
    let user = title_admission(AgentStatus::Ready, Some(Source::User), effect);
    assert(deleted is Settled && user is Settled);
}

fn check_title_lease_hold(expires: i64, now: i64) {
    let ended = title_lease_hold(46_000, true, 46_000);
    let own = title_lease_hold(46_000, true, 45_999);
    let other = title_lease_hold(46_000, false, 45_999);
    assert(ended is Free && own is SameRequest && other is OtherRequest); // checks title_lease_hold_rule with check_title_lease_hold in title_claims::a_live_lease_returns_only_to_its_request
    let hold = title_lease_hold(expires, false, now);
    assert(hold is Free <==> now >= expires);
}

fn check_title_claim_plan(due: bool, attempts: u32, maximum: u32) {
    let last = title_claim_plan(Effect::Ready, true, 2, 3);
    let spent = title_claim_plan(Effect::Ready, true, 3, 3);
    assert(last is Some && last->0.mode is Generate && last->0.attempts == 3 && spent is Some && spent->0.mode is FallbackOnly && spent->0.attempts == 3); // checks title_claim_plan_rule with check_title_claim_plan in title_claims::the_last_attempt_allows_only_the_fallback
    let accepted = title_claim_plan(Effect::Accepted("A title"), due, attempts, maximum);
    assert(accepted is Some && accepted->0.mode is Generate && accepted->0.attempts == attempts);
    let waiting = title_claim_plan(Effect::Unresolved, false, attempts, maximum);
    assert(waiting is None);
}

fn check_title_custody_start(attempted: bool) {
    let known = title_custody_start(true, Effect::Legacy, false);
    let lost = title_custody_start(true, Effect::Legacy, true);
    assert(known is Ready && lost is Unresolved); // checks title_custody_start_rule with check_title_custody_start in title_claims::custody_starts_once_with_the_known_history
    let off = title_custody_start(false, Effect::Legacy, attempted);
    let started = title_custody_start(true, Effect::Ready, attempted);
    assert(off is Unchanged && started is Unchanged);
}

fn check_title_parentage(facts: TitleParentFacts<'_>)
    requires
        facts.agent_status is Ready,
        facts.parent_status is Active,
        facts.agent_sandbox@ == facts.parent@,
        facts.agent_owner@ == facts.parent_owner@,
        facts.agent_generation == Some(4u64),
        facts.parent_generation == Some(2u64),
{
    let bound = title_parentage(facts);
    assert(bound == (TitleParentage::Bound { agent_generation: 4, parent_generation: 2 })); // checks title_parentage_rule with check_title_parentage in title_claims::a_claim_is_bound_to_the_running_sandbox
    let stopped = title_parentage(TitleParentFacts { parent_generation: Some(0), ..facts });
    let beyond = title_parentage(TitleParentFacts { agent_generation: Some(u64::MAX), ..facts });
    assert(stopped is Refused && beyond is Corrupt);
    let deleted = title_parentage(TitleParentFacts { agent_status: AgentStatus::Deleted, ..facts });
    let paused = title_parentage(TitleParentFacts { parent_status: SandboxStatus::Paused, ..facts });
    assert(deleted is Refused && paused is Refused);
}

fn check_title_parent_fence() {
    let none = title_parent_fence_valid(StoredParentFence::NoLease);
    let first = title_parent_fence_valid(StoredParentFence::Int64(1));
    let zero = title_parent_fence_valid(StoredParentFence::Int32(0));
    let malformed = title_parent_fence_valid(StoredParentFence::Malformed);
    assert(none && first && !zero && !malformed); // checks title_parent_fence_rule with check_title_parent_fence in title_claims::each_stored_fence_is_named_by_its_type
}

fn check_title_filter_coordinate(value: u64) {
    let last = title_filter_coordinate(i64::MAX as u64);
    let beyond = title_filter_coordinate(i64::MAX as u64 + 1);
    assert(last == i64::MAX && beyond == i64::MIN); // checks title_filter_coordinate_rule with check_title_filter_coordinate in title_claims::a_filter_never_matches_an_unsigned_coordinate
    let searched = title_filter_coordinate(value);
    assert(searched >= 0 ==> searched as u64 == value);
}

fn check_title_claim_confirmed(transcript: Option<bool>) {
    let stands = title_claim_confirmed(true, Some(true));
    let emptied = title_claim_confirmed(true, Some(false));
    assert(stands && !emptied); // checks title_claim_confirmed_rule with check_title_claim_confirmed in title_claims::an_unknown_commit_needs_its_lease_and_transcript
    let lost = title_claim_confirmed(false, transcript);
    assert(!lost);
}

}
