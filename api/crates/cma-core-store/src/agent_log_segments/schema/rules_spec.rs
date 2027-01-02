use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn segment_schema_route_rule(name: Seq<char>, collection: SchemaCollection) -> bool {
    match collection {
        SchemaCollection::Heads => name == HEADS@,
        SchemaCollection::Segments => name == SEGMENTS@,
        SchemaCollection::Publications => name == PUBLICATIONS@,
        SchemaCollection::Projections => name == PROJECTIONS@,
        SchemaCollection::Evidence => name == EVIDENCE@,
        SchemaCollection::Audits => name == AUDITS@,
        SchemaCollection::Gates => name == GATES@,
        SchemaCollection::Admissions => name == ADMISSIONS@,
        SchemaCollection::Recovery => name == RECOVERY_WORK@,
        SchemaCollection::Unlisted => name != HEADS@ && name != SEGMENTS@ && name != PUBLICATIONS@
            && name != PROJECTIONS@ && name != EVIDENCE@ && name != AUDITS@ && name != GATES@
            && name != ADMISSIONS@ && name != RECOVERY_WORK@,
    }
}

pub open spec fn segment_schema_extras_rule(collection: SchemaCollection, extras: SchemaExtras) -> bool {
    &&& extras.previous_seal == (collection is Heads || collection is Segments || collection is Publications)
    &&& extras.record == (collection is Projections || collection is Evidence)
    &&& extras.captured_source == (collection is Audits)
    &&& extras.agent_digest == (collection is Publications)
    &&& extras.output_change == (collection is Evidence)
    &&& extras.admission_key == (collection is Admissions)
}

pub open spec fn lists_name(names: Seq<String>, name: Seq<char>) -> bool {
    exists|i: int| 0 <= i < names.len() && (#[trigger] names[i])@ == name
}

pub open spec fn present_count(names: Seq<String>, inventory: Seq<&str>) -> nat
    decreases inventory.len(),
{
    if inventory.len() == 0 {
        0
    } else {
        present_count(names, inventory.drop_last()) + if lists_name(names, inventory.last()@) { 1nat } else { 0nat }
    }
}

pub open spec fn segment_present_rule(names: Seq<String>, inventory: Seq<&str>, present: usize) -> bool {
    present == present_count(names, inventory)
}

pub open spec fn segment_inventory_check_rule(present: usize, total: usize, check: InventoryCheck) -> bool {
    match check {
        InventoryCheck::Agents => present == 0,
        InventoryCheck::Steps => present != 0 && present == total,
        InventoryCheck::Partial => present != 0 && present != total,
    }
}

pub open spec fn segment_inventory_accept_rule(observed: InventoryObservation, accepted: bool) -> bool {
    accepted == match observed {
        InventoryObservation::Agents { segmented } => !segmented,
        InventoryObservation::Steps { pending } => pending == 0,
        InventoryObservation::Partial => false,
    }
}

pub open spec fn segment_collection_plan_rule(installed: Option<InstalledCollection>, plan: CollectionPlan) -> bool {
    match installed {
        None => plan is Create,
        Some(found) => {
            &&& !(plan is Create)
            &&& (plan is CompareIndexes) == (found.same_validator && found.strict && found.refuses_writes
                && !found.collated && found.capped != Some(true))
        },
    }
}

#[verifier::prophetic]
pub open spec fn is_primary<'a, I: 'a, P: Fn(&'a I) -> bool>(installed: Seq<I>, primary: P, i: int) -> bool {
    primary.ensures((&installed[i],), true)
}

#[verifier::prophetic]
pub open spec fn is_known<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>, primary: P, known: K, i: int,
) -> bool {
    primary.ensures((&installed[i],), false) && known.ensures((&installed[i],), true)
}

#[verifier::prophetic]
pub open spec fn is_foreign<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>, primary: P, known: K, i: int,
) -> bool {
    primary.ensures((&installed[i],), false) && known.ensures((&installed[i],), false)
}

#[verifier::prophetic]
pub open spec fn inventory_prefix<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>, primary: P, known: K, end: int, found: Option<usize>,
) -> bool {
    &&& (found matches Some(k) ==> (k < end && is_primary(installed, primary, k as int)))
    &&& forall |i: int| 0 <= i < end && found != Some(i as usize)
        ==> #[trigger] is_known(installed, primary, known, i)
}

#[verifier::prophetic]
pub open spec fn segment_index_inventory_answers_once<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>, primary: P, known: K,
) -> bool {
    &&& installed.len() <= usize::MAX
    &&& forall |i: int, found: Option<usize>|
            0 <= i < installed.len() && #[trigger] inventory_prefix(installed, primary, known, i, found)
            ==> {
                let row = &installed[i];
                &&& crate::rules::answers_one_result_to(primary, row)
                &&& (primary.ensures((row,), false) ==> crate::rules::answers_one_result_to(known, row))
            }
}

