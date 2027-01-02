use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_sandbox_domain::home_recovery::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_resume_notice() {
    proof {
        reveal_strlit("Paused");
        reveal_strlit("");
        reveal_strlit("a\n");
    }
    let absent = resume_notice_valid(None);
    let empty = resume_notice_valid(Some(""));
    let control = resume_notice_valid(Some("a\n"));
    proof {
        assert("a\n"@[1] == '\n');
        assert(control_character("a\n"@[1]));
    }
    assert(absent && !empty && !control); // checks resume_notice_rule with home_recovery_client::check_resume_notice in home_recovery_cases::a_pause_notice_is_a_short_plain_text
}

pub fn check_home_recovery(recorded: &str, attached: Option<&str>, generation: u64, high_water: u64) {
    let valid = home_recovery_valid(recorded, attached, generation, high_water, None);
    let current = home_recovery_valid("home", Some("home"), 4, 4, None);
    let detached = home_recovery_valid("home", None, 4, 4, None);
    let unreserved = home_recovery_valid("home", Some("home"), 5, 4, None);
    let unset = home_recovery_valid("home", Some("home"), 0, 4, None);
    let ghost exact = current && !detached && !unreserved && !unset
        && (valid <==> attached is Some && attached->0@ == recorded@ && generation > 0 && generation <= high_water);
    assert(exact); // checks home_recovery_rule with home_recovery_client::check_home_recovery in home_recovery_cases::a_retained_home_names_its_attachment_and_a_reserved_generation
}

pub fn resume_keeps_the_stopped_home_permit(
    stopped: (&str, &str), proposed: (&str, &str),
) {
    proof! { reveal_strlit("v3"); reveal_strlit("v4"); reveal_strlit("controller"); reveal_strlit("other"); }
    let actual = retained_home_resume_permit_matches(stopped, proposed);
    let accepted = retained_home_resume_permit_matches(("controller", "v3"), ("controller", "v3"));
    let version = retained_home_resume_permit_matches(("controller", "v3"), ("controller", "v4"));
    let controller = retained_home_resume_permit_matches(("controller", "v3"), ("other", "v3"));
    let ghost exact = actual == (stopped.0@ == proposed.0@ && stopped.1@ == proposed.1@);
    assert(exact && accepted && !version && !controller); // checks retained_home_resume_permit_rule with home_recovery_client::resume_keeps_the_stopped_home_permit in home_recovery_cases::resume_permit_keeps_the_exact_stopped_home_observation
}

pub fn check_retained_claim(cleaned: bool, started: bool) {
    let received = claim_is_retained(false, None);
    let released = claim_is_retained(true, None);
    let pooled = claim_is_retained(false, Some((cleaned, started)));
    let released_pool = claim_is_retained(true, Some((false, false)));
    let ghost exact = received && !released && !released_pool && (pooled <==> !cleaned && !started);
    assert(exact); // checks retained_claim_rule with home_recovery_client::check_retained_claim in home_recovery_cases::a_claim_ends_with_release_or_cleanup
}

pub fn check_native_claim(pooled: u64, request: u64, from_receipt: u64) {
    let recorded = native_claim_source(Some((Some(pooled), request)),
        |claim: &u64, wanted: u64| -> (same: bool) ensures same == (*claim == wanted), { *claim == wanted },
        || -> (claim: Option<u64>) requires false, { Some(from_receipt) });
    let unclaimed = native_claim_source(Some((None::<u64>, request)),
        |_claim: &u64, _wanted: u64| -> (same: bool) requires false, { true },
        || -> (claim: Option<u64>) requires false, { Some(from_receipt) });
    let read_receipt = || -> (claim: Option<u64>) ensures claim == Some(from_receipt), { Some(from_receipt) };
    proof {
        assert(read_receipt.requires(()));
        assert(read_receipt.ensures((), Some(from_receipt)));
        assert forall |first: Option<u64>, second: Option<u64>|
            #[trigger] read_receipt.ensures((), first) && #[trigger] read_receipt.ensures((), second)
            implies first == second by {}
    }
    let received = native_claim_source(None::<(Option<u64>, u64)>,
        |_claim: &u64, _wanted: u64| -> (same: bool) requires false, { true },
        read_receipt);
    let ghost exact = (if pooled == request { recorded == Some(pooled) } else { recorded is None })
        && unclaimed is None && received == Some(from_receipt);
    assert(exact); // checks native_claim_rule with home_recovery_client::check_native_claim in home_recovery_cases::a_pool_record_decides_its_claim_before_the_receipt
    let vague_match = |_claim: &u64, _wanted: u64| -> (same: bool) ensures true, { true };
    let vague_receipt = || -> (claim: Option<u64>) ensures true, { Some(from_receipt) };
    proof {
        assert(vague_match.ensures((&pooled, request), true));
        assert(vague_match.ensures((&pooled, request), false));
        assert(vague_receipt.ensures((), None::<u64>));
        assert(vague_receipt.ensures((), Some(from_receipt)));
        assert(!native_claim_has_one_answer(Some((Some(pooled), request)), vague_match, read_receipt));
        assert(!native_claim_has_one_answer(None::<(Option<u64>, u64)>, vague_match, vague_receipt));
    }
}

