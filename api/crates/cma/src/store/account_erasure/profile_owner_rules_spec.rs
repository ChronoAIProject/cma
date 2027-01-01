verus! {

pub open spec fn profile_owned_identity_rule(
    expected: &str, owner: Option<&str>, id: Option<&str>, result: Option<&str>,
) -> bool {
    match (owner, id) {
        (Some(owner), Some(id)) if owner@ == expected@ =>
            result matches Some(observed) && observed@ == id@,
        _ => result is None,
    }
}

}
