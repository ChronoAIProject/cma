use cma_runtime::ledger_import_authority::{
    AuthorityObservation, AuthorityPresence, AuthorityRole, authority_new_source, authority_witness,
};
use vstd::prelude::*;

verus! {

pub fn check_authority_witness() {
    let first = AuthorityObservation { source: 15, fence: 80, presence: AuthorityPresence::Absent };
    let later = AuthorityObservation { source: 20, fence: 80, presence: AuthorityPresence::Absent };
    let live = AuthorityObservation { source: 25, fence: 90, presence: AuthorityPresence::Present };
    let rows: &[AuthorityObservation] = &[first, later, live];
    assert(rows@ =~= seq![first, later, live]);

    let oldest = authority_witness(rows, AuthorityRole::FirstAbsent);
    let newest = authority_witness(rows, AuthorityRole::LatestAbsent);
    let present = authority_witness(rows, AuthorityRole::LatestPresent);
    assert(oldest == Some(15usize) && newest == Some(20usize) && present == Some(25usize)); // checks authority_witness_rule with ledger_import_authority_client::check_authority_witness in ledger_import_authority::witness_roles_resolve_equal_fences_in_the_original_order
}

pub fn check_source() {
    let prior: &[(usize, u64)] = &[(3usize, 4u64), (5usize, 6u64)];
    assert(prior@ =~= seq![(3usize, 4u64), (5usize, 6u64)]);
    assert(exists|i: int| 0 <= i < prior@.len() && (#[trigger] prior@[i]).0 == 5) by {
        assert(prior@[1].0 == 5);
    }
    let duplicate = authority_new_source(prior, 5);
    let fresh = authority_new_source(prior, 6);
    assert(!duplicate && fresh); // checks authority_source_rule with ledger_import_authority_client::check_source in ledger_import_authority::record_source_deduplication_uses_the_inventory_index
}

}
