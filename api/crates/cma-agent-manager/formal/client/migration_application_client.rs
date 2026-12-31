use cma_agent_manager::{
    migration_observation_update, rebind_migration_sources, select_migration_record,
    MigrationObservation, MigrationRecord,
};
use vstd::prelude::*;

verus! {

pub fn check_sources<'a>(sources: &'a [u64], current: &'a str) {
    let bind = |source: &'a u64, incarnation: &'a str|
        -> (bound: (String, u64))
        ensures bound.0@ == incarnation@ && bound.1 == *source,
    { (incarnation.to_owned(), *source) };
    let validate = |_: &u64| -> (valid: bool) ensures valid, { true };
    let bound = rebind_migration_sources(sources, current, bind, validate);
    let ghost result = bound;
    proof {
        if result is Some {
            assert forall|i: int| 0 <= i < sources.len()
                implies (#[trigger] result->0@[i]) == sources@[i] by {
                let rewritten = result->0@[i];
                assert(validate.ensures((&rewritten,), true));
                let actual = choose|actual: String|
                    #[trigger] bind.ensures((&sources@[i], current), (actual, result->0@[i]))
                    && actual@ == current@;
                assert(bind.ensures((&sources@[i], current), (actual, result->0@[i])));
            };
        }
    }
    assert(result is Some && result->0@ =~= sources@); // checks migration_sources_rule as migration_sources_rule with migration_application_client::check_sources in scalar_boundary::runtime_migration_rebinds_every_qualified_source_before_publication
}

pub fn check_second_source() {
    let sources: &[u64] = &[3, 7];
    let current = "current";
    let bind = |source: &u64, incarnation: &str|
        -> (bound: (String, u64))
        ensures bound.0@ == incarnation@ && bound.1 == *source,
    { (incarnation.to_owned(), *source) };
    let stale = |source: &u64, incarnation: &str|
        -> (bound: (String, u64))
        ensures bound.1 == *source
            && bound.0@ == (if *source == 7 { "old"@ } else { incarnation@ }),
    {
        let actual = if *source == 7 { "old" } else { incarnation };
        (actual.to_owned(), *source)
    };
    let validate = |source: &u64| -> (valid: bool) ensures valid == (*source != 7), { *source != 7 };
    let accept = |_: &u64| -> (valid: bool) ensures valid, { true };
    let invalid_second = rebind_migration_sources(sources, current, bind, validate);
    let stale_second = rebind_migration_sources(sources, current, stale, accept);
    let ghost invalid_result = invalid_second;
    let ghost stale_result = stale_second;
    proof {
        reveal_strlit("old");
        reveal_strlit("current");
        assert(sources@ =~= seq![3u64, 7u64]);
        if invalid_result is Some {
            assert(validate.ensures((&invalid_result->0@[1],), true));
            let actual = choose|actual: String|
                #[trigger] bind.ensures((&sources@[1], current), (actual, invalid_result->0@[1]))
                && actual@ == current@;
            assert(bind.ensures((&sources@[1], current), (actual, invalid_result->0@[1])));
            assert(validate.ensures((&invalid_result->0@[1],), true));
        }
        if stale_result is Some {
            assert(accept.ensures((&stale_result->0@[1],), true));
            let actual = choose|actual: String|
                #[trigger] stale.ensures((&sources@[1], current), (actual, stale_result->0@[1]))
                && actual@ == current@;
            assert(stale.ensures((&sources@[1], current), (actual, stale_result->0@[1])));
            assert(actual@ == "old"@ && actual@ == current@);
        }
    }
    assert(invalid_result is None && stale_result is None);
}

pub fn check_record(records: &[MigrationRecord<u64>], wanted: &str) {
    let selected = select_migration_record(records, wanted);
    let ghost claim = match selected {
        Some(selected) => selected.sandbox@ == wanted@,
        None => forall|i: int| 0 <= i < records.len()
            ==> (#[trigger] records@[i]).sandbox@ != wanted@,
    };
    assert(claim); // checks migration_record_rule as migration_record_rule with migration_application_client::check_record in migration_authority_reloads_the_bundle_and_validates_the_selected_entry
}

pub fn check_observation(record: &MigrationRecord<u64>, requested: &str, reference: &str) {
    let observed = MigrationObservation { sandbox: requested, reference, proof: 7u64 };
    let updated = migration_observation_update(record, requested, Some(observed));
    let ghost eligible = requested@ == record.sandbox@
        && record.reference is Some && record.reference->0@ == reference@;
    let ghost result = updated;
    let ghost claim = match result {
        Some(next) => eligible && next.entry == record.entry && next.reference is None
            && next.proof == Some(7u64),
        None => !eligible,
    };
    assert(claim); // checks migration_observation_update_rule as migration_observation_update_rule with migration_application_client::check_observation in migration_authority_reloads_the_bundle_and_validates_the_selected_entry
}
}
