use cma_core_store::create_progress::cold_allocation_rules::{
    allocation_is_read, claim_absence, claim_finality, claim_guard_is_read, claim_is_absent, cleanup_is_own,
    cold_allocation, debt_origin_is_valid, first_send_is_open, one_absent_uid, one_comparison, one_late, send_is_recorded, unbound_route, ClaimFinality,
    ClaimPost, CleanupOwner, ColdAllocation, GuardSettlement, StoredMarker, UnboundRoute,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use cma_core_store::create_progress::cold_allocation_rules::own_dispatch;
use cma_core_store::create_rollback::create_allocation_dispatch::rules::ColdDispatchRefusal;
use vstd::prelude::*;

verus! {
    pub fn only_a_foreign_operation_has_no_dispatch<D: Copy>(dispatch: D) {
        let own = own_dispatch(Ok::<D, ColdDispatchRefusal>(dispatch));
        let foreign = own_dispatch(Err::<D, ColdDispatchRefusal>(ColdDispatchRefusal::Invalid));
        let fence = own_dispatch(Err::<D, ColdDispatchRefusal>(ColdDispatchRefusal::OriginFence));
        let generation = own_dispatch(Err::<D, ColdDispatchRefusal>(ColdDispatchRefusal::RuntimeGeneration));
        assert(own == Ok::<_, ColdDispatchRefusal>(Some(dispatch)) && foreign == Ok::<Option<D>, ColdDispatchRefusal>(None) && fence == Err::<Option<D>, _>(ColdDispatchRefusal::OriginFence) && generation == Err::<Option<D>, _>(ColdDispatchRefusal::RuntimeGeneration)); // checks own_dispatch_rule with cold_allocation_client::only_a_foreign_operation_has_no_dispatch in cold_allocation::a_damaged_create_is_no_foreign_one
    }

    pub fn a_rollback_is_confirmed_on_its_own_path<F: Copy + FnOnce() -> bool>(epoch: u64, read: F, valid: bool)
        requires read.requires(()), one_late(read), read.ensures((), valid),
    {
        let unread = || -> (valid: bool) requires false, { true };
        let executing = unbound_route(OpExecPhase::Executing, epoch, unread);
        let unclaimed = unbound_route(OpExecPhase::FencingRollback, 0, unread);
        let rollback = unbound_route(OpExecPhase::FencingRollback, epoch, read);
        assert(executing is Executing && unclaimed is Refuse && rollback == (if epoch > 0 && valid { UnboundRoute::Rollback } else { UnboundRoute::Refuse })); // checks unbound_route_rule with cold_allocation_client::a_rollback_is_confirmed_on_its_own_path in cold_allocation::a_rollback_is_confirmed_on_its_own_path
    }

    pub fn only_a_claimed_create_reads_its_marker() {
        let own = allocation_is_read(1, OpExecPhase::Executing);
        let unclaimed = allocation_is_read(0, OpExecPhase::Executing);
        let returned = allocation_is_read(1, OpExecPhase::FencingRollback);
        assert(own && !unclaimed && !returned); // checks allocation_read_rule with cold_allocation_client::only_a_claimed_create_reads_its_marker in cold_allocation::only_a_claimed_create_reads_its_marker
    }

    pub fn both_historical_forms_are_recorded<F: Fn(u64, u64) -> bool + Copy>(marker: u64, plain: u64, journaled: u64, same: F)
        requires forall|a: u64, b: u64| same.requires((a, b)),
            forall|a: u64, b: u64, answer: bool| same.ensures((a, b), answer) ==> answer == (a == b),
    {
        let read = cold_allocation(StoredMarker::Document(marker), plain, journaled, same);
        let missing = cold_allocation(StoredMarker::Missing, plain, journaled, same);
        let other = cold_allocation(StoredMarker::Other, plain, journaled, same);
        assert((read is Ok <==> marker == plain || marker == journaled) && (read matches Ok(found) ==> found is Recorded) && (missing matches Ok(found) && found is Undispatched) && other is Err); // checks cold_allocation_rule with cold_allocation_client::both_historical_forms_are_recorded in cold_allocation::both_historical_forms_are_recorded
    }

    pub fn a_first_send_needs_an_open_row() {
        let (open, sent, gone) = (first_send_is_open(Some(ColdAllocation::Undispatched)), first_send_is_open(Some(ColdAllocation::Recorded)), first_send_is_open(None));
        assert(open && !sent && !gone); // checks first_send_rule with cold_allocation_client::a_first_send_needs_an_open_row in cold_allocation::a_row_is_either_open_or_sent
    }

    pub fn a_reconciliation_needs_a_recorded_send() {
        let (open, sent, gone) = (send_is_recorded(Some(ColdAllocation::Undispatched)), send_is_recorded(Some(ColdAllocation::Recorded)), send_is_recorded(None));
        assert(!open && sent && !gone); // checks recorded_send_rule with cold_allocation_client::a_reconciliation_needs_a_recorded_send in cold_allocation::a_row_is_either_open_or_sent
    }

    pub fn a_claim_leaves_a_lease_or_a_debt() {
        let (absent, owed, unread) = (claim_is_absent(false, Some(false)), claim_is_absent(false, Some(true)), claim_is_absent(false, None));
        let (leased, both) = (claim_is_absent(true, None), claim_is_absent(true, Some(false)));
        assert(absent && !owed && !unread && !leased && !both); // checks claim_absent_rule with cold_allocation_client::a_claim_leaves_a_lease_or_a_debt in cold_allocation::a_claim_leaves_a_lease_or_a_debt
    }

    pub fn only_a_create_in_rollback_reads_its_guard() {
        let own = claim_guard_is_read(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
        let executing = claim_guard_is_read(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
        let other = claim_guard_is_read(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        assert(own && !executing && !other); // checks claim_guard_read_rule with cold_allocation_client::only_a_create_in_rollback_reads_its_guard in cold_allocation::only_a_create_in_rollback_reads_its_guard
    }

    pub fn a_missing_answer_proves_nothing_alone<D: Copy, S: Copy + FnOnce(D, D) -> bool>(uid: &str, journaled: D, other: D, same: S)
        requires
            uid@.len() > 0,
            same.requires((journaled, journaled)), one_comparison(same, journaled, journaled), same.ensures((journaled, journaled), true),
            same.requires((other, journaled)), one_comparison(same, other, journaled), same.ensures((other, journaled), false),
    {
        proof { reveal_strlit(""); }
        let unread = |a: D, b: D| -> (same: bool) requires false, { true };
        let unsent = claim_finality(Some(journaled), journaled, same, false, None);
        let plain = claim_finality(Some(other), journaled, same, false, None);
        let older = claim_finality(Some(journaled), journaled, same, true, None);
        let unmarked = claim_finality(None, journaled, unread, false, None);
        let refused = claim_finality(Some(journaled), journaled, unread, false, Some(ClaimPost { refused: Some(true), claim_uid: Some(uid) }));
        let observed = claim_finality(Some(journaled), journaled, unread, true, Some(ClaimPost { refused: Some(false), claim_uid: Some(uid) }));
        let unresolved = claim_finality(Some(journaled), journaled, unread, false, Some(ClaimPost { refused: None, claim_uid: None }));
        let unnamed = claim_finality(Some(journaled), journaled, unread, false, Some(ClaimPost { refused: None, claim_uid: Some("") }));
        assert(unsent is Unsent && plain is Ambiguous && older is Ambiguous && unmarked is Ambiguous && refused is Refused && (observed matches ClaimFinality::Observed { claim_uid } && claim_uid@ == uid@) && unresolved is Ambiguous && unnamed is Ambiguous); // checks claim_finality_rule with cold_allocation_client::a_missing_answer_proves_nothing_alone in cold_allocation::a_missing_answer_proves_nothing_alone
    }

    pub fn an_older_debt_names_this_create(claim: &str, sandbox: &str, other: &str) requires claim@ != other@, sandbox@ != other@ {
        let debt = CleanupOwner { claim_key: claim, sandbox_id: sandbox, is_prepared_refill: false };
        let own = cleanup_is_own(debt, claim, sandbox);
        let other_claim = cleanup_is_own(debt, other, sandbox);
        let other_sandbox = cleanup_is_own(debt, claim, other);
        let refill = cleanup_is_own(CleanupOwner { is_prepared_refill: true, ..debt }, claim, sandbox);
        assert(own && !other_claim && !other_sandbox && !refill); // checks cleanup_owner_rule with cold_allocation_client::an_older_debt_names_this_create in cold_allocation::an_older_debt_names_this_create
    }

    pub fn a_debt_names_its_origin(owner: &str, operation: &str) requires owner@.len() > 0, operation@.len() > 0 {
        proof { reveal_strlit(""); }
        let own = debt_origin_is_valid(owner, operation, 1);
        let ownerless = debt_origin_is_valid("", operation, 1);
        let unnamed = debt_origin_is_valid(owner, "", 1);
        let unfenced = debt_origin_is_valid(owner, operation, 0);
        assert(own && !ownerless && !unnamed && !unfenced); // checks debt_origin_rule with cold_allocation_client::a_debt_names_its_origin in cold_allocation::a_debt_names_its_origin
    }

    pub fn a_settled_cleanup_names_the_claim<E: Copy, F: Copy + FnOnce(E) -> Option<String>>(
        uid: &str, read: F, own: E, foreign: E, empty: E, unproved: E, Ghost(named): Ghost<String>, Ghost(other): Ghost<String>, Ghost(blank): Ghost<String>,
    )
        requires
            uid@.len() > 0, named@ == uid@, other@ != uid@, other@.len() > 0, blank@.len() == 0,
            read.requires((own,)), one_absent_uid(read, own), read.ensures((own,), Some(named)),
            read.requires((foreign,)), one_absent_uid(read, foreign), read.ensures((foreign,), Some(other)),
            read.requires((empty,)), one_absent_uid(read, empty), read.ensures((empty,), Some(blank)),
            read.requires((unproved,)), one_absent_uid(read, unproved), read.ensures((unproved,), None),
    {
        let seen = ClaimFinality::Observed { claim_uid: uid };
        let unread = |evidence: E| -> (absent: Option<String>) requires false, { None };
        let unsent = claim_absence(GuardSettlement::Settled(unproved), ClaimFinality::Unsent, read);
        let refused = claim_absence(GuardSettlement::Settled(unproved), ClaimFinality::Refused, read);
        let same = claim_absence(GuardSettlement::Settled(own), seen, read);
        let other = claim_absence(GuardSettlement::Settled(foreign), seen, read);
        let nothing = claim_absence(GuardSettlement::Settled(unproved), seen, read);
        let some_claim = claim_absence(GuardSettlement::Settled(foreign), ClaimFinality::Ambiguous, read);
        let no_claim = claim_absence(GuardSettlement::Settled(empty), ClaimFinality::Ambiguous, read);
        let unknown = claim_absence(GuardSettlement::Settled(unproved), ClaimFinality::Ambiguous, read);
        let open = claim_absence(GuardSettlement::Pending, ClaimFinality::Unsent, unread);
        let begun = claim_absence(GuardSettlement::ActivatedPending, ClaimFinality::Unsent, unread);
        let displaced = claim_absence(GuardSettlement::NotCurrent, ClaimFinality::Unsent, unread);
        assert(unsent.certified && refused.certified && same.certified && !other.certified && !nothing.certified && some_claim.certified && !no_claim.certified && !unknown.certified && !open.certified && open.notify && !begun.certified && begun.notify && !displaced.certified && !displaced.notify && !same.notify); // checks claim_absence_rule with cold_allocation_client::a_settled_cleanup_names_the_claim in cold_allocation::a_settled_cleanup_names_the_claim
    }

    #[allow(unused_imports)]
    use cma_core_store::create_progress::cold_allocation_rules::*;

    /// The same inputs have one answer.
    proof fn unbound_route_has_one_answer<Call2: FnOnce() -> bool>(
        phase: OpExecPhase, owner_epoch: u64, dispatch_is_valid: Call2, one: UnboundRoute, other: UnboundRoute,
    )
        requires
            phase is FencingRollback && owner_epoch != 0 ==> dispatch_is_valid.requires(()) && one_late(dispatch_is_valid),
            unbound_route_rule(phase, owner_epoch, dispatch_is_valid, one),
            unbound_route_rule(phase, owner_epoch, dispatch_is_valid, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn cold_allocation_has_one_answer<D: Copy, Call3: Fn(D, D) -> bool>(
        stored: StoredMarker<D>, plain: D, journaled: D, same: Call3, one: Result<ColdAllocation, ()>, other: Result<ColdAllocation, ()>,
    )
        requires
            stored matches StoredMarker::Document(marker) ==>
            same.requires((marker, plain)) && same.requires((marker, journaled)),
            single_answer(same),
            cold_allocation_rule(stored, plain, journaled, same, one),
            cold_allocation_rule(stored, plain, journaled, same, other),
        ensures
            one == other,
    {
        if one is Err && other is Err {
            assert(one->Err_0 == other->Err_0);
        }
    }

    /// The same inputs have one answer.
    proof fn claim_finality_has_one_answer<'a, D, Call2: FnOnce(D, D) -> bool>(
        marker: Option<D>, journaled: D, same: Call2, pre_upgrade: bool, post: Option<ClaimPost<'a>>, one: ClaimFinality<&'a str>, other: ClaimFinality<&'a str>,
    )
        requires
            post is None && marker is Some ==> same.requires((marker->0, journaled)) && one_comparison(same, marker->0, journaled),
            claim_finality_rule(marker, journaled, same, pre_upgrade, post, one),
            claim_finality_rule(marker, journaled, same, pre_upgrade, post, other),
        ensures
            match (one, other) {
                (ClaimFinality::Observed { claim_uid: a }, ClaimFinality::Observed { claim_uid: b }) => a@ == b@,
                _ => one == other,
            },
    {
    }

    /// The same inputs have one answer.
    proof fn claim_absence_has_one_answer<E, Call2: FnOnce(E) -> Option<String>>(
        settlement: GuardSettlement<E>, finality: ClaimFinality<&str>, absent_uid: Call2, one: ClaimAbsence, other: ClaimAbsence,
    )
        requires
            settlement matches GuardSettlement::Settled(evidence) ==> absent_uid.requires((evidence,)) && one_absent_uid(absent_uid, evidence),
            claim_absence_rule(settlement, finality, absent_uid, one),
            claim_absence_rule(settlement, finality, absent_uid, other),
        ensures
            one == other,
    {
    }
}
