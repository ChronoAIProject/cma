use cma_core_store::create_rollback::home_dispatch_rules::HomeDispatch;
use cma_core_store::create_rollback::rollback_home_rules::{
    detached_rollback_matches, held_document, one_detached_comparison, one_receipt_comparison, one_rollback_marker, rollback_authority_route, rollback_home_custody, rollback_marker_matches,
    rollback_original_matches, rollback_reads_original, settled_rollback, AuthorityRoute, CreateRollbackState, DetachedRollbackHome,
    RollbackHomeCustody, StoredDocument, StoredHome,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;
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

    pub fn a_detached_home_is_kept<A: Copy, R: Copy, F: Copy + FnOnce(A, A) -> bool, G: Copy + FnOnce(R, R) -> bool>(
        own: A, stranger: A, expected: A, held: R, changed: R, receipt: R, same_authority: F, same_receipt: G,
    )
        requires
            one_detached_comparison(own, expected, None::<u8>, Some(DetachedRollbackHome { released: false, has_native_pool: false, receipt: Some(held) }), receipt, same_authority, same_receipt),
            one_detached_comparison(own, expected, None::<u8>, Some(DetachedRollbackHome { released: false, has_native_pool: false, receipt: Some(changed) }), receipt, same_authority, same_receipt),
            one_detached_comparison(stranger, expected, None::<u8>, Some(DetachedRollbackHome { released: false, has_native_pool: false, receipt: Some(held) }), receipt, same_authority, same_receipt),
            same_authority.ensures((own, expected), true), same_authority.ensures((stranger, expected), false),
            same_receipt.ensures((held, receipt), true), same_receipt.ensures((changed, receipt), false),
    {
        let unread_authority = |stored: A, expected: A| -> (same: bool) requires false, { true };
        let unread_receipt = |held: R, receipt: R| -> (same: bool) requires false, { true };
        let home = DetachedRollbackHome { released: false, has_native_pool: false, receipt: Some(held) };
        let kept = detached_rollback_matches(own, expected, None::<u8>, Some(home), receipt, same_authority, same_receipt);
        let replaced = detached_rollback_matches(own, expected, None::<u8>, Some(DetachedRollbackHome { receipt: Some(changed), ..home }), receipt, same_authority, same_receipt);
        let foreign = detached_rollback_matches(stranger, expected, None::<u8>, Some(home), receipt, same_authority, same_receipt);
        let requested = detached_rollback_matches(own, expected, Some(1u8), Some(home), receipt, unread_authority, unread_receipt);
        let released = detached_rollback_matches(own, expected, None::<u8>, Some(DetachedRollbackHome { released: true, ..home }), receipt, unread_authority, unread_receipt);
        let pooled = detached_rollback_matches(own, expected, None::<u8>, Some(DetachedRollbackHome { has_native_pool: true, ..home }), receipt, unread_authority, unread_receipt);
        let unreceipted = detached_rollback_matches(own, expected, None::<u8>, Some(DetachedRollbackHome { receipt: None, ..home }), receipt, unread_authority, unread_receipt);
        let missing = detached_rollback_matches(own, expected, None::<u8>, None, receipt, unread_authority, unread_receipt);
        assert(kept && !replaced && !foreign && !requested && !released && !pooled && !unreceipted && !missing); // checks detached_rollback_rule with rollback_home_client::a_detached_home_is_kept in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_recorded_answer_is_the_receipt<A: Copy, R: Copy, F: Copy + FnOnce(A, R) -> bool>(answer: A, own: R, foreign: R, same_receipt: F)
        requires
            one_receipt_comparison(Some(HomeDispatch::Accepted(answer)), Some(own), same_receipt), same_receipt.ensures((answer, own), true),
            one_receipt_comparison(Some(HomeDispatch::Accepted(answer)), Some(foreign), same_receipt), same_receipt.ensures((answer, foreign), false),
    {
        let unread = |answer: A, held: R| -> (same: bool) requires false, { true };
        let unproven = rollback_original_matches(None::<HomeDispatch<A>>, None::<R>, unread);
        let bound = rollback_original_matches(Some(HomeDispatch::<A>::First), Some(foreign), unread);
        let waiting = rollback_original_matches(Some(HomeDispatch::<A>::Observe), None::<R>, unread);
        let lost = rollback_original_matches(Some(HomeDispatch::Accepted(answer)), None::<R>, unread);
        let answered = rollback_original_matches(Some(HomeDispatch::Accepted(answer)), Some(own), same_receipt);
        let changed = rollback_original_matches(Some(HomeDispatch::Accepted(answer)), Some(foreign), same_receipt);
        assert(!unproven && bound && waiting && !lost && answered && !changed); // checks rollback_original_rule with rollback_home_client::a_recorded_answer_is_the_receipt in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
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

    pub fn a_pending_home_has_its_marker<D: Copy, F: Copy + Fn(D, D) -> bool>(old: D, tagged: D, stranger: D, plain: D, single: D, same: F)
        requires
            one_rollback_marker(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(old), Some((plain, single)), same), same.ensures((old, plain), true),
            one_rollback_marker(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(tagged), Some((plain, single)), same),
            same.ensures((tagged, plain), false), same.ensures((tagged, single), true),
            one_rollback_marker(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(stranger), Some((plain, single)), same),
            same.ensures((stranger, plain), false), same.ensures((stranger, single), false),
    {
        let forms = Some((plain, single));
        let unread = |stored: D, form: D| -> (same: bool) requires false, { true };
        let historical = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(old), forms, same);
        let sent = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(tagged), forms, same);
        let foreign = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(stranger), forms, same);
        let unsent = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Missing, forms, unread);
        let malformed = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Other, forms, unread);
        let released = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: false }, StoredDocument::Document(old), forms, unread);
        let stray = rollback_marker_matches(RollbackHomeCustody::Missing, StoredDocument::Document(old), None, unread);
        let empty = rollback_marker_matches(RollbackHomeCustody::Missing, StoredDocument::<D>::Missing, None, unread);
        let bound = rollback_marker_matches(RollbackHomeCustody::Bound, StoredDocument::<D>::Other, None, unread);
        assert(historical && sent && !foreign && !unsent && !malformed && !released && !stray && empty && bound); // checks rollback_marker_rule with rollback_home_client::a_pending_home_has_its_marker in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn only_an_open_create_goes_on() {
        let open = settled_rollback(CreateRollbackState::Continue);
        let gone = settled_rollback(CreateRollbackState::Superseded);
        let stale = settled_rollback(CreateRollbackState::StaleFence);
        let replayed = settled_rollback(CreateRollbackState::Replayed);
        assert(open is None && gone == Some(Confirmed::<()>::Superseded) && stale == Some(Confirmed::<()>::StaleFence) && replayed == Some(Confirmed::Replayed(()))); // checks settled_rollback_rule with rollback_home_client::only_an_open_create_goes_on in rollback_home::only_an_open_create_goes_on
    }

    #[allow(unused_imports)]
    use cma_core_store::create_rollback::rollback_home_rules::*;

    /// The same inputs have one answer.
    proof fn detached_rollback_matches_has_one_answer<A, M, R, Call5: FnOnce(A, A) -> bool, Call6: FnOnce(R, R) -> bool>(
        stored: A, expected: A, request: Option<M>, home: Option<DetachedRollbackHome<R>>, receipt: R, same_authority: Call5, same_receipt: Call6, one: bool, other: bool,
    )
        requires
            one_detached_comparison(stored, expected, request, home, receipt, same_authority, same_receipt),
            detached_rollback_rule(stored, expected, request, home, receipt, same_authority, same_receipt, one),
            detached_rollback_rule(stored, expected, request, home, receipt, same_authority, same_receipt, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn rollback_original_matches_has_one_answer<A, R, Call2: FnOnce(A, R) -> bool>(
        original: Option<HomeDispatch<A>>, receipt: Option<R>, same_receipt: Call2, one: bool, other: bool,
    )
        requires
            one_receipt_comparison(original, receipt, same_receipt),
            rollback_original_rule(original, receipt, same_receipt, one),
            rollback_original_rule(original, receipt, same_receipt, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn rollback_marker_matches_has_one_answer<D: Copy, Call3: Fn(D, D) -> bool>(
        custody: RollbackHomeCustody, observed: StoredDocument<D>, expected: Option<(D, D)>, same: Call3, one: bool, other: bool,
    )
        requires
            one_rollback_marker(custody, observed, expected, same),
            rollback_marker_rule(custody, observed, expected, same, one),
            rollback_marker_rule(custody, observed, expected, same, other),
        ensures
            one == other,
    {
    }
}

verus! {
    pub fn only_a_stored_document_is_held(stored: u64) {
        let held = held_document(StoredDocument::Document(stored));
        let missing = held_document(StoredDocument::<u64>::Missing);
        let other = held_document(StoredDocument::<u64>::Other);
        let ghost exact = held == Some(stored) && missing is None && other is None;
        assert(exact); // checks held_document_rule with rollback_home_client::only_a_stored_document_is_held in retained_agents::only_a_stored_lease_names_the_fence_of_a_child
    }
}
