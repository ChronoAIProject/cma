verus! {

pub open spec fn durable_home_volume_identity_rule(
    volume_id: &str, prior: Option<&str>, result: Result<(), &'static str>,
) -> bool {
    if prior is Some && prior->Some_0@ == volume_id@ {
        result is Err && result->Err_0@ == "durable home inventory repeats an identity"@
    } else {
        result is Ok
    }
}

pub open spec fn durable_home_cursor_rule(
    cursor: Option<&str>, prior: Option<&str>, result: Result<Option<&str>, &'static str>,
) -> bool {
    match cursor {
        None => result == Ok(None),
        Some(token) => {
            if token@.len() == 0 {
                result == Ok(None)
            } else if prior is Some && prior->Some_0@ == token@ {
                result is Err && result->Err_0@ == "durable home inventory did not advance"@
            } else {
                result == Ok(Some(token))
            }
        }
    }
}

}
