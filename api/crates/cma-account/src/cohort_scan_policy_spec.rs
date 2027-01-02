use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cohort_scan_query_rule<T>(
    collection: &str, after: Option<T>, plan: CohortScanQuery<'_, T>,
) -> bool {
    &&& plan.collection == collection
    &&& plan.sort.0@ == "_id"@ && plan.sort.1 == 1
    &&& plan.hint@ == "_id_"@
    &&& plan.limit == 500
    &&& match plan.continuation {
        None => after.is_none(),
        Some(cursor) => {
            &&& after == Some(cursor.after)
            &&& cursor.expression@ == "$expr"@
            &&& cursor.comparison@ == "$gt"@
            &&& cursor.field@ == "$_id"@
            &&& cursor.literal@ == "$literal"@
        }
    }
}

}
