pub use super::stored_parent_rules::stored_parent_key_match_rule;

verus! {

#[verifier::prophetic]
pub open spec fn parent_observations_ready<
    'a, C, P: FnOnce() -> bool, V: FnOnce(&'a C) -> bool, R: FnOnce() -> bool,
>(
    policy: P, certification: Option<&'a C>, validate: V, present: R,
) -> bool {
    &&& policy.requires(()) && !(policy.ensures((), true) && policy.ensures((), false))
    &&& match certification {
        Some(proof) => validate.requires((proof,))
            && !(validate.ensures((proof,), true) && validate.ensures((proof,), false)),
        None => present.requires(()) && !(present.ensures((), true) && present.ensures((), false)),
    }
}

#[verifier::prophetic]
pub open spec fn stored_parent_view_rule<
    'a, C, P: FnOnce() -> bool, V: FnOnce(&'a C) -> bool, R: FnOnce() -> bool,
>(
    expected: &ParentKey<'_>, key: Option<&str>, period: (Option<u64>, Option<u16>),
    policy: P, certification: Option<&'a C>, validate: V, present: R, allowed: bool,
) -> bool {
    allowed == (stored_parent_key_match_rule(expected, key, true)
        && policy.ensures((), true)
        && (period.0.is_some() || period.1.is_none())
        && match certification {
            Some(proof) => validate.ensures((proof,), true),
            None => present.ensures((), false),
        })
}

}
