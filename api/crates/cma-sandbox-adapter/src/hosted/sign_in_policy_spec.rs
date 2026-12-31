verus! {

pub open spec fn hosted_sign_in_fields_rule(
    url: Option<&str>,
    user_code: Option<&str>,
    code: Option<&str>,
    message: Option<&str>,
    result: Option<SignInFields<'_>>,
) -> bool {
    match result {
        Some(fields) => url == Some(fields.url) && fields.message == message
            && fields.code == (if user_code is Some { user_code } else { code }),
        None => url is None,
    }
}

pub open spec fn hosted_sign_in_frame_rule<T>(
    method: Option<&str>, params: Option<&T>, result: Option<&T>,
) -> bool {
    if method is Some && method->Some_0@ == "elicitation/create"@ {
        result == params
    } else {
        result is None
    }
}

}
