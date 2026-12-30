use cma_kit_mongo::presence_probe::{catalog_matches, database_matches, presence_probe_name_rule, presence_slot};

verus! {

pub fn check_presence_probe_catalog(names: &[&str], actual: &[&str]) {
    let general = catalog_matches(names, actual);
    let allowed: &[&str] = &["rows"];
    let observed: &[&str] = &["rows"];
    let foreign: &[&str] = &["other"];
    proof { reveal_strlit("rows"); reveal_strlit("other"); }
    assert forall |i: int| 0 <= i < observed@.len() implies
        #[trigger] presence_probe_name_rule(allowed, observed@[i]) by {
        assert(i == 0);
        assert(allowed@[0]@ == observed@[i]@);
        assert(exists |j: int| 0 <= j < allowed@.len() && #[trigger] allowed@[j]@ == observed@[i]@);
    }
    assert forall |j: int| 0 <= j < allowed@.len() implies #[trigger] allowed@[j]@ != foreign@[0]@
    by {
        assert(j == 0);
    }
    assert(!presence_probe_name_rule(allowed, foreign@[0]));
    let admitted = catalog_matches(allowed, observed);
    let missing = catalog_matches(allowed, &[]);
    let refused = catalog_matches(allowed, foreign);
    assert((general ==> names@.len() == actual@.len()) && admitted && !missing && !refused); // checks presence_probe_catalog_rule as presence-probe-catalog with check_presence_probe_catalog in presence_probe::snapshot_presence_probe_refuses_catalog_or_database_mismatch
}

pub fn check_presence_probe_database(first: &str, branch: &str) {
    let general = database_matches(first, branch);
    proof { reveal_strlit("scope"); reveal_strlit("Scope"); }
    let admitted = database_matches("scope", "scope");
    let refused = database_matches("scope", "Scope");
    assert(general == (first@ == branch@) && admitted && !refused); // checks presence_probe_database_rule as presence-probe-database with check_presence_probe_database in presence_probe::snapshot_presence_probe_refuses_catalog_or_database_mismatch
}

pub fn check_presence_probe_row(index: Option<i64>, fields: usize, present: &[bool]) {
    let general = presence_slot(index, fields, present);
    let slots: &[bool] = &[true, false];
    assert(slots@ == seq![true, false]);
    let admitted = presence_slot(Some(1), 1, slots);
    let duplicate = presence_slot(Some(0), 1, slots);
    let extra = presence_slot(Some(1), 2, slots);
    let outside = presence_slot(Some(2), 1, slots);
    let unknown = presence_slot(None, 1, slots);
    assert(admitted matches Some(slot) && slot as int == 1);
    assert(duplicate is None);
    assert(outside is None);
    assert(unknown is None);
    assert((general is Some ==> index is Some && index->0 as int == general->0 as int
        && fields == 1 && 0 <= general->0 as int < present@.len()
        && !present@[general->0 as int]) && extra is None); // checks presence_probe_row_rule as presence-probe-row with check_presence_probe_row in presence_probe::snapshot_presence_probe_refuses_invalid_result_rows
}

} // verus!
