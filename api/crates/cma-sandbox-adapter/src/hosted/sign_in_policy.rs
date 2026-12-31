#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sign_in_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SignInFields<'a> {
    pub url: &'a str,
    pub code: Option<&'a str>,
    pub message: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_sign_in_fields_rule(url, user_code, code, message, result)))]
pub fn sign_in_fields<'a>(
    url: Option<&'a str>,
    user_code: Option<&'a str>,
    code: Option<&'a str>,
    message: Option<&'a str>,
) -> Option<SignInFields<'a>> {
    Some(SignInFields {
        url: url?,
        code: if user_code.is_some() { user_code } else { code },
        message,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_sign_in_frame_rule(method, params, result)))]
pub fn sign_in_frame<'a, T>(method: Option<&str>, params: Option<&'a T>) -> Option<&'a T> {
    if let Some(method) = method {
        if method == "elicitation/create" {
            return params;
        }
    }
    None
}
