use cma_account::cohort_scan_policy::cohort_scan_query;
use vstd::prelude::*;

verus! {

pub fn cohort_scan_keeps_the_exact_cursor_and_excludes_its_row(collection: &str, key: u64) {
    let first = cohort_scan_query::<u64>("activity", None);
    let next = cohort_scan_query(collection, Some(key));
    assert(first.collection == "activity" && first.continuation.is_none() && first.sort.0@ == "_id"@ && first.sort.1 == 1 && first.hint@ == "_id_"@ && first.limit == 500 // checks cohort_scan_query_rule as cohort-scan-query with cohort_scan_keeps_the_exact_cursor_and_excludes_its_row in cohort_scan_binds_the_exclusive_bson_cursor
        && next.collection == collection && next.sort.0@ == "_id"@ && next.sort.1 == 1 && next.hint@ == "_id_"@ && next.limit == 500
        && (next.continuation matches Some(cursor) && cursor.after == key && cursor.expression@ == "$expr"@ && cursor.comparison@ == "$gt"@ && cursor.field@ == "$_id"@ && cursor.literal@ == "$literal"@));
}

}
