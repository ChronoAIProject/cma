use cma_core_store::home_backups::retirement_rules::*;
use vstd::prelude::*;

verus! {

fn check_home_backup_retirement_seed(seed: HomeBackupRetirementSeed) {
    let allowed = home_backup_retirement_seed_allowed(seed);
    let pristine = home_backup_retirement_seed_allowed(HomeBackupRetirementSeed {
        active: true, revision: 1, next_fence: 1,
        has_lease: false, has_in_flight: false,
        has_last_ready_at: false, has_last_ready_backup_id: false,
    });
    let advanced = home_backup_retirement_seed_allowed(HomeBackupRetirementSeed {
        active: true, revision: 1, next_fence: 2,
        has_lease: false, has_in_flight: false,
        has_last_ready_at: false, has_last_ready_backup_id: false,
    });
    assert(pristine && !advanced && (allowed ==> seed.active && seed.next_fence == 1 && !seed.has_lease)); // checks home_backup_retirement_seed_rule with check_home_backup_retirement_seed in home_backup_retirement::retirement_seed_must_be_pristine
}

fn check_home_backup_retirement_home(
    observed: HomeBackupRetirementHome<'_>,
    expected: HomeBackupRetirementHome<'_>,
) {
    proof {
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let matches = home_backup_retirement_home_matches(observed, expected);
    let same = home_backup_retirement_home_matches(
        HomeBackupRetirementHome { mode: "full", source_id: "source", identity: "id", reference: Some("old") },
        HomeBackupRetirementHome { mode: "full", source_id: "source", identity: "id", reference: Some("old") },
    );
    let different = home_backup_retirement_home_matches(
        HomeBackupRetirementHome { mode: "full", source_id: "source", identity: "id", reference: Some("old") },
        HomeBackupRetirementHome { mode: "full", source_id: "source", identity: "id", reference: Some("new") },
    );
    assert((matches ==> observed.identity@ == expected.identity@) && same && !different); // checks home_backup_retirement_home_rule with check_home_backup_retirement_home in home_backup_retirement::retirement_requires_the_same_retained_home
}

}