proof fn native_claim_results_agree<C, Q, F: FnOnce(&C, Q) -> bool, G: FnOnce() -> Option<C>>(
    pool: Option<(Option<C>, Q)>, same_request: F, received: G, first: Option<C>, second: Option<C>,
)
    requires
        native_claim_has_one_answer(pool, same_request, received),
        native_claim_rule(pool, same_request, received, first),
        native_claim_rule(pool, same_request, received, second),
    ensures first == second,
{
}

pub fn check_received_claim(name: &str, uid: &str, version: &str, sandbox_uid: &str) {
    proof {
        reveal_strlit("claim");
        reveal_strlit("");
    }
    let named = received_claim_named(name, uid, version, sandbox_uid);
    let complete = received_claim_named("claim", "claim", "claim", "claim");
    let unnamed = received_claim_named("", "claim", "claim", "claim");
    let without_sandbox = received_claim_named("claim", "claim", "claim", "");
    let ghost exact = complete && !unnamed && !without_sandbox
        && (named ==> name@.len() > 0 && uid@.len() > 0 && version@.len() > 0 && sandbox_uid@.len() > 0);
    assert(exact); // checks received_claim_rule with home_recovery_client::check_received_claim in home_recovery_cases::a_received_claim_needs_all_four_identities
}

pub fn check_unpublished_runtime(error: u8, stopped: bool) {
    let absent = unpublished_runtime_stopped::<u8>(None);
    let recorded = unpublished_runtime_stopped::<u8>(Some((Ok(()), stopped)));
    let invalid = unpublished_runtime_stopped::<u8>(Some((Err(error), true)));
    let ghost exact = absent == Ok::<bool, u8>(true) && recorded == Ok::<bool, u8>(stopped) && invalid == Err::<bool, u8>(error);
    assert(exact); // checks unpublished_runtime_rule with home_recovery_client::check_unpublished_runtime in home_recovery_cases::an_unpublished_runtime_is_valid_and_stopped
}

pub fn check_retained_runtime(current: Option<u64>, suspended: u64) {
    let selected = retained_runtime(current, Some(suspended));
    let nothing = retained_runtime(None::<u64>, None);
    let ghost exact = (if current is Some { selected == current } else { selected == Some(suspended) }) && nothing is None;
    assert(exact); // checks retained_runtime_rule with home_recovery_client::check_retained_runtime in home_recovery_cases::the_current_runtime_is_retained_before_a_suspended_one
}

pub fn check_revive_home(kind: MajorOpKind, phase: OpExecPhase, lease: u64, home: u64) {
    let held = revive_holds_home(kind, phase, (Some(7u64), lease), (Some(9u64), home),
        |stored: u64, verified: u64| -> (same: bool) ensures same == (stored == verified), { stored == verified },
        |stored: u64, verified: u64| -> (same: bool) ensures same == (stored == verified), { stored == verified });
    let settled = revive_holds_home(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, (None::<u64>, lease), (Some(9u64), home),
        |_stored: u64, _verified: u64| -> (same: bool) requires false, { true },
        |stored: u64, verified: u64| -> (same: bool) ensures same == (stored == verified), { stored == verified });
    let different_lease = revive_holds_home(MajorOpKind::ReviveSandbox, OpExecPhase::Executing,
        (Some(7u64), 8), (Some(9u64), home),
        |stored: u64, verified: u64| -> (same: bool) ensures same == (stored == verified), { stored == verified },
        |_stored: u64, _verified: u64| -> (same: bool) requires false, { true });
    let unstarted = revive_holds_home(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback,
        (Some(7u64), lease), (Some(9u64), home),
        |_stored: u64, _verified: u64| -> (same: bool) requires false, { true },
        |_stored: u64, _verified: u64| -> (same: bool) requires false, { true });
    assert(!different_lease && !unstarted);
    let ghost exact = held == (kind is ReviveSandbox && phase is Executing && lease == 7 && home == 9) && !settled;
    assert(exact); // checks revive_home_rule with home_recovery_client::check_revive_home in home_recovery_cases::only_the_held_executing_revive_uses_its_recorded_home
}


