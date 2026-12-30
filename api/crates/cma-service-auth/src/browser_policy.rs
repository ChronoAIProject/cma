#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_policy_spec.rs");

use crate::AuthError;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_rule(count, origin, expected, result)))]
pub fn check_origin(count: usize, origin: Option<&str>, expected: &str) -> Result<(), AuthError> {
    if count == 1 && matches!(origin, Some(actual) if actual == expected) {
        Ok(())
    } else {
        Err(AuthError::Forbidden)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cookie_handle_rule(input.spec_bytes(), result)))]
pub fn valid_cookie_handle(input: &str) -> bool {
    let bytes = input.as_bytes();
    bytes.len() == 43 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == handle_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cookie_selection_rule(values, result)))]
pub fn select_cookie<'a>(values: &[&'a str]) -> Result<Option<&'a str>, AuthError> {
    if values.len() > 1 {
        Err(AuthError::Unauthenticated)
    } else if values.len() == 1 && valid_cookie_handle(values[0]) {
        Ok(Some(values[0]))
    } else {
        Ok(None)
    }
}
