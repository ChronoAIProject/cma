verus! {

pub open spec fn required_index_inventory_rule<T>(
    inventory: Option<T>, result: Result<T>,
) -> bool {
    &&& inventory is Some ==> result == Ok(inventory->0)
    &&& inventory is None ==> result == Err("Query index inventory unavailable")
}

} // verus!
