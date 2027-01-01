verus! {

pub open spec fn created_runtime_choice_rule(created: &str, observed: Option<&str>, result: CreatedRuntimeChoice) -> bool {
    &&& (result is Created) == (observed is None)
    &&& (result is Reconciled) == (observed is Some && observed->0@ == created@)
    &&& (result is Refuse) == (observed is Some && observed->0@ != created@)
}

pub open spec fn provider_inventory_contains_rule(rows: Seq<&str>, sandbox: &str, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < rows.len() && (#[trigger] rows[i])@ == sandbox@
}

}
