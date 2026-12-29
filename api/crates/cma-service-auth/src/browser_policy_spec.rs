use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn origin_rule(count: usize, origin: Option<&str>, expected: &str, result: Result<(), AuthError>) -> bool {
    let allowed = count == 1 && origin.is_some() && origin->Some_0@ == expected@;
    result == if allowed { Ok(()) } else { Err(AuthError::Forbidden) }
}

pub open spec fn handle_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 95 || byte == 45
}

pub open spec fn cookie_handle_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 43 && forall |i: int| 0 <= i < bytes.len() ==> handle_byte(#[trigger] bytes[i]))
}

pub open spec fn cookie_selection_rule(values: &[&str], result: Result<Option<&str>, AuthError>) -> bool {
    let usable = values@.len() == 1 && cookie_handle_rule(values@[0].spec_bytes(), true);
    match result {
        Err(AuthError::Unauthenticated) => values@.len() > 1,
        Ok(None) => values@.len() <= 1 && !usable,
        Ok(Some(cookie)) => usable && cookie == values@[0],
        _ => false,
    }
}

}