#[verifier::prophetic]
pub open spec fn segment_index_inventory_rule<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>, primary: P, known: K, accepted: bool,
) -> bool {
    if accepted {
        exists|k: int| 0 <= k < installed.len() && #[trigger] is_primary(installed, primary, k)
            && forall|i: int| 0 <= i < installed.len() && i != k ==> #[trigger] is_known(installed, primary, known, i)
    } else {
        ||| exists|i: int| 0 <= i < installed.len() && #[trigger] is_foreign(installed, primary, known, i)
        ||| exists|j: int, k: int| 0 <= j < k < installed.len()
            && #[trigger] is_primary(installed, primary, j) && #[trigger] is_primary(installed, primary, k)
        ||| forall|i: int| 0 <= i < installed.len() ==> #[trigger] is_known(installed, primary, known, i)
    }
}

#[verifier::prophetic]
pub open spec fn index_related<'a, I: 'a, S: Fn(&'a I) -> (bool, bool)>(installed: Seq<I>, same: S, i: int) -> bool {
    ||| same.ensures((&installed[i],), (true, true))
    ||| same.ensures((&installed[i],), (true, false))
    ||| same.ensures((&installed[i],), (false, true))
}

#[verifier::prophetic]
pub open spec fn is_unrelated<'a, I: 'a, S: Fn(&'a I) -> (bool, bool)>(installed: Seq<I>, same: S, i: int) -> bool {
    same.ensures((&installed[i],), (false, false))
}

#[verifier::prophetic]
pub open spec fn index_step_prefix<'a, I: 'a, S: Fn(&'a I) -> (bool, bool), M: Fn(&'a I) -> bool>(
    installed: Seq<I>, same: S, matches: M, end: int, found: Option<usize>,
) -> bool {
    &&& (found matches Some(k) ==> (k < end && index_related(installed, same, k as int)
        && matches.ensures((&installed[k as int],), true)))
    &&& forall |i: int| 0 <= i < end && found != Some(i as usize)
        ==> #[trigger] is_unrelated(installed, same, i)
}

#[verifier::prophetic]
pub open spec fn segment_index_step_answers_once<'a, I: 'a, S: Fn(&'a I) -> (bool, bool), M: Fn(&'a I) -> bool>(
    installed: Seq<I>, same: S, matches: M,
) -> bool {
    &&& installed.len() <= usize::MAX
    &&& forall |i: int, found: Option<usize>|
            0 <= i < installed.len() && #[trigger] index_step_prefix(installed, same, matches, i, found)
            ==> {
                let row = &installed[i];
                &&& crate::rules::answers_one_result_to(same, row)
                &&& (found is None && index_related(installed, same, i)
                    ==> crate::rules::answers_one_result_to(matches, row))
            }
}

#[verifier::prophetic]
pub open spec fn segment_index_step_rule<'a, I: 'a, S: Fn(&'a I) -> (bool, bool), M: Fn(&'a I) -> bool>(
    installed: Seq<I>, same: S, matches: M, step: IndexStep,
) -> bool {
    match step {
        IndexStep::Create => forall|i: int| 0 <= i < installed.len() ==> #[trigger] is_unrelated(installed, same, i),
        IndexStep::Installed => exists|k: int| 0 <= k < installed.len()
            && #[trigger] index_related(installed, same, k) && matches.ensures((&installed[k],), true)
            && forall|i: int| 0 <= i < installed.len() && i != k ==> #[trigger] is_unrelated(installed, same, i),
        IndexStep::Refuse => {
            ||| exists|i: int| 0 <= i < installed.len()
                && #[trigger] index_related(installed, same, i) && matches.ensures((&installed[i],), false)
            ||| exists|j: int, k: int| 0 <= j < k < installed.len()
                && #[trigger] index_related(installed, same, j) && #[trigger] index_related(installed, same, k)
        },
    }
}

pub open spec fn flag_set(flag: Option<bool>) -> bool {
    flag == Some(true)
}

pub open spec fn segment_index_match_rule(compared: Option<IndexComparison>, matched: bool) -> bool {
    matched == (compared matches Some(found) && {
        &&& found.same_keys && found.same_name && found.same_filter && found.same_expiry && found.same_collation
        &&& flag_set(found.installed.unique) == flag_set(found.defined.unique)
        &&& flag_set(found.installed.sparse) == flag_set(found.defined.sparse)
        &&& flag_set(found.installed.hidden) == flag_set(found.defined.hidden)
    })
}

pub open spec fn segment_primary_unique_rule(reported: Option<bool>, unique: bool) -> bool {
    unique == (reported != Some(false))
}

#[verifier::prophetic]
pub open spec fn segment_collation_answers_once<'a, C, S: FnOnce(&'a C) -> bool, E: FnOnce(&'a C, &'a C) -> bool>(
    installed: Option<&'a C>, defined: Option<&'a C>, simple: S, equal: E,
) -> bool {
    match (installed, defined) {
        (None, Some(defined)) => crate::rules::answers_one_result_to(simple, defined),
        (Some(installed), Some(defined)) => crate::rules::answers_one_result_for(equal, installed, defined),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn segment_collation_rule<'a, C, S: FnOnce(&'a C) -> bool, E: FnOnce(&'a C, &'a C) -> bool>(
    installed: Option<&'a C>, defined: Option<&'a C>, simple: S, equal: E, matched: bool,
) -> bool {
    match (installed, defined) {
        (None, None) => matched,
        (None, Some(defined)) => simple.ensures((defined,), matched),
        (Some(installed), Some(defined)) => equal.ensures((installed, defined), matched),
        (Some(_), None) => !matched,
    }
}

}
