use cma_core_store::agent_capacity_recovery::restart::rules::recovery_publication_matches;
use vstd::prelude::*;

verus! {

fn the_surviving_publication_keeps_all_three_coordinates() {
    let prefix = b"abc";
    let own = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), Some(b"abc"), prefix);
    let absent = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), None, prefix);
    let wrong = recovery_publication_matches("a", "inc", Some("other"), Some("inc"), Some(b"abc"), prefix);
    proof {
        reveal_strlit("a"); reveal_strlit("other");
        assert(prefix@ =~= seq![97u8, 98u8, 99u8]);
    }
    assert(own && !absent && !wrong); // checks recovery_publication_predicate with recovery_publication_matches_client::the_surviving_publication_keeps_all_three_coordinates in recovery_restart::a_restart_reads_its_evidence_in_one_transaction_and_never_writes
}

}
