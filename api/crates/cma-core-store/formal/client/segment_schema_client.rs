use cma_core_store::agent_log_segments::schema::rules::segment_index_step_rule;
use cma_core_store::agent_log_segments::schema::rules::segment_index_step_answers_once;
use cma_core_store::agent_log_segments::schema::rules::segment_index_inventory_rule;
use cma_core_store::agent_log_segments::schema::rules::segment_index_inventory_answers_once;
use cma_core_store::agent_log_segments::schema::rules::segment_collation_rule;
use cma_core_store::agent_log_segments::schema::rules::segment_collation_answers_once;
use cma_core_store::agent_log_segments::schema::rules::*;
use vstd::prelude::*;

verus! {

pub fn every_collection_has_its_own_definition() {
    proof {
        reveal_strlit("agent_log_heads"); reveal_strlit("agent_log_segments"); reveal_strlit("agent_log_publications");
        reveal_strlit("agent_log_projections"); reveal_strlit("agent_log_evidence"); reveal_strlit("agent_log_audits");
        reveal_strlit("agent_log_gates"); reveal_strlit("agent_log_admissions"); reveal_strlit("agent_capacity_recovery_work");
        assert("agent_log_heads"@[10] == 'h' && "agent_log_gates"@[10] == 'g');
        assert("agent_log_segments"@[10] == 's' && "agent_log_evidence"@[10] == 'e');
    }
    let heads = schema_collection("agent_log_heads");
    let segments = schema_collection("agent_log_segments");
    let evidence = schema_collection("agent_log_evidence");
    let gates = schema_collection("agent_log_gates");
    let admissions = schema_collection("agent_log_admissions");
    let recovery = schema_collection("agent_capacity_recovery_work");
    let ghost exact = heads is Heads && segments is Segments && evidence is Evidence && gates is Gates
        && admissions is Admissions && recovery is Recovery;
    assert(exact); // checks segment_schema_route_rule with segment_schema_client::every_collection_has_its_own_definition in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

pub fn each_definition_keeps_its_extra_parts() {
    let heads = schema_extras(SchemaCollection::Heads);
    let publications = schema_extras(SchemaCollection::Publications);
    let evidence = schema_extras(SchemaCollection::Evidence);
    let audits = schema_extras(SchemaCollection::Audits);
    let admissions = schema_extras(SchemaCollection::Admissions);
    let ghost first = heads.previous_seal && !heads.record && !heads.agent_digest && publications.previous_seal
        && publications.agent_digest && !publications.captured_source;
    let ghost second = evidence.record && evidence.output_change && !evidence.previous_seal && audits.captured_source
        && !audits.record && admissions.admission_key && !audits.admission_key;
    assert(first && second); // checks segment_schema_extras_rule with segment_schema_client::each_definition_keeps_its_extra_parts in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

pub fn only_listed_collections_are_counted(names: &[String], inventory: &[&str])
    requires names@.len() == 1, inventory@.len() == 2, names@[0]@ == inventory@[1]@, inventory@[0]@ != inventory@[1]@,
{
    let present = present_collections(names, inventory);
    proof {
        let first = inventory@.drop_last();
        assert(names@[0]@ == inventory@.last()@);
        assert(first.last()@ == inventory@[0]@);
        assert(first.drop_last().len() == 0);
        assert(present_count(names@, first.drop_last()) == 0);
        assert(present_count(names@, first) == 0);
    }
    assert(present == 1); // checks segment_present_rule with segment_schema_client::only_listed_collections_are_counted in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

pub fn a_partial_inventory_is_not_compared() {
    let none = inventory_check(0, 9);
    let some = inventory_check(8, 9);
    let all = inventory_check(9, 9);
    assert(none is Agents && some is Partial && all is Steps); // checks segment_inventory_check_rule with segment_schema_client::a_partial_inventory_is_not_compared in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

pub fn a_reader_needs_a_complete_or_unused_inventory() {
    let unused = inventory_accepted(InventoryObservation::Agents { segmented: false });
    let missing = inventory_accepted(InventoryObservation::Agents { segmented: true });
    let complete = inventory_accepted(InventoryObservation::Steps { pending: 0 });
    let open = inventory_accepted(InventoryObservation::Steps { pending: 1 });
    let partial = inventory_accepted(InventoryObservation::Partial);
    assert(unused && !missing && complete && !open && !partial); // checks segment_inventory_accept_rule with segment_schema_client::a_reader_needs_a_complete_or_unused_inventory in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

pub fn an_existing_collection_is_compared_or_refused(found: InstalledCollection)
    requires found.same_validator, found.strict, found.refuses_writes, !found.collated, found.capped is None,
{
    let missing = collection_plan(None);
    let exact = collection_plan(Some(found));
    let relaxed = collection_plan(Some(InstalledCollection { strict: false, ..found }));
    let capped = collection_plan(Some(InstalledCollection { capped: Some(true), ..found }));
    let bounded = collection_plan(Some(InstalledCollection { capped: Some(false), ..found }));
    assert(missing is Create && exact is CompareIndexes && relaxed is Refuse && capped is Refuse && bounded is CompareIndexes); // checks segment_collection_plan_rule with segment_schema_client::an_existing_collection_is_compared_or_refused in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

fn primary_row(index: &u8) -> (primary: bool)
    ensures primary == (*index == 0),
{
    *index == 0
}

fn defined_row(index: &u8) -> (defined: bool)
    ensures defined == (*index == 1),
{
    *index == 1
}

pub fn an_inventory_has_one_primary_and_no_unknown_index(exact: &[u8], unknown: &[u8], bare: &[u8])
    requires exact@ == seq![1u8, 0u8], unknown@ == seq![0u8, 2u8], bare@ == seq![1u8],
{
    let accepted = index_inventory_accepted(exact, primary_row, defined_row);
    let drifted = index_inventory_accepted(unknown, primary_row, defined_row);
    let missing = index_inventory_accepted(bare, primary_row, defined_row);
    proof {
        assert(exact@[0] == 1 && exact@[1] == 0 && unknown@[0] == 0 && unknown@[1] == 2 && bare@[0] == 1);
        assert(!is_known(exact@, primary_row, defined_row, 1));
        assert(!is_known(unknown@, primary_row, defined_row, 0) && !is_known(unknown@, primary_row, defined_row, 1));
    }
    assert(accepted && !drifted && !missing); // checks segment_index_inventory_rule with segment_schema_client::an_inventory_has_one_primary_and_no_unknown_index in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

fn relation(index: &u8) -> (same: (bool, bool))
    ensures same == (*index == 1 || *index == 3, *index == 1 || *index == 2),
{
    (*index == 1 || *index == 3, *index == 1 || *index == 2)
}

pub fn a_related_index_is_the_defined_one(other: &[u8], exact: &[u8], renamed: &[u8], twice: &[u8])
    requires other@ == seq![0u8, 4u8], exact@ == seq![0u8, 1u8], renamed@ == seq![0u8, 3u8], twice@ == seq![1u8, 2u8],
{
    let missing = index_step(other, relation, defined_row);
    let installed = index_step(exact, relation, defined_row);
    let changed = index_step(renamed, relation, defined_row);
    let duplicate = index_step(twice, relation, defined_row);
    proof {
        assert(other@[0] == 0 && other@[1] == 4 && exact@[0] == 0 && exact@[1] == 1);
        assert(renamed@[0] == 0 && renamed@[1] == 3 && twice@[0] == 1 && twice@[1] == 2);
        assert(!is_unrelated(exact@, relation, 1) && !is_unrelated(renamed@, relation, 1));
        assert(!is_unrelated(twice@, relation, 0) && !is_unrelated(twice@, relation, 1));
    }
    assert(missing is Create && installed is Installed && changed is Refuse && duplicate is Refuse); // checks segment_index_step_rule with segment_schema_client::a_related_index_is_the_defined_one in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

pub fn an_omitted_flag_is_false(found: IndexComparison)
    requires found.same_keys, found.same_name, found.same_filter, found.same_expiry, found.same_collation,
        found.installed == (IndexFlags { unique: None, sparse: None, hidden: Some(false) }),
        found.defined == (IndexFlags { unique: Some(false), sparse: None, hidden: None }),
{
    let exact = index_matches(Some(found));
    let bare = index_matches(None);
    let renamed = index_matches(Some(IndexComparison { same_name: false, ..found }));
    let hidden = index_matches(Some(IndexComparison { installed: IndexFlags { unique: None, sparse: None, hidden: Some(true) }, ..found }));
    assert(exact && !bare && !renamed && !hidden); // checks segment_index_match_rule with segment_schema_client::an_omitted_flag_is_false in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

pub fn the_primary_index_is_unique() {
    let omitted = primary_unique(None);
    let reported = primary_unique(Some(true));
    let changed = primary_unique(Some(false));
    assert(omitted && reported && !changed); // checks segment_primary_unique_rule with segment_schema_client::the_primary_index_is_unique in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

fn is_simple(collation: &u8) -> (simple: bool)
    ensures simple == (*collation == 0),
{
    *collation == 0
}

fn same_collation(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn an_absent_collation_is_the_simple_one(simple: &u8, other: &u8)
    requires *simple == 0, *other == 1,
{
    let absent = collations_match(None::<&u8>, None, is_simple, same_collation);
    let defined = collations_match(None, Some(simple), is_simple, same_collation);
    let changed = collations_match(None, Some(other), is_simple, same_collation);
    let added = collations_match(Some(simple), None, is_simple, same_collation);
    let equal = collations_match(Some(other), Some(other), is_simple, same_collation);
    let different = collations_match(Some(simple), Some(other), is_simple, same_collation);
    assert(absent && defined && !changed && !added && equal && !different); // checks segment_collation_rule with segment_schema_client::an_absent_collation_is_the_simple_one in agent_log_segment_schema::an_existing_index_is_kept_or_refused
}

proof fn index_inventory_accepted_returns_one_answer<'a, I: 'a, P: Fn(&'a I) -> bool, K: Fn(&'a I) -> bool>(
    installed: Seq<I>,
    primary: P,
    known: K,
    answer: bool,
    alternative: bool,
)
    requires
        segment_index_inventory_answers_once(installed, primary, known),
        segment_index_inventory_rule(installed, primary, known, answer),
        segment_index_inventory_rule(installed, primary, known, alternative),
    ensures
        answer == alternative,
{
    if answer != alternative {
        assert(segment_index_inventory_rule(installed, primary, known, true));
        assert(segment_index_inventory_rule(installed, primary, known, false));
        let chosen = choose |k: int| 0 <= k < installed.len() && #[trigger] is_primary(installed, primary, k)
            && forall |i: int| 0 <= i < installed.len() && i != k ==> #[trigger] is_known(installed, primary, known, i);
        assert forall |i: int|
            #![trigger is_primary(installed, primary, i)]
            #![trigger is_foreign(installed, primary, known, i)]
            #![trigger is_known(installed, primary, known, i)]
            0 <= i < installed.len() implies
            (is_primary(installed, primary, i) == (i == chosen))
            && !is_foreign(installed, primary, known, i)
            && (i == chosen ==> !is_known(installed, primary, known, i)) by {
            let found = if chosen < i { Some(chosen as usize) } else { None };
            assert forall |j: int| 0 <= j < i && found != Some(j as usize)
                implies #[trigger] is_known(installed, primary, known, j) by {
                assert(j != chosen);
            }
            assert(inventory_prefix(installed, primary, known, i, found));
            assert(cma_core_store::rules::answers_one_result_to(primary, &installed[i]));
            if i != chosen {
                assert(is_known(installed, primary, known, i));
                assert(cma_core_store::rules::answers_one_result_to(known, &installed[i]));
            }
        }
        if exists |i: int| 0 <= i < installed.len() && #[trigger] is_foreign(installed, primary, known, i) {
            let i = choose |i: int| 0 <= i < installed.len() && #[trigger] is_foreign(installed, primary, known, i);
            assert(!is_foreign(installed, primary, known, i));
        } else if exists |j: int, k: int| 0 <= j < k < installed.len()
            && #[trigger] is_primary(installed, primary, j) && #[trigger] is_primary(installed, primary, k) {
            let (j, k) = choose |j: int, k: int| 0 <= j < k < installed.len()
                && #[trigger] is_primary(installed, primary, j) && #[trigger] is_primary(installed, primary, k);
            assert(j == chosen && k == chosen);
        } else {
            assert(is_known(installed, primary, known, chosen));
        }
    }
}

proof fn index_step_returns_one_answer<'a, I: 'a, S: Fn(&'a I) -> (bool, bool), M: Fn(&'a I) -> bool>(
    installed: Seq<I>,
    same: S,
    matches: M,
    answer: IndexStep,
    alternative: IndexStep,
)
    requires
        segment_index_step_answers_once(installed, same, matches),
        segment_index_step_rule(installed, same, matches, answer),
        segment_index_step_rule(installed, same, matches, alternative),
    ensures
        answer == alternative,
{
    if answer != alternative {
        let success = if answer is Refuse { alternative } else { answer };
        let other = if answer is Refuse { answer } else { alternative };
        assert(!(success is Refuse));
        assert(segment_index_step_rule(installed, same, matches, success));
        assert(segment_index_step_rule(installed, same, matches, other));
        let chosen = if success is Installed {
            Some(choose |k: int| 0 <= k < installed.len()
                && #[trigger] index_related(installed, same, k) && matches.ensures((&installed[k],), true)
                && forall |i: int| 0 <= i < installed.len() && i != k ==> #[trigger] is_unrelated(installed, same, i))
        } else {
            None
        };
        assert forall |i: int|
            #![trigger index_related(installed, same, i)]
            #![trigger is_unrelated(installed, same, i)]
            #![trigger matches.ensures((&installed[i],), false)]
            0 <= i < installed.len() implies
            (index_related(installed, same, i) == (chosen == Some(i)))
            && (chosen == Some(i) ==> !is_unrelated(installed, same, i))
            && (chosen == Some(i) ==> !matches.ensures((&installed[i],), false)) by {
            let found = match chosen {
                Some(k) if k < i => Some(k as usize),
                _ => None,
            };
            assert forall |j: int| 0 <= j < i && found != Some(j as usize)
                implies #[trigger] is_unrelated(installed, same, j) by {
                assert(chosen != Some(j));
            }
            assert(index_step_prefix(installed, same, matches, i, found));
            assert(cma_core_store::rules::answers_one_result_to(same, &installed[i]));
            if chosen == Some(i) {
                assert(found is None);
                assert(index_related(installed, same, i));
                assert(cma_core_store::rules::answers_one_result_to(matches, &installed[i]));
            } else {
                assert(is_unrelated(installed, same, i));
            }
        }
        if other is Refuse {
            if exists |i: int| 0 <= i < installed.len() && #[trigger] index_related(installed, same, i)
                && matches.ensures((&installed[i],), false) {
                let i = choose |i: int| 0 <= i < installed.len() && #[trigger] index_related(installed, same, i)
                    && matches.ensures((&installed[i],), false);
                assert(chosen == Some(i));
                assert(!matches.ensures((&installed[i],), false));
            } else {
                let (j, k) = choose |j: int, k: int| 0 <= j < k < installed.len()
                    && #[trigger] index_related(installed, same, j) && #[trigger] index_related(installed, same, k);
                assert(chosen == Some(j) && chosen == Some(k));
            }
        } else if other is Create {
            assert(chosen is Some);
            let i = chosen->0;
            assert(!is_unrelated(installed, same, i));
        } else {
            assert(chosen is None);
            let i = choose |i: int| 0 <= i < installed.len() && #[trigger] index_related(installed, same, i)
                && matches.ensures((&installed[i],), true);
            assert(!index_related(installed, same, i));
        }
    }
}

proof fn collations_match_returns_one_answer<'a, C, S: FnOnce(&'a C) -> bool, E: FnOnce(&'a C, &'a C) -> bool>(
    installed: Option<&'a C>,
    defined: Option<&'a C>,
    simple: S,
    equal: E,
    answer: bool,
    alternative: bool,
)
    requires
        segment_collation_answers_once(installed, defined, simple, equal),
        segment_collation_rule(installed, defined, simple, equal, answer),
        segment_collation_rule(installed, defined, simple, equal, alternative),
    ensures
        answer == alternative,
{
}

pub fn a_collection_is_listed_by_its_exact_name(names: &[String], first: &str, second: &str, absent: &str)
    requires names@.len() == 2, names@[0]@ == first@, names@[1]@ == second@, first@ != second@, absent@ != first@, absent@ != second@,
{
    let head = has_collection(names, first);
    let tail = has_collection(names, second);
    let other = has_collection(names, absent);
    proof { assert(names@[0]@ == first@); assert(names@[1]@ == second@); }
    assert(head && tail && !other); // checks lists_name with segment_schema_client::a_collection_is_listed_by_its_exact_name in agent_log_segment_schema::an_inventory_is_complete_or_unused
}

}