/// The same inputs have one answer.
proof fn revive_holds_home_has_one_answer<L, H, F: FnOnce(L, L) -> bool, G: FnOnce(H, H) -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, lease: (Option<L>, L), home: (Option<H>, H), same_lease: F, same_home: G, one: bool, other: bool,
)
    requires
        revive_home_comparisons_one_answer(kind, phase, lease, home, same_lease, same_home),
        revive_home_rule(kind, phase, lease, home, same_lease, same_home, one),
        revive_home_rule(kind, phase, lease, home, same_lease, same_home, other),
    ensures
        one == other,
{
}

pub fn check_observed_home_recovery(home: &str)
    requires home@.len() > 0,
{
    let readable = observed_home_recovery(home, Some(Ok::<&str, u8>(home)), 4, 4, None);
    let unreadable = observed_home_recovery(home, Some(Err::<&str, u8>(7)), 4, 4, None);
    let missing = observed_home_recovery::<u8>(home, None, 4, 4, None);
    assert(readable && !unreadable && !missing); // checks observed_home_recovery_result with home_recovery_client::check_observed_home_recovery in home_recovery_cases::home_recovery_refuses_unreadable_or_missing_attachment
}

pub fn check_home_quiescence() {
    let missing = home_quiescence(None, 3u8);
    let stopped = home_quiescence(Some((Ok(()), true)), 3u8);
    let running = home_quiescence(Some((Ok(()), false)), 3u8);
    let invalid = home_quiescence(Some((Err(7u8), true)), 3u8);
    assert(missing == Ok(()) && stopped == Ok(()) && running == Err(3u8) && invalid == Err(7u8)); // checks home_quiescence_result with home_recovery_client::check_home_quiescence in home_recovery_cases::quiescence_keeps_the_original_record_error
}

pub fn check_received_home_claim(name: &str, uid: &str, version: &str, sandbox: &str)
    requires name@.len() > 0, uid@.len() > 0, version@.len() > 0, sandbox@.len() > 0,
{
    let ok = Ok::<(), u8>(());
    let invalid = Err::<(), u8>(7);
    let view = Some(Some((9u8, name, uid, version, sandbox)));
    let absent = received_home_claim::<u8, u8>(None, None, None);
    let bad_receipt = received_home_claim(Some(&invalid), view, Some(&ok));
    let ask_authority = received_home_claim::<u8, u8>(Some(&ok), None, None);
    let no_authority = received_home_claim::<u8, u8>(Some(&ok), Some(None), None);
    let ask_request = received_home_claim(Some(&ok), view, None);
    let bad_request = received_home_claim(Some(&ok), view, Some(&invalid));
    let accepted = received_home_claim(Some(&ok), view, Some(&ok));
    assert(absent is Refused && bad_receipt is Refused && ask_authority is ReadAuthority && no_authority is Refused && ask_request == ReceivedHomeClaim::ReadRequest(9u8) && bad_request is Refused && accepted == ReceivedHomeClaim::Accepted(9u8)); // checks received_home_claim_result with home_recovery_client::check_received_home_claim in home_recovery_cases::detached_claim_requires_both_validations_before_its_four_names
}


pub fn check_retained_home_attachment() {
    let retained = retained_home_attachment(false, Some(7u8));
    let released = retained_home_attachment(true, Some(7u8));
    let absent = retained_home_attachment::<u8>(false, None);
    assert(retained == Some(7u8) && released is None && absent is None); // checks retained_home_attachment_result with home_recovery_client::check_retained_home_attachment in home_recovery_cases::an_attachment_requires_a_receipt_and_unreleased_home
}

} // verus!
