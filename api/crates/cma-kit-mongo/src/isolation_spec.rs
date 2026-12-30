verus! {

pub open spec fn exact_database_scope_rule(
    fields: usize, supplied: Option<&str>, database: &str, allowed: bool,
) -> bool {
    allowed == (fields == 2
        && exists|name: &str| supplied == Some(name) && name@ == database@)
}

} // verus!
