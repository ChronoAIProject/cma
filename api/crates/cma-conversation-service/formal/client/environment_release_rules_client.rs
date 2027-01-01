use cma_conversation_service::environment_release_rules::*;
use vstd::prelude::*;

verus! {

pub fn runtime_equality_includes_binding_time_and_optional_boot() {
    proof {
        reveal_strlit("boot");
        reveal_strlit("runtime");
        reveal_strlit("version");
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let original = EnvironmentRuntime {
        boot: Some("boot"), runtime: "runtime", version: "version", generation: Some(5), bound_at: "old",
    };
    let changed_time = EnvironmentRuntime { bound_at: "new", ..original };
    let missing_boot = EnvironmentRuntime { boot: None, ..original };
    let exact = environment_runtime_matches(Some(original), Some(original));
    let changed = environment_runtime_matches(Some(original), Some(changed_time));
    let no_boot = environment_runtime_matches(Some(original), Some(missing_boot));
    let absent = environment_runtime_matches(None, Some(original));
    assert(exact && !changed && !no_boot && !absent); // checks environment_runtime_matches_rule with environment_release_rules_client::runtime_equality_includes_binding_time_and_optional_boot in environment_rules::runtime_equality_includes_binding_time_and_optional_boot
}

pub fn every_part_of_the_authorized_snapshot_remains_current() {
    proof {
        reveal_strlit("a");
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let base = EnvironmentReleaseValues { runtime: None, home: &17u64, status: 3, credential: &19u64, agent: Some(("a", "old")) };
    let same = EnvironmentReleaseValues { ..base };
    let has_runtime = EnvironmentReleaseValues {
        runtime: Some(EnvironmentRuntime { boot: None, runtime: "a", version: "a", generation: None, bound_at: "old" }),
        ..base
    };
    let new_home = EnvironmentReleaseValues { home: &18u64, ..base };
    let status = EnvironmentReleaseValues { status: 4, ..base };
    let new_credential = EnvironmentReleaseValues { credential: &21u64, ..base };
    let recreated = EnvironmentReleaseValues { agent: Some(("a", "new")), ..base };
    let removed = EnvironmentReleaseValues { agent: None, ..base };
    let home_eq = |left: &u64, right: &u64| -> (equal: bool)
        ensures equal == (*left == *right)
    { *left == *right };
    let credential_eq = |left: &u64, right: &u64| -> (equal: bool)
        ensures equal == (*left == *right)
    { *left == *right };
    let exact = environment_release_matches(EnvironmentReleaseValues { ..base }, same, home_eq, credential_eq);
    let changed_runtime = environment_release_matches(EnvironmentReleaseValues { ..base }, has_runtime, home_eq, credential_eq);
    let changed_home = environment_release_matches(EnvironmentReleaseValues { ..base }, new_home, home_eq, credential_eq);
    let changed_status = environment_release_matches(EnvironmentReleaseValues { ..base }, status, home_eq, credential_eq);
    let changed_key = environment_release_matches(EnvironmentReleaseValues { ..base }, new_credential, home_eq, credential_eq);
    let changed_agent = environment_release_matches(EnvironmentReleaseValues { ..base }, recreated, home_eq, credential_eq);
    let missing_agent = environment_release_matches(base, removed, home_eq, credential_eq);
    assert(exact && !changed_runtime && !changed_home && !changed_status && !changed_key && !changed_agent && !missing_agent); // checks environment_release_matches_rule with environment_release_rules_client::every_part_of_the_authorized_snapshot_remains_current in environment_rules::every_part_of_the_authorized_snapshot_remains_current
}

proof fn same_input_has_one_record_answer<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    check: F, left: &'a R, right: &'a R, first: bool, second: bool,
)
    requires
        exact_record_comparison(check, left, right),
        check.ensures((left, right), first),
        check.ensures((left, right), second),
    ensures first == second,
{
    assert(first == (*left == *right));
    assert(second == (*left == *right));
}


proof fn environment_release_has_one_answer<'a, Home, Credential, H, C>(
    left: EnvironmentReleaseValues<'a, Home, Credential>,
    right: EnvironmentReleaseValues<'a, Home, Credential>,
    home: H, credential: C, first: bool, second: bool,
)
    where H: FnOnce(&'a Home, &'a Home) -> bool,
          C: FnOnce(&'a Credential, &'a Credential) -> bool,
    requires
        environment_release_comparisons(&left, &right, home, credential),
        environment_release_matches_rule(&left, &right, first),
        environment_release_matches_rule(&left, &right, second),
    ensures first == second,
{
}

}
