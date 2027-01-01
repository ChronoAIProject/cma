//! Configuration and entry decisions for runtime migration.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_selection_spec.rs");

// Rule — Activation requires both publication paths. A disabled configuration may supply both or neither.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_publication_rule(enabled, has_policy, has_bundle, result)))]
pub fn migration_publication_refusal(
    enabled: bool,
    has_policy: bool,
    has_bundle: bool,
) -> Option<&'static str> {
    if enabled && (!has_policy || !has_bundle) {
        Some("runtime migration activation requires policy and bundle publication paths")
    } else if has_policy != has_bundle {
        Some("runtime migration policy and bundle paths must be configured together")
    } else {
        None
    }
}

// Rule — Select the first exact Sandbox entry and its own observation reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_entry_rule(entries@, requested, result)))]
pub fn select_migration_entry<'a>(
    entries: &[(&str, Option<&'a str>)],
    requested: &str,
) -> Option<(usize, Option<&'a str>)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(),
        forall |j: int| 0 <= j < index ==> (#[trigger] entries@[j]).0@ != requested@,
        decreases entries.len() - index
    ))]
    while index < entries.len() {
        let (id, reference) = entries[index];
        if id == requested {
            return Some((index, reference));
        }
        index += 1;
    }
    None
}

// Rule — Rebind and validate every original source in order, or refuse publication.
#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    requires migration_callbacks_answer_once(sources@, incarnation, rebind, validate),
    ensures migration_sources_rule(sources@, incarnation, rebind, validate, bound),
))]
pub fn rebind_migration_sources<'a, T, U, F, V>(
    sources: &'a [T],
    incarnation: &'a str,
    rebind: F,
    validate: V,
) -> Option<Vec<U>>
where
    F: Fn(&'a T, &'a str) -> (String, U),
    V: Fn(&U) -> bool,
{
    let mut bound = Vec::with_capacity(sources.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sources.len(), bound.len() == index,
            migration_callbacks_answer_once(sources@, incarnation, rebind, validate),
            forall|i: int| 0 <= i < index ==>
                #[trigger] validate.ensures((&bound@[i],), true)
                && exists|actual: String| #[trigger] rebind.ensures((&sources@[i], incarnation), (actual, bound@[i]))
                    && actual@ == incarnation@,
        decreases sources.len() - index,
    ))]
    while index < sources.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(migration_source_prefix(sources@, incarnation, rebind, validate, index as int)) by {
                assert forall |i: int| 0 <= i < index implies
                    #[trigger] migration_source_accepted(&sources@[i], incarnation, rebind, validate) by {
                    let entry = bound@[i];
                    assert(validate.ensures((&entry,), true));
                    let actual = choose |actual: String|
                        #[trigger] rebind.ensures((&sources@[i], incarnation), (actual, entry))
                        && actual@ == incarnation@;
                    assert(rebind.ensures((&sources@[i], incarnation), (actual, entry)));
                };
            }
            assert(migration_rebind_answer_once(&sources@[index as int], incarnation, rebind));
        }
        let (actual, source) = rebind(&sources[index], incarnation);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            if actual@ == incarnation@ {
                assert(migration_validation_answer_once(&source, validate));
            }
        }
        if actual.as_str() != incarnation || !validate(&source) {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost prior = bound@;
            let ghost rewritten = source;
            let ghost observed_incarnation = actual;
        }
        bound.push(source);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bound@.len() == index + 1);
            assert forall|i: int| 0 <= i <= index implies
                #[trigger] validate.ensures((&bound@[i],), true)
                && exists|actual: String|
                    #[trigger] rebind.ensures((&sources@[i], incarnation), (actual, bound@[i]))
                    && actual@ == incarnation@ by {
                if i < index {
                    assert(bound@[i] == prior[i]);
                    assert(validate.ensures((&prior[i],), true));
                    let actual = choose|actual: String|
                        #[trigger] rebind.ensures((&sources@[i], incarnation), (actual, prior[i]))
                        && actual@ == incarnation@;
                    assert(rebind.ensures((&sources@[i], incarnation), (actual, bound@[i])));
                } else {
                    assert(bound@[i] == rewritten);
                    assert(validate.ensures((&rewritten,), true));
                    assert(rebind.ensures((&sources@[i], incarnation), (observed_incarnation, rewritten)));
                    assert(observed_incarnation@ == incarnation@);
                }
            };
        }
        index += 1;
    }
    Some(bound)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MigrationRecord<'a, E> {
    pub sandbox: &'a str,
    pub reference: Option<&'a str>,
    pub entry: &'a E,
}

// Rule — Return the actual first record for the requested Sandbox, including its saved reference.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures migration_record_rule(records@, requested, selected),
))]
pub fn select_migration_record<'a, E>(
    records: &'a [MigrationRecord<'a, E>],
    requested: &str,
) -> Option<&'a MigrationRecord<'a, E>> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] records@[i]).sandbox@ != requested@,
        decreases records.len() - index,
    ))]
    while index < records.len() {
        let record = &records[index];
        if record.sandbox == requested {
            return Some(record);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MigrationObservation<'a, P> {
    pub sandbox: &'a str,
    pub reference: &'a str,
    pub proof: P,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MigrationResolution<'a, E, P> {
    pub entry: &'a E,
    pub reference: Option<&'a str>,
    pub proof: Option<P>,
}

// Rule — Update only the selected record, with proof for its exact Sandbox and reference.
#[cfg_attr(verus_keep_ghost, verus_spec(update =>
    ensures migration_observation_update_rule(selected, requested, observed, update),
))]
pub fn migration_observation_update<'a, E, P>(
    selected: &MigrationRecord<'a, E>,
    requested: &str,
    observed: Option<MigrationObservation<'a, P>>,
) -> Option<MigrationResolution<'a, E, P>> {
    if selected.sandbox != requested {
        return None;
    }
    let proof = match (selected.reference, observed) {
        (Some(reference), Some(evidence))
            if evidence.sandbox == selected.sandbox && evidence.reference == reference =>
        {
            Some(evidence.proof)
        }
        (None, None) => None,
        _ => return None,
    };
    Some(MigrationResolution {
        entry: selected.entry,
        reference: None,
        proof,
    })
}
