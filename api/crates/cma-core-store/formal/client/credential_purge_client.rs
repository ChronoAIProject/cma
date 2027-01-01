use cma_core_store::credential_issuance::purge_rules::*;
use cma_core_store::credential_issuance::IssuanceState;
use vstd::prelude::*;

verus! {

fn check_credential_purge_keys() {
    let free = credential_purge_keys_owed(false, false, 0);
    let current = credential_purge_keys_owed(true, false, 0);
    let pending = credential_purge_keys_owed(false, true, 0);
    let revocation = credential_purge_keys_owed(false, false, 1);
    assert(!free && current && pending && revocation); // checks credential_purge_keys_rule with check_credential_purge_keys in credential_purge::every_open_key_is_an_obligation
}

fn check_credential_purge_marker() {
    let missing = credential_purge_marked(IssuanceMarker::Missing);
    let marked = credential_purge_marked(IssuanceMarker::Int64(1));
    let zero = credential_purge_marked(IssuanceMarker::Int64(0));
    let other = credential_purge_marked(IssuanceMarker::Other);
    assert(missing == Some(false) && marked == Some(true) && zero is None && other is None); // checks credential_purge_marker_rule with check_credential_purge_marker in credential_purge::only_a_missing_or_positive_marker_is_clear
}

fn check_credential_purge_issuance() {
    let settled = PurgeIssuance::Stored { own: true, managed: true, state: IssuanceState::Accepted, receipt: false };
    let foreign = PurgeIssuance::Stored { own: false, managed: true, state: IssuanceState::Accepted, receipt: false };
    let retired = PurgeIssuance::Stored { own: true, managed: true, state: IssuanceState::Unknown, receipt: true };
    let unresolved = PurgeIssuance::Stored { own: true, managed: true, state: IssuanceState::Unknown, receipt: false };
    let never = credential_purge_issuance_owed(false, PurgeIssuance::Missing);
    let lost = credential_purge_issuance_owed(true, PurgeIssuance::Missing);
    let unreadable = credential_purge_issuance_owed(true, PurgeIssuance::Unreadable);
    let accepted = credential_purge_issuance_owed(true, settled);
    let unmarked = credential_purge_issuance_owed(false, settled);
    let stranger = credential_purge_issuance_owed(true, foreign);
    let receipt = credential_purge_issuance_owed(true, retired);
    let open = credential_purge_issuance_owed(true, unresolved);
    assert(!never && lost && unreadable && !accepted && unmarked && stranger && !receipt && open); // checks credential_purge_issuance_rule with check_credential_purge_issuance in credential_purge::only_a_settled_issuance_of_this_sandbox_is_free
}

fn check_credential_purge_rows() {
    let none = credential_purge_rows_owed(false, false);
    let credential = credential_purge_rows_owed(true, false);
    let revocation = credential_purge_rows_owed(false, true);
    assert(!none && credential && revocation); // checks credential_purge_rows_rule with check_credential_purge_rows in credential_purge::a_stored_credential_or_revocation_is_an_obligation
}

}
