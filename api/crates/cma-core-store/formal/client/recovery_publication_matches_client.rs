use cma_core_store::agent_capacity_recovery::restart::rules::recovery_publication_matches;
use vstd::prelude::*;

verus! {

fn the_surviving_publication_keeps_all_three_coordinates() {
    let prefix = [97u8, 98, 99];
    let key = [97u8, 98, 99, 100];
    let short = [97u8, 98];
    let mismatch = [97u8, 98, 100];
    let own = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), Some(&key), &prefix);
    let absent = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), None, &prefix);
    let wrong = recovery_publication_matches("a", "inc", Some("other"), Some("inc"), Some(&key), &prefix);
    let another_incarnation = recovery_publication_matches("a", "inc", Some("a"), Some("old"), Some(&key), &prefix);
    let too_short = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), Some(&short), &prefix);
    let wrong_prefix = recovery_publication_matches("a", "inc", Some("a"), Some("inc"), Some(&mismatch), &prefix);
    proof {
        reveal_strlit("a"); reveal_strlit("other"); reveal_strlit("inc"); reveal_strlit("old");
        assert(prefix@ =~= seq![97u8, 98u8, 99u8]);
        assert(key@ =~= seq![97u8, 98u8, 99u8, 100u8]);
        assert(mismatch@ =~= seq![97u8, 98u8, 100u8]);
    }
    assert(own && !absent && !wrong); // checks recovery_publication_predicate with recovery_publication_matches_client::the_surviving_publication_keeps_all_three_coordinates in recovery_restart::a_restart_reads_its_evidence_in_one_transaction_and_never_writes
    assert(!another_incarnation && !too_short && !wrong_prefix);
}

}
