use cma_core_store::create_progress::cold_allocation_rules::{
    allocation_is_read, claim_absence, claim_finality, claim_guard_is_read, claim_is_absent, cleanup_is_own,
    cold_allocation, debt_origin_is_valid, first_send_is_open, send_is_recorded, unbound_route, ClaimFinality,
    ClaimPost, CleanupOwner, ColdAllocation, GuardSettlement, StoredMarker, UnboundRoute,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use cma_core_store::create_progress::cold_allocation_rules::{ClaimAbsence, claim_absence_rule, claim_finality_rule, unbound_route_rule};
use vstd::prelude::*;

verus! {
    pub fn a_rollback_is_confirmed_on_its_own_path(epoch: u64, valid: bool) {
        let unread = || -> (valid: bool) requires false, { true };
        let executing = unbound_route(OpExecPhase::Executing, epoch, unread);
        let rollback = unbound_route(OpExecPhase::FencingRollback, epoch, || -> (read: bool) ensures read == valid, { valid });
        assert(executing is Executing && rollback == (if epoch > 0 && valid { UnboundRoute::Rollback } else { UnboundRoute::Refuse })); // checks unbound_route_rule with cold_allocation_client::a_rollback_is_confirmed_on_its_own_path in cold_allocation::a_rollback_is_confirmed_on_its_own_path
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

    pub fn a_missing_answer_proves_nothing_alone(uid: &str) requires uid@.len() > 0 {
        proof { reveal_strlit(""); }
        let equal = |a: u64, b: u64| -> (same: bool) ensures same == (a == b), { a == b };
        let unsent = claim_finality(Some(2u64), 2, equal, false, None);
        let plain = claim_finality(Some(1u64), 2, equal, false, None);
        let older = claim_finality(Some(2u64), 2, equal, true, None);
        let unmarked = claim_finality(None, 2u64, equal, false, None);
        let refused = claim_finality(Some(2u64), 2, equal, false, Some(ClaimPost { refused: Some(true), claim_uid: Some(uid) }));
        let observed = claim_finality(Some(2u64), 2, equal, true, Some(ClaimPost { refused: Some(false), claim_uid: Some(uid) }));
        let unresolved = claim_finality(Some(2u64), 2, equal, false, Some(ClaimPost { refused: None, claim_uid: None }));
        let unnamed = claim_finality(Some(2u64), 2, equal, false, Some(ClaimPost { refused: None, claim_uid: Some("") }));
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

    pub fn a_settled_cleanup_names_the_claim<F: Fn(u64) -> Option<String> + Copy>(uid: &str, read: F, own: u64, foreign: u64, empty: u64, unproved: u64)
        requires uid@.len() > 0, forall|evidence: u64| read.requires((evidence,)),
            forall|found: Option<String>| read.ensures((own,), found) ==> (found matches Some(absent) && absent@ == uid@),
            forall|found: Option<String>| read.ensures((foreign,), found) ==> (found matches Some(absent) && absent@ != uid@ && absent@.len() > 0),
            forall|found: Option<String>| read.ensures((empty,), found) ==> (found matches Some(absent) && absent@.len() == 0),
            forall|found: Option<String>| read.ensures((unproved,), found) ==> found is None,
            cma_core_store::rules::answers_one_result_text_to(read, foreign),
            cma_core_store::rules::answers_one_result_text_to(read, empty),
    {
        let seen = ClaimFinality::Observed { claim_uid: uid };
        let unread = |evidence: u64| -> (absent: Option<String>) requires false, { None };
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

    proof fn unbound_route_has_one_answer<F: FnOnce() -> bool>(
        phase: OpExecPhase, owner_epoch: u64, dispatch_is_valid: F,
        one: UnboundRoute, other: UnboundRoute,
    )
        requires
            phase is FencingRollback && owner_epoch != 0 ==> cma_core_store::rules::answers_one_result(dispatch_is_valid),
            unbound_route_rule(phase, owner_epoch, dispatch_is_valid, one),
            unbound_route_rule(phase, owner_epoch, dispatch_is_valid, other),
        ensures
            one == other,
    {
    }

    proof fn claim_finality_has_one_answer<D, F: FnOnce(D, D) -> bool>(
        marker: Option<D>, journaled: D, same: F, pre_upgrade: bool, post: Option<ClaimPost<'_>>,
        one: ClaimFinality<&str>, other: ClaimFinality<&str>,
    )
        requires
            marker matches Some(stored) ==> cma_core_store::rules::answers_one_result_for(same, stored, journaled),
            claim_finality_rule(marker, journaled, same, pre_upgrade, post, one),
            claim_finality_rule(marker, journaled, same, pre_upgrade, post, other),
        ensures
            one matches ClaimFinality::Observed { claim_uid } ==> (other matches ClaimFinality::Observed { claim_uid: again } && claim_uid@ == again@),
            other is Observed ==> one is Observed,
            !(one is Observed) ==> one == other,
    {
    }

    proof fn claim_absence_has_one_answer<E, F: FnOnce(E) -> Option<String>>(
        settlement: GuardSettlement<E>, finality: ClaimFinality<&str>, absent_uid: F,
        one: ClaimAbsence, other: ClaimAbsence,
    )
        requires
            settlement matches GuardSettlement::Settled(evidence) ==> cma_core_store::rules::answers_one_result_text_to(absent_uid, evidence),
            claim_absence_rule(settlement, finality, absent_uid, one),
            claim_absence_rule(settlement, finality, absent_uid, other),
        ensures
            one == other,
    {
    }
}
