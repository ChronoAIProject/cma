use cma_agent_manager::{
    migration_callbacks_answer_once, migration_observation_update, migration_rebind_answer_once,
    migration_source_accepted, migration_source_prefix, migration_sources_rule,
    migration_validation_answer_once, rebind_migration_sources, select_migration_record,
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

proof fn a_published_batch_fixes_the_answer<'a, T: 'a, U, F: Fn(&'a T, &'a str) -> (String, U), V: Fn(&U) -> bool>(
    sources: Seq<T>, current: &'a str, rebind: F, validate: V,
    first: Vec<U>, other: Option<Vec<U>>,
)
    requires
        migration_callbacks_answer_once(sources, current, rebind, validate),
        migration_sources_rule(sources, current, rebind, validate, Some(first)),
        migration_sources_rule(sources, current, rebind, validate, other),
    ensures other is Some && other->0@ =~= first@,
{
    assert forall |i: int| 0 <= i < sources.len() implies
        #[trigger] migration_source_accepted(&sources[i], current, rebind, validate) by {
        let entry = first@[i];
        assert(validate.ensures((&entry,), true));
        let actual = choose |actual: String| #[trigger] rebind.ensures((&sources[i], current), (actual, entry))
            && actual@ == current@;
        assert(rebind.ensures((&sources[i], current), (actual, entry)));
    };
    if let Some(second) = other {
        assert forall |i: int| 0 <= i < first@.len() implies #[trigger] second@[i] == first@[i] by {
            let original = &sources[i];
            assert(migration_source_prefix(sources, current, rebind, validate, i));
            assert(migration_rebind_answer_once(original, current, rebind));
            let first_name = choose |name: String| #[trigger] rebind.ensures((original, current), (name, first@[i]))
                && name@ == current@;
            let second_name = choose |name: String| #[trigger] rebind.ensures((original, current), (name, second@[i]))
                && name@ == current@;
            assert(rebind.ensures((original, current), (first_name, first@[i])));
            assert(rebind.ensures((original, current), (second_name, second@[i])));
        };
    } else {
        let (i, actual, rejected) = choose |i: int, actual: String, rejected: U|
            0 <= i < sources.len() && #[trigger] rebind.ensures((&sources[i], current), (actual, rejected))
                && (actual@ != current@ || validate.ensures((&rejected,), false));
        let source = &sources[i];
        let accepted = first@[i];
        assert(validate.ensures((&accepted,), true));
        let name = choose |name: String| #[trigger] rebind.ensures((source, current), (name, accepted))
            && name@ == current@;
        assert(migration_source_prefix(sources, current, rebind, validate, i));
        assert(migration_rebind_answer_once(source, current, rebind));
        assert(rebind.ensures((source, current), (name, accepted)));
        assert(actual@ == name@ && rejected == accepted);
        assert(migration_validation_answer_once(&accepted, validate));
        assert(false);
    }
}

proof fn migration_has_one_answer<'a, T: 'a, U, F: Fn(&'a T, &'a str) -> (String, U), V: Fn(&U) -> bool>(
    sources: Seq<T>, current: &'a str, rebind: F, validate: V,
    one: Option<Vec<U>>, other: Option<Vec<U>>,
)
    requires
        migration_callbacks_answer_once(sources, current, rebind, validate),
        migration_sources_rule(sources, current, rebind, validate, one),
        migration_sources_rule(sources, current, rebind, validate, other),
    ensures
        one.is_some() == other.is_some(),
        one is Some ==> one->0@ =~= other->0@,
{
    if let Some(first) = one {
        a_published_batch_fixes_the_answer(sources, current, rebind, validate, first, other);
    } else if let Some(first) = other {
        a_published_batch_fixes_the_answer(sources, current, rebind, validate, first, one);
    }
}

pub fn ambiguous_migration_answers_are_refused_only_if_reached() {
    let input: &[u64] = &[7];
    let current = "current";
    let vague = |_: &u64, name: &str| -> (out: (String, u64)) ensures true { (name.to_owned(), 7) };
    let stale = |_: &u64, _: &str| -> (out: (String, u64))
        ensures out.0@ == "stale"@ && out.1 == 7,
    { ("stale".to_owned(), 7) };
    let fresh = |_: &u64, name: &str| -> (out: (String, u64))
        ensures out.0@ == name@ && out.1 == 7,
    { (name.to_owned(), 7) };
    let validate = |_: &u64| -> (out: bool) ensures true { true };
    let name = current.to_owned();
    proof {
        reveal_strlit("current");
        reveal_strlit("stale");
        assert(input@ =~= seq![7u64]);
        assert(vague.ensures((&input@[0], current), (name, 7u64)));
        assert(vague.ensures((&input@[0], current), (name, 8u64)));
        assert(migration_source_prefix(input@, current, vague, validate, 0));
        assert(!migration_callbacks_answer_once(input@, current, vague, validate));
        assert(validate.ensures((&7u64,), true) && validate.ensures((&7u64,), false));
        assert(fresh.ensures((&input@[0], current), (name, 7u64)));
        assert(migration_source_prefix(input@, current, fresh, validate, 0));
        assert(!migration_callbacks_answer_once(input@, current, fresh, validate));
        assert(migration_callbacks_answer_once(input@, current, stale, validate));
        assert(migration_callbacks_answer_once(Seq::<u64>::empty(), current, vague, validate));
    }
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
