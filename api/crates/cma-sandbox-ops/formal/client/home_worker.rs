use cma_sandbox_ops::worker::home::*;

verus! {
pub fn check_cold_home_journal_rule(has_journal: bool, has_home: bool) {
    let retained = cold_home_journal(true, true);
    let plain = cold_home_journal(false, true);
    let unassigned = cold_home_journal(false, false);
    let route = cold_home_journal(has_journal, has_home);
    assert(retained is Journaled && plain is Plain && unassigned is ObserveCapability); // checks cold_home_journal_rule with check_cold_home_journal_rule in home_worker::cold_home_journal_previews_only_unassigned_homes
    assert(route is Journaled <==> has_journal);
    assert(route is Plain <==> !has_journal && has_home);
    assert(route is ObserveCapability <==> !has_journal && !has_home);
}

pub fn check_home_observation_rule(observed: u64, current: u64, activity_current: bool, exact_preimage: bool) {
    let result = home_observation_matches(observed, current, activity_current, exact_preimage);
    assert(result ==> current >= observed && activity_current && exact_preimage);
    let accepted = home_observation_matches(7, 9, true, true);
    assert(accepted);
    let refused = home_observation_matches(7, 9, true, false);
    assert(!refused); // checks home_observation_rule with check_home_observation_rule in home_worker::home_observation_rule
}
}
