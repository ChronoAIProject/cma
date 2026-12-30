verus! {

pub open spec fn exact_database_scope_rule(
    fields: usize, supplied: Option<&str>, database: &str, allowed: bool,
) -> bool {
    allowed == (fields == 2 && supplied is Some && (supplied->0)@ == database@)
}

} // verus!
