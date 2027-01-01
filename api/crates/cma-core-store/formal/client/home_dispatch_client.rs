use cma_core_store::create_rollback::home_dispatch_rules::{
    home_answer_accepted, home_answer_matches, home_answer_write, home_expiry_window, home_is_unbound,
    home_marker, home_marker_is_sent, home_replay_step, home_request_is_own, home_send_window,
    late_answer_plan, original_send_retained, unanswered_home, HomeAnswer, HomeAnswerCustody,
    HomeAnswerWrite, HomeAttachments, HomeMarker, HomeReplayStep, SentHomeRequest,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_core_store::create_rollback::home_dispatch_rules::{failed_answer_accepted, retiring_answer_accepted};
use cma_core_store::create_rollback::home_dispatch_rules::{home_answer_match_rule, home_answer_rule, home_marker_rule, original_send_rule, unanswered_home_rule};
use vstd::prelude::*;

verus! {
    pub fn a_request_names_its_own_sandbox(requested: &str, sandbox: &str) {
        let own = home_request_is_own(requested, sandbox);
        assert(own == (requested@ == sandbox@)); // checks home_request_owner_rule with home_dispatch_client::a_request_names_its_own_sandbox in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
    }

    pub fn a_rollback_never_sends() {
        let executing = home_send_window(OpExecPhase::Executing);
        let rollback = home_send_window(OpExecPhase::FencingRollback);
        assert(executing is Some && executing->0@ == "$lt"@ && rollback is None); // checks home_send_window_rule with home_dispatch_client::a_rollback_never_sends in home_dispatch::a_home_request_is_sent_only_before_the_deadline
    }

    pub fn only_a_cold_create_has_an_unanswered_request() {
        let cold = home_expiry_window(MajorOpKind::ProvisionSandbox, false);
        let native = home_expiry_window(MajorOpKind::ProvisionSandbox, true);
        let prepared = home_expiry_window(MajorOpKind::ClaimPreparedSandbox, false);
        assert(cold is Some && cold->0@ == "$gte"@ && native is None && prepared is None); // checks home_expiry_window_rule with home_dispatch_client::only_a_cold_create_has_an_unanswered_request in home_dispatch::a_home_request_is_sent_only_before_the_deadline
    }

    pub fn a_bound_home_waits_for_no_answer() {
        let empty = HomeAttachments { released: false, has_receipt: false, has_native_pool: false, native_volume: false };
        let waiting = home_is_unbound(empty);
        let released = home_is_unbound(HomeAttachments { released: true, ..empty });
        let bound = home_is_unbound(HomeAttachments { has_receipt: true, ..empty });
        let pooled = home_is_unbound(HomeAttachments { has_native_pool: true, ..empty });
        let native = home_is_unbound(HomeAttachments { native_volume: true, ..empty });
        assert(waiting && !released && !bound && !pooled && !native); // checks home_unbound_rule with home_dispatch_client::a_bound_home_waits_for_no_answer in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn an_unrecorded_origin_reads_no_home(home: u64, released: bool, fault: u8) {
        let attachments = HomeAttachments { released, has_receipt: false, has_native_pool: false, native_volume: false };
        let unknown = unanswered_home(None::<u8>, || -> (read: Result<(HomeAttachments, u64), u8>) requires false, { Err(fault) });
        let stored = unanswered_home(Some(1u8), || -> (read: Result<(HomeAttachments, u64), u8>) ensures read == Ok::<(HomeAttachments, u64), u8>((attachments, home)), { Ok((attachments, home)) });
        let broken = unanswered_home(Some(1u8), || -> (read: Result<(HomeAttachments, u64), u8>) ensures read == Err::<(HomeAttachments, u64), u8>(fault), { Err(fault) });
        let ghost exact = unknown == Ok::<Option<u64>, u8>(None) && broken == Err::<Option<u64>, u8>(fault)
            && stored == Ok::<Option<u64>, u8>(if released { None } else { Some(home) });
        assert(exact); // checks unanswered_home_rule with home_dispatch_client::an_unrecorded_origin_reads_no_home in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn both_markers_name_the_original_sender(dispatch: u64, origin: u64) {
        let both = original_send_retained(Some(dispatch), Some(origin), 7u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unsent = original_send_retained(None, Some(origin), 7u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unknown = original_send_retained(Some(dispatch), None, 7u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        assert(both == (dispatch == 7 && origin == 7) && !unsent && !unknown); // checks original_send_rule with home_dispatch_client::both_markers_name_the_original_sender in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn a_marker_has_one_of_two_forms(stored: u64) {
        let marker = home_marker(Some(stored), 1u64, 2u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let missing = home_marker(None, 1u64, 2u64, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let ghost exact = missing is Foreign
            && marker == (if stored == 1 { HomeMarker::Plain } else if stored == 2 { HomeMarker::Single } else { HomeMarker::Foreign });
        assert(exact); // checks home_marker_rule with home_dispatch_client::a_marker_has_one_of_two_forms in home_dispatch::a_later_worker_never_sends_again
    }

    pub fn both_forms_prove_a_request() {
        let plain = home_marker_is_sent(HomeMarker::Plain);
        let single = home_marker_is_sent(HomeMarker::Single);
        let foreign = home_marker_is_sent(HomeMarker::Foreign);
        assert(plain && single && !foreign); // checks home_marker_sent_rule with home_dispatch_client::both_forms_prove_a_request in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
    }

    pub fn a_later_caller_reads_or_observes(answer: u64) {
        let foreign = home_replay_step(HomeMarker::Foreign, Some(answer));
        let waiting = home_replay_step(HomeMarker::Single, None::<u64>);
        let historical = home_replay_step(HomeMarker::Plain, None::<u64>);
        let answered = home_replay_step(HomeMarker::Single, Some(answer));
        let legacy = home_replay_step(HomeMarker::Plain, Some(answer));
        let ghost exact = foreign is Refuse && waiting is Observe && historical is Observe
            && answered == HomeReplayStep::ReadAnswer(answer) && legacy == HomeReplayStep::ReadAnswer(answer);
        assert(exact); // checks home_replay_rule with home_dispatch_client::a_later_caller_reads_or_observes in home_dispatch::a_later_worker_never_sends_again
    }

    pub fn an_answer_repeats_its_request(answer: HomeAnswer<'_, u64, u64>, sent: SentHomeRequest<'_, u64, u64>) {
        let matches = home_answer_matches(answer, sent, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let ghost exact = matches == (answer.is_valid && !answer.has_native_authority
            && answer.operation_id@ == sent.operation_id@ && answer.request == sent.request
            && sent.scope == Some(answer.provider_scope));
        assert(exact); // checks home_answer_match_rule with home_dispatch_client::an_answer_repeats_its_request in home_dispatch::an_answer_needs_its_original_request
    }

    pub fn an_answer_has_its_custody_and_request(requested_sandbox: &str, sandbox: &str, request: u64, scope: u64) {
        let answer = HomeAnswer { is_valid: true, operation_id: "create", request, has_native_authority: false, provider_scope: scope };
        let sent = SentHomeRequest { operation_id: "create", request, scope: Some(scope) };
        let single = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Single), answer, sent, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let plain = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Plain), answer, sent, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let returned = home_answer_accepted(HomeAnswerCustody::Returned { requested_sandbox, sandbox }, answer, sent, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unscoped = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Single), answer, SentHomeRequest { scope: None, ..sent }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let ghost exact = single && !plain && !unscoped && returned == (requested_sandbox@ == sandbox@);
        assert(exact); // checks home_answer_rule with home_dispatch_client::an_answer_has_its_custody_and_request in home_dispatch::a_later_worker_never_sends_again
    }

    pub fn a_late_answer_keeps_the_fence_that_sent_it(origin: i64, taken: i64) {
        let plan = late_answer_plan(origin);
        let ghost failed = failed_answer_accepted(plan, taken, Some(origin), taken)
            && (failed_answer_accepted(plan, taken, Some(taken), taken) == (taken == origin))
            && (failed_answer_accepted(plan, taken, None, taken) == (taken == origin))
            && (failed_answer_accepted(plan, origin, Some(origin), taken) == (taken == origin));
        let ghost retiring = !retiring_answer_accepted(plan, Some(origin), taken)
            && (retiring_answer_accepted(plan, Some(taken), origin) == (taken > origin))
            && (retiring_answer_accepted(plan, None, taken) == (taken > origin));
        let ghost exact = failed && retiring;
        assert(exact); // checks late_answer_plan_rule with home_dispatch_client::a_late_answer_keeps_the_fence_that_sent_it in home_dispatch::a_late_answer_needs_the_fence_that_sent_it
    }

    pub fn a_second_answer_conflicts_under_the_same_custody() {
        let written = home_answer_write(true, false);
        let held = home_answer_write(false, true);
        let lost = home_answer_write(false, false);
        assert(written is Applied && held is Conflict && lost is Superseded); // checks home_answer_write_rule with home_dispatch_client::a_second_answer_conflicts_under_the_same_custody in home_dispatch::a_refused_answer_conflicts_only_under_its_custody
    }

    proof fn unanswered_home_has_one_answer<O, H, E, F: FnOnce() -> Result<(HomeAttachments, H), E>>(
        origin: Option<O>, read_home: F,
        one: Result<Option<H>, E>, other: Result<Option<H>, E>,
    )
        requires
            origin is Some ==> cma_core_store::rules::answers_one_result(read_home),
            unanswered_home_rule(origin, read_home, one),
            unanswered_home_rule(origin, read_home, other),
        ensures
            one == other,
    {
    }

    proof fn original_send_retained_has_one_answer<D, F: Fn(D, D) -> bool>(
        dispatch: Option<D>, origin: Option<D>, single: D, same: F,
        one: bool, other: bool,
    )
        requires
            dispatch matches Some(stored) ==> cma_core_store::rules::answers_one_result_for(same, stored, single),
            origin matches Some(stored) ==> cma_core_store::rules::answers_one_result_for(same, stored, single),
            original_send_rule(dispatch, origin, single, same, one),
            original_send_rule(dispatch, origin, single, same, other),
        ensures
            one == other,
    {
    }

    proof fn home_marker_has_one_answer<D, F: Fn(D, D) -> bool>(
        observed: Option<D>, plain: D, single: D, same: F,
        one: HomeMarker, other: HomeMarker,
    )
        requires
            observed matches Some(stored) ==> cma_core_store::rules::answers_one_result_for(same, stored, plain) && cma_core_store::rules::answers_one_result_for(same, stored, single),
            home_marker_rule(observed, plain, single, same, one),
            home_marker_rule(observed, plain, single, same, other),
        ensures
            one == other,
    {
    }

    proof fn home_answer_matches_has_one_answer<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
        answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: F, same_scope: G,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same_request, answer.request, sent.request),
            sent.scope matches Some(scope) ==> cma_core_store::rules::answers_one_result_for(same_scope, scope, answer.provider_scope),
            home_answer_match_rule(answer, sent, same_request, same_scope, one),
            home_answer_match_rule(answer, sent, same_request, same_scope, other),
        ensures
            one == other,
    {
    }

    proof fn home_answer_accepted_has_one_answer<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
        custody: HomeAnswerCustody<'_>, answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: F, same_scope: G,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same_request, answer.request, sent.request),
            sent.scope matches Some(scope) ==> cma_core_store::rules::answers_one_result_for(same_scope, scope, answer.provider_scope),
            home_answer_rule(custody, answer, sent, same_request, same_scope, one),
            home_answer_rule(custody, answer, sent, same_request, same_scope, other),
        ensures
            one == other,
    {
    }
}
