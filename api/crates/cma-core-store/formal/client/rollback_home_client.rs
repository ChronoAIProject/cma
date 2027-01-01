use cma_core_store::create_rollback::home_dispatch_rules::HomeDispatch;
use cma_core_store::create_rollback::rollback_home_rules::{
    detached_rollback_matches, rollback_authority_route, rollback_home_custody, rollback_marker_matches,
    rollback_original_matches, rollback_reads_original, AuthorityRoute, DetachedRollbackHome,
    RollbackHomeCustody, StoredDocument, StoredHome,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_core_store::create_rollback::rollback_home_rules::{detached_rollback_rule, rollback_marker_rule, rollback_original_rule};
use vstd::prelude::*;

verus! {
    pub fn both_sides_hold_the_authority(stored: u64, expected: u8) {
        let ordinary = rollback_authority_route(StoredDocument::<u64>::Missing, None::<u8>);
        let compared = rollback_authority_route(StoredDocument::Document(stored), Some(expected));
        let unexpected = rollback_authority_route(StoredDocument::Document(stored), None::<u8>);
        let lost = rollback_authority_route(StoredDocument::<u64>::Missing, Some(expected));
        let malformed = rollback_authority_route(StoredDocument::<u64>::Other, Some(expected));
        let ghost exact = ordinary == Some(AuthorityRoute::<u64, u8>::Ordinary) && compared == Some(AuthorityRoute::Compare { stored, expected })
            && unexpected is None && lost is None && malformed is None;
        assert(exact); // checks rollback_authority_rule with rollback_home_client::both_sides_hold_the_authority in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_detached_home_is_kept(stored: u64, held: u64) {
        let home = DetachedRollbackHome { released: false, has_native_pool: false, receipt: Some(held) };
        let kept = detached_rollback_matches(stored, 5u64, None::<u8>, Some(home), 9u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let requested = detached_rollback_matches(stored, 5u64, Some(1u8), Some(home), 9u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let released = detached_rollback_matches(stored, 5u64, None::<u8>, Some(DetachedRollbackHome { released: true, ..home }), 9u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unreceipted = detached_rollback_matches(stored, 5u64, None::<u8>, Some(DetachedRollbackHome { receipt: None, ..home }), 9u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let missing = detached_rollback_matches(stored, 5u64, None::<u8>, None, 9u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right }, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        assert(kept == (stored == 5 && held == 9) && !requested && !released && !unreceipted && !missing); // checks detached_rollback_rule with rollback_home_client::a_detached_home_is_kept in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_recorded_answer_is_the_receipt(answer: u64, held: u64) {
        let unproven = rollback_original_matches(None::<HomeDispatch<u64>>, None::<u64>, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let bound = rollback_original_matches(Some(HomeDispatch::<u64>::First), Some(held), |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let waiting = rollback_original_matches(Some(HomeDispatch::<u64>::Observe), None::<u64>, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let lost = rollback_original_matches(Some(HomeDispatch::Accepted(answer)), None::<u64>, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let answered = rollback_original_matches(Some(HomeDispatch::Accepted(answer)), Some(held), |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        assert(!unproven && bound && waiting && !lost && answered == (answer == held)); // checks rollback_original_rule with rollback_home_client::a_recorded_answer_is_the_receipt in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn only_a_cold_create_reads_its_request() {
        let cold = rollback_reads_original(MajorOpKind::ProvisionSandbox, RollbackHomeCustody::Unbound { pending: true });
        let released = rollback_reads_original(MajorOpKind::ProvisionSandbox, RollbackHomeCustody::Unbound { pending: false });
        let bound = rollback_reads_original(MajorOpKind::ProvisionSandbox, RollbackHomeCustody::Bound);
        let prepared = rollback_reads_original(MajorOpKind::ClaimPreparedSandbox, RollbackHomeCustody::Unbound { pending: true });
        assert(cold && !released && !bound && !prepared); // checks rollback_reads_original_rule with rollback_home_client::only_a_cold_create_reads_its_request in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn an_attached_home_is_bound() {
        let empty = StoredHome { released: false, has_receipt: false, has_native_pool: false };
        let missing = rollback_home_custody(None, Some(false));
        let waiting = rollback_home_custody(Some(empty), Some(false));
        let released = rollback_home_custody(Some(StoredHome { released: true, ..empty }), Some(false));
        let bound = rollback_home_custody(Some(StoredHome { has_receipt: true, ..empty }), Some(false));
        let pooled = rollback_home_custody(Some(StoredHome { has_native_pool: true, ..empty }), None);
        let ended = rollback_home_custody(Some(empty), Some(true));
        let homeless = rollback_home_custody(Some(empty), None);
        let ghost exact = missing is Missing && waiting == (RollbackHomeCustody::Unbound { pending: true }) && released is Bound && bound is Bound && pooled is Bound
            && ended == (RollbackHomeCustody::Unbound { pending: false }) && homeless == ended;
        assert(exact); // checks rollback_custody_rule with rollback_home_client::an_attached_home_is_bound in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_pending_home_has_its_marker(marker: u64) {
        let forms = Some((1u64, 2u64));
        let pending = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(marker), forms, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unsent = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Missing, forms, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let malformed = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Other, forms, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let released = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: false }, StoredDocument::Document(marker), forms, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let stray = rollback_marker_matches(RollbackHomeCustody::Missing, StoredDocument::Document(marker), None, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let empty = rollback_marker_matches(RollbackHomeCustody::Missing, StoredDocument::<u64>::Missing, None, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let bound = rollback_marker_matches(RollbackHomeCustody::Bound, StoredDocument::<u64>::Other, None, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        assert(pending == (marker == 1 || marker == 2) && !unsent && !malformed && !released && !stray && empty && bound); // checks rollback_marker_rule with rollback_home_client::a_pending_home_has_its_marker in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    proof fn detached_rollback_matches_has_one_answer<A, M, R, F: FnOnce(A, A) -> bool, G: FnOnce(R, R) -> bool>(
        stored: A, expected: A, request: Option<M>, home: Option<DetachedRollbackHome<R>>, receipt: R, same_authority: F, same_receipt: G,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same_authority, stored, expected),
            home matches Some(failed) ==> failed.receipt matches Some(held) ==> cma_core_store::rules::answers_one_result_for(same_receipt, held, receipt),
            detached_rollback_rule(stored, expected, request, home, receipt, same_authority, same_receipt, one),
            detached_rollback_rule(stored, expected, request, home, receipt, same_authority, same_receipt, other),
        ensures
            one == other,
    {
    }

    proof fn rollback_original_matches_has_one_answer<A, R, F: FnOnce(A, R) -> bool>(
        original: Option<HomeDispatch<A>>, receipt: Option<R>, same_receipt: F,
        one: bool, other: bool,
    )
        requires
            original matches Some(HomeDispatch::Accepted(answer)) ==> receipt matches Some(held) ==> cma_core_store::rules::answers_one_result_for(same_receipt, answer, held),
            rollback_original_rule(original, receipt, same_receipt, one),
            rollback_original_rule(original, receipt, same_receipt, other),
        ensures
            one == other,
    {
    }

    proof fn rollback_marker_matches_has_one_answer<D, F: Fn(D, D) -> bool>(
        custody: RollbackHomeCustody, observed: StoredDocument<D>, expected: Option<(D, D)>, same: F,
        one: bool, other: bool,
    )
        requires
            observed matches StoredDocument::Document(marker) ==> expected matches Some((plain, single)) ==> cma_core_store::rules::answers_one_result_for(same, marker, plain) && cma_core_store::rules::answers_one_result_for(same, marker, single),
            rollback_marker_rule(custody, observed, expected, same, one),
            rollback_marker_rule(custody, observed, expected, same, other),
        ensures
            one == other,
    {
    }
}
