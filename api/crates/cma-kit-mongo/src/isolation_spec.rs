verus! {

pub open spec fn exact_database_scope_rule(
    fields: usize, supplied: Option<&str>, database: &str, allowed: bool,
) -> bool {
    allowed == (fields == 2 && supplied is Some && (supplied->0)@ == database@)
}

pub open spec fn index_operation_targets_rule(
    requested: &[&str], allowed: &[&str], excluded: &str, admitted: bool,
) -> bool {
    admitted == (requested@.len() > 0
        && forall |i: int| 0 <= i < requested@.len()
            ==> #[trigger] requested@[i]@ != excluded@
                && exists |j: int| 0 <= j < allowed@.len()
                    && #[trigger] allowed@[j]@ == requested@[i]@)
}

} // verus!
