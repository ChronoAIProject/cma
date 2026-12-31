verus! {

/// The comparison accepts these two values and has one answer for them.
#[verifier::prophetic]
pub open spec fn one_answer<'a, L, R, F: Fn(&'a L, &'a R) -> bool>(values: Compared<'a, L, R, F>) -> bool {
    &&& values.equal.requires((values.actual, values.expected))
    &&& forall |one: bool, other: bool| #[trigger] values.equal.ensures((values.actual, values.expected), one)
        && #[trigger] values.equal.ensures((values.actual, values.expected), other) ==> one == other
}

/// The comparison finds the two values equal.
#[verifier::prophetic]
pub open spec fn agree<'a, L, R, F: Fn(&'a L, &'a R) -> bool>(values: Compared<'a, L, R, F>) -> bool {
    values.equal.ensures((values.actual, values.expected), true)
}

#[verifier::prophetic]
pub open spec fn compared_values_rule<'a, L, R, F: Fn(&'a L, &'a R) -> bool>(values: Compared<'a, L, R, F>, same: bool) -> bool {
    same <==> agree(values)
}

}
