verus! {

pub open spec fn migration_publication_rule(
    enabled: bool, has_policy: bool, has_bundle: bool, result: Option<&str>,
) -> bool {
    match result {
        None => has_policy == has_bundle && (!enabled || has_policy),
        Some(reason) =>
            (reason@ == "runtime migration activation requires policy and bundle publication paths"@
                && enabled && !(has_policy && has_bundle))
            || (reason@ == "runtime migration policy and bundle paths must be configured together"@
                && !enabled && has_policy != has_bundle),
    }
}

pub open spec fn migration_entry_rule(
    entries: Seq<(&str, Option<&str>)>,
    requested: &str,
    result: Option<(usize, Option<&str>)>,
) -> bool {
    match result {
        Some((index, reference)) => index < entries.len()
            && entries[index as int].0@ == requested@
            && reference == entries[index as int].1
            && (forall |j: int| 0 <= j < index ==> (#[trigger] entries[j]).0@ != requested@),
        None => forall |j: int| 0 <= j < entries.len() ==> (#[trigger] entries[j]).0@ != requested@,
    }
}

#[verifier::prophetic]
pub open spec fn migration_rebind_answer_once<'a, T: 'a, U, F>(
    source: &'a T, incarnation: &'a str, rebind: F,
) -> bool
where F: Fn(&'a T, &'a str) -> (String, U),
{
    &&& rebind.requires((source, incarnation))
    &&& forall |one: (String, U), other: (String, U)|
        #[trigger] rebind.ensures((source, incarnation), one)
        && #[trigger] rebind.ensures((source, incarnation), other)
            ==> one.0@ == other.0@ && one.1 == other.1
}

#[verifier::prophetic]
pub open spec fn migration_validation_answer_once<U, V: Fn(&U) -> bool>(source: &U, validate: V) -> bool {
    validate.requires((source,)) && !(validate.ensures((source,), true) && validate.ensures((source,), false))
}

#[verifier::prophetic]
pub open spec fn migration_source_accepted<'a, T: 'a, U, F, V>(
    source: &'a T, incarnation: &'a str, rebind: F, validate: V,
) -> bool
where
    F: Fn(&'a T, &'a str) -> (String, U),
    V: Fn(&U) -> bool,
{
    exists |actual: String, entry: U| #[trigger] rebind.ensures((source, incarnation), (actual, entry))
        && actual@ == incarnation@ && validate.ensures((&entry,), true)
}

#[verifier::prophetic]
pub open spec fn migration_source_prefix<'a, T: 'a, U, F, V>(
    sources: Seq<T>, incarnation: &'a str, rebind: F, validate: V, end: int,
) -> bool
where
    F: Fn(&'a T, &'a str) -> (String, U),
    V: Fn(&U) -> bool,
{
    forall |i: int| 0 <= i < end ==> #[trigger] migration_source_accepted(&sources[i], incarnation, rebind, validate)
}

/// Rebind only after the earlier sources have passed. Validate the returned source only when its
/// incarnation agrees. Each reached call must admit one complete answer.
#[verifier::prophetic]
pub open spec fn migration_callbacks_answer_once<'a, T: 'a, U, F, V>(
    sources: Seq<T>, incarnation: &'a str, rebind: F, validate: V,
) -> bool
where
    F: Fn(&'a T, &'a str) -> (String, U),
    V: Fn(&U) -> bool,
{
    forall |i: int| 0 <= i < sources.len()
        && #[trigger] migration_source_prefix(sources, incarnation, rebind, validate, i) ==> {
            &&& migration_rebind_answer_once(&sources[i], incarnation, rebind)
            &&& forall |actual: String, entry: U|
                #[trigger] rebind.ensures((&sources[i], incarnation), (actual, entry))
                && actual@ == incarnation@ ==> migration_validation_answer_once(&entry, validate)
        }
}

#[verifier::prophetic]
pub open spec fn migration_sources_rule<'a, T: 'a, U, F, V>(
    sources: Seq<T>, incarnation: &'a str, rebind: F, validate: V, bound: Option<Vec<U>>,
) -> bool
where
    F: Fn(&'a T, &'a str) -> (String, U),
    V: Fn(&U) -> bool,
{
    match bound {
        None => exists|i: int, actual: String, entry: U| 0 <= i < sources.len()
            && #[trigger] rebind.ensures((&sources[i], incarnation), (actual, entry))
            && (actual@ != incarnation@ || validate.ensures((&entry,), false)),
        Some(bound) => bound@.len() == sources.len()
            && forall|i: int| #![trigger bound@[i]] 0 <= i < sources.len() ==> (
                validate.ensures((&bound@[i],), true)
                && (exists|actual: String|
                    #[trigger] rebind.ensures((&sources[i], incarnation), (actual, bound@[i]))
                    && actual@ == incarnation@)
            ),
    }
}

pub open spec fn migration_record_rule<'a, E>(
    records: Seq<MigrationRecord<'a, E>>, requested: &str,
    result: Option<&'a MigrationRecord<'a, E>>,
) -> bool {
    match result {
        None => forall|i: int| 0 <= i < records.len() ==> (#[trigger] records[i]).sandbox@ != requested@,
        Some(record) => exists|i: int| 0 <= i < records.len() && #[trigger] records[i] == *record
            && record.sandbox@ == requested@
            && forall|j: int| 0 <= j < i ==> (#[trigger] records[j]).sandbox@ != requested@,
    }
}

pub open spec fn migration_observation_update_rule<'a, E, P>(
    selected: &MigrationRecord<'a, E>, requested: &str,
    observed: Option<MigrationObservation<'a, P>>, update: Option<MigrationResolution<'a, E, P>>,
) -> bool {
    let matches_reference = match (selected.reference, observed) {
        (None, None) => true,
        (Some(reference), Some(evidence)) =>
            evidence.sandbox@ == selected.sandbox@ && evidence.reference@ == reference@,
        _ => false,
    };
    let eligible = selected.sandbox@ == requested@ && matches_reference;
    match update {
        None => !eligible,
        Some(update) => eligible && update.entry == selected.entry && update.reference is None
            && update.proof == match observed { Some(evidence) => Some(evidence.proof), None => None },
    }
}

}
