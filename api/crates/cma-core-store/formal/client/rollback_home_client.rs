use cma_core_store::create_rollback::rollback_home_rules::{
    detached_rollback_matches, rollback_authority_route, rollback_home_custody,
    rollback_marker_matches, rollback_original_matches, rollback_reads_original, AuthorityRoute,
    DetachedRollbackHome, RollbackHomeCustody, RollbackMarker, RollbackOriginal, StoredAuthority,
    StoredHome,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    pub fn both_sides_hold_the_authority() {
        let ordinary = rollback_authority_route(StoredAuthority::Missing, false);
        let compared = rollback_authority_route(StoredAuthority::Document, true);
        let unexpected = rollback_authority_route(StoredAuthority::Document, false);
        let lost = rollback_authority_route(StoredAuthority::Missing, true);
        let malformed = rollback_authority_route(StoredAuthority::Other, true);
        assert(ordinary == Some(AuthorityRoute::Ordinary) && compared == Some(AuthorityRoute::Compare) && unexpected is None && lost is None && malformed is None); // checks rollback_authority_rule with rollback_home_client::both_sides_hold_the_authority in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_detached_home_is_kept() {
        let home = DetachedRollbackHome { released: false, has_native_pool: false, receipt_matches: true };
        let kept = detached_rollback_matches(true, false, Some(home));
        let foreign = detached_rollback_matches(false, false, Some(home));
        let requested = detached_rollback_matches(true, true, Some(home));
        let released = detached_rollback_matches(true, false, Some(DetachedRollbackHome { released: true, ..home }));
        let missing = detached_rollback_matches(true, false, None);
        assert(kept && !foreign && !requested && !released && !missing); // checks detached_rollback_rule with rollback_home_client::a_detached_home_is_kept in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_recorded_answer_is_the_receipt() {
        let unproven = rollback_original_matches(RollbackOriginal::Unproven, false);
        let bound = rollback_original_matches(RollbackOriginal::Unproven, true);
        let waiting = rollback_original_matches(RollbackOriginal::Unanswered, false);
        let other = rollback_original_matches(RollbackOriginal::Answered { receipt_matches: false }, true);
        let exact = rollback_original_matches(RollbackOriginal::Answered { receipt_matches: true }, true);
        assert(!unproven && bound && waiting && !other && exact); // checks rollback_original_rule with rollback_home_client::a_recorded_answer_is_the_receipt in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn only_a_cold_create_reads_its_request() {
        let cold = rollback_reads_original(MajorOpKind::ProvisionSandbox, true);
        let released = rollback_reads_original(MajorOpKind::ProvisionSandbox, false);
        let prepared = rollback_reads_original(MajorOpKind::ClaimPreparedSandbox, true);
        assert(cold && !released && !prepared); // checks rollback_reads_original_rule with rollback_home_client::only_a_cold_create_reads_its_request in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn an_attached_home_is_bound() {
        let empty = StoredHome { released: false, has_receipt: false, has_native_pool: false };
        let missing = rollback_home_custody(None, true);
        let waiting = rollback_home_custody(Some(empty), true);
        let released = rollback_home_custody(Some(StoredHome { released: true, ..empty }), true);
        let bound = rollback_home_custody(Some(StoredHome { has_receipt: true, ..empty }), true);
        let pooled = rollback_home_custody(Some(StoredHome { has_native_pool: true, ..empty }), false);
        assert(missing is Missing && waiting == (RollbackHomeCustody::Unbound { pending: true }) && released is Bound && bound is Bound && pooled is Bound); // checks rollback_custody_rule with rollback_home_client::an_attached_home_is_bound in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }

    pub fn a_pending_home_has_its_marker() {
        let pending = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, RollbackMarker::Original);
        let unsent = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: true }, RollbackMarker::Missing);
        let released = rollback_marker_matches(RollbackHomeCustody::Unbound { pending: false }, RollbackMarker::Original);
        let stray = rollback_marker_matches(RollbackHomeCustody::Missing, RollbackMarker::Other);
        let bound = rollback_marker_matches(RollbackHomeCustody::Bound, RollbackMarker::Other);
        assert(pending && !unsent && !released && !stray && bound); // checks rollback_marker_rule with rollback_home_client::a_pending_home_has_its_marker in rollback_home::a_rollback_keeps_the_home_that_its_row_proves
    }
}
