verus! {

pub open spec fn discovery_inventory_optional_rule<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    result == match observed { Ok(value) => Some(value), Err(_) => None }
}

}
