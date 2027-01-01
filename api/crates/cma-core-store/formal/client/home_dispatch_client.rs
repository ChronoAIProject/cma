use cma_core_store::create_rollback::home_dispatch_rules::{
    home_answer_accepted, home_answer_matches, home_answer_write, home_expiry_window, home_is_unbound,
    home_marker, home_marker_is_sent, home_replay_step, home_request_is_own, home_send_window,
    late_answer_plan, one_comparison, one_home_read, one_marker_form, one_original_sender, original_send_retained, unanswered_home, HomeAnswer, HomeAnswerCustody,
    HomeAnswerWrite, HomeAttachments, HomeMarker, HomeReplayStep, SentHomeRequest,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_core_store::create_rollback::home_dispatch_rules::{failed_answer_accepted, retiring_answer_accepted};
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

    pub fn an_unrecorded_origin_reads_no_home<H: Copy, E: Copy, F: FnOnce() -> Result<(HomeAttachments, H), E>, G: FnOnce() -> Result<(HomeAttachments, H), E>, K: FnOnce() -> Result<(HomeAttachments, H), E>>(
        origin: u64, home: H, free: HomeAttachments, held: HomeAttachments, fault: E, read_free: F, read_held: G, read_fault: K,
    )
        requires
            !free.released && !free.has_receipt && !free.has_native_pool && !free.native_volume, held.released,
            one_home_read(Some(origin), read_free), read_free.ensures((), Ok((free, home))),
            one_home_read(Some(origin), read_held), read_held.ensures((), Ok((held, home))),
            one_home_read(Some(origin), read_fault), read_fault.ensures((), Err(fault)),
    {
        let unknown = unanswered_home(None::<u64>, || -> (read: Result<(HomeAttachments, H), E>) requires false, { Err(fault) });
        let waiting = unanswered_home(Some(origin), read_free);
        let answered = unanswered_home(Some(origin), read_held);
        let broken = unanswered_home(Some(origin), read_fault);
        let ghost exact = unknown == Ok::<Option<H>, E>(None) && waiting == Ok::<Option<H>, E>(Some(home))
            && answered == Ok::<Option<H>, E>(None) && broken == Err::<Option<H>, E>(fault);
        assert(exact); // checks unanswered_home_rule with home_dispatch_client::an_unrecorded_origin_reads_no_home in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn both_markers_name_the_original_sender<D: Copy, F: Copy + Fn(D, D) -> bool>(sent: D, other: D, sender: D, stranger: D, single: D, same: F)
        requires
            one_original_sender(Some(sent), Some(sender), single, same), same.ensures((sent, single), true), same.ensures((sender, single), true),
            one_original_sender(Some(sent), Some(stranger), single, same), same.ensures((stranger, single), false),
            one_original_sender(Some(other), Some(sender), single, same), same.ensures((other, single), false),
    {
        let unread = |stored: D, form: D| -> (same: bool) requires false, { true };
        let both = original_send_retained(Some(sent), Some(sender), single, same);
        let foreign = original_send_retained(Some(sent), Some(stranger), single, same);
        let plain = original_send_retained(Some(other), Some(sender), single, same);
        let unsent = original_send_retained(None, Some(sender), single, unread);
        let unknown = original_send_retained(Some(sent), None, single, unread);
        assert(both && !foreign && !plain && !unsent && !unknown); // checks original_send_rule with home_dispatch_client::both_markers_name_the_original_sender in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn a_marker_has_one_of_two_forms<D: Copy, F: Copy + Fn(D, D) -> bool>(old: D, tagged: D, stranger: D, plain: D, single: D, same: F)
        requires
            one_marker_form(Some(old), plain, single, same), same.ensures((old, plain), true),
            one_marker_form(Some(tagged), plain, single, same), same.ensures((tagged, plain), false), same.ensures((tagged, single), true),
            one_marker_form(Some(stranger), plain, single, same), same.ensures((stranger, plain), false), same.ensures((stranger, single), false),
    {
        let historical = home_marker(Some(old), plain, single, same);
        let sent = home_marker(Some(tagged), plain, single, same);
        let foreign = home_marker(Some(stranger), plain, single, same);
        let missing = home_marker(None, plain, single, |stored: D, form: D| -> (same: bool) requires false, { true });
        assert(historical is Plain && sent is Single && foreign is Foreign && missing is Foreign); // checks home_marker_rule with home_dispatch_client::a_marker_has_one_of_two_forms in home_dispatch::a_later_worker_never_sends_again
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

    pub fn an_answer_repeats_its_request<R: Copy, S: Copy, F: Copy + FnOnce(R, R) -> bool, G: Copy + FnOnce(S, S) -> bool>(
        operation: &str, other: &str, own: R, foreign: R, asked: R, scope: S, stranger: S, same_request: F, same_scope: G,
    )
        requires
            other@ != operation@,
            same_request.requires((own, asked)), one_comparison(same_request, own, asked), same_request.ensures((own, asked), true),
            same_request.requires((foreign, asked)), one_comparison(same_request, foreign, asked), same_request.ensures((foreign, asked), false),
            same_scope.requires((scope, scope)), one_comparison(same_scope, scope, scope), same_scope.ensures((scope, scope), true),
            same_scope.requires((scope, stranger)), one_comparison(same_scope, scope, stranger), same_scope.ensures((scope, stranger), false),
    {
        let unread_request = |answered: R, sent: R| -> (same: bool) requires false, { true };
        let unread_scope = |sent: S, answered: S| -> (same: bool) requires false, { true };
        let answer = HomeAnswer { is_valid: true, operation_id: operation, request: own, has_native_authority: false, provider_scope: scope };
        let sent = SentHomeRequest { operation_id: operation, request: asked, scope: Some(scope) };
        let exact = home_answer_matches(answer, sent, same_request, same_scope);
        let resized = home_answer_matches(HomeAnswer { request: foreign, ..answer }, sent, same_request, unread_scope);
        let moved = home_answer_matches(HomeAnswer { provider_scope: stranger, ..answer }, sent, same_request, same_scope);
        let invalid = home_answer_matches(HomeAnswer { is_valid: false, ..answer }, sent, unread_request, unread_scope);
        let native = home_answer_matches(HomeAnswer { has_native_authority: true, ..answer }, sent, unread_request, unread_scope);
        let renamed = home_answer_matches(HomeAnswer { operation_id: other, ..answer }, sent, unread_request, unread_scope);
        let unscoped = home_answer_matches(answer, SentHomeRequest { scope: None, ..sent }, unread_request, unread_scope);
        assert(exact && !resized && !moved && !invalid && !native && !renamed && !unscoped); // checks home_answer_match_rule with home_dispatch_client::an_answer_repeats_its_request in home_dispatch::an_answer_needs_its_original_request
    }

    pub fn an_answer_has_its_custody_and_request<R: Copy, S: Copy, F: Copy + FnOnce(R, R) -> bool, G: Copy + FnOnce(S, S) -> bool>(
        sandbox: &str, stranger: &str, own: R, foreign: R, asked: R, scope: S, same_request: F, same_scope: G,
    )
        requires
            stranger@ != sandbox@,
            same_request.requires((own, asked)), one_comparison(same_request, own, asked), same_request.ensures((own, asked), true),
            same_request.requires((foreign, asked)), one_comparison(same_request, foreign, asked), same_request.ensures((foreign, asked), false),
            same_scope.requires((scope, scope)), one_comparison(same_scope, scope, scope), same_scope.ensures((scope, scope), true),
    {
        let unread_request = |answered: R, sent: R| -> (same: bool) requires false, { true };
        let unread_scope = |sent: S, answered: S| -> (same: bool) requires false, { true };
        let answer = HomeAnswer { is_valid: true, operation_id: "create", request: own, has_native_authority: false, provider_scope: scope };
        let sent = SentHomeRequest { operation_id: "create", request: asked, scope: Some(scope) };
        let single = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Single), answer, sent, same_request, same_scope);
        let returned = home_answer_accepted(HomeAnswerCustody::Returned { requested_sandbox: sandbox, sandbox }, answer, sent, same_request, same_scope);
        let other = home_answer_accepted(HomeAnswerCustody::Returned { requested_sandbox: sandbox, sandbox }, HomeAnswer { request: foreign, ..answer }, sent, same_request, unread_scope);
        let plain = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Plain), answer, sent, unread_request, unread_scope);
        let misplaced = home_answer_accepted(HomeAnswerCustody::Returned { requested_sandbox: stranger, sandbox }, answer, sent, unread_request, unread_scope);
        let unscoped = home_answer_accepted(HomeAnswerCustody::Recorded(HomeMarker::Single), answer, SentHomeRequest { scope: None, ..sent }, unread_request, unread_scope);
        assert(single && returned && !other && !plain && !misplaced && !unscoped); // checks home_answer_rule with home_dispatch_client::an_answer_has_its_custody_and_request in home_dispatch::a_later_worker_never_sends_again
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

    #[allow(unused_imports)]
    use cma_core_store::create_rollback::home_dispatch_rules::*;

    /// The same inputs have one answer.
    proof fn unanswered_home_has_one_answer<O, H, E, Call1: FnOnce() -> Result<(HomeAttachments, H), E>>(
        origin: Option<O>, read_home: Call1, one: Result<Option<H>, E>, other: Result<Option<H>, E>,
    )
        requires
            one_home_read(origin, read_home),
            unanswered_home_rule(origin, read_home, one),
            unanswered_home_rule(origin, read_home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn original_send_retained_has_one_answer<D: Copy, Call3: Fn(D, D) -> bool>(
        dispatch: Option<D>, origin: Option<D>, single: D, same: Call3, one: bool, other: bool,
    )
        requires
            one_original_sender(dispatch, origin, single, same),
            original_send_rule(dispatch, origin, single, same, one),
            original_send_rule(dispatch, origin, single, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn home_marker_has_one_answer<D: Copy, Call3: Fn(D, D) -> bool>(
        observed: Option<D>, plain: D, single: D, same: Call3, one: HomeMarker, other: HomeMarker,
    )
        requires
            one_marker_form(observed, plain, single, same),
            home_marker_rule(observed, plain, single, same, one),
            home_marker_rule(observed, plain, single, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn home_answer_matches_has_one_answer<R, S, Call2: FnOnce(R, R) -> bool, Call3: FnOnce(S, S) -> bool>(
        answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: Call2, same_scope: Call3, one: bool, other: bool,
    )
        requires
            home_match_answers(answer, sent, same_request, same_scope),
            home_answer_match_rule(answer, sent, same_request, same_scope, one),
            home_answer_match_rule(answer, sent, same_request, same_scope, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn home_answer_accepted_has_one_answer<R, S, Call3: FnOnce(R, R) -> bool, Call4: FnOnce(S, S) -> bool>(
        custody: HomeAnswerCustody<'_>, answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: Call3, same_scope: Call4, one: bool, other: bool,
    )
        requires
            home_acceptance_answers(custody, answer, sent, same_request, same_scope),
            home_answer_rule(custody, answer, sent, same_request, same_scope, one),
            home_answer_rule(custody, answer, sent, same_request, same_scope, other),
        ensures
            one == other,
    {
    }
}
