use cma_sandbox_adapter::hosted_sign_in_policy::{sign_in_fields, sign_in_frame};
use vstd::prelude::*;

verus! {

fn check_hosted_sign_in_fields(
    url: Option<&str>,
    user_code: Option<&str>,
    code: Option<&str>,
    message: Option<&str>,
) {
    let selected = sign_in_fields(url, user_code, code, message);
    assert(match selected {
        Some(fields) => url == Some(fields.url) && fields.message == message,
        None => url is None,
    });
    let empty = sign_in_fields(Some("login"), Some(""), Some("secondary"), Some("message"));
    assert(match empty { Some(fields) => fields.code == Some(""), None => false }); // checks hosted_sign_in_fields_rule with check_hosted_sign_in_fields in hosted_sign_in::notice_keeps_original_code_precedence
    let fallback = sign_in_fields(Some("login"), None, Some("secondary"), None);
    assert(match fallback { Some(fields) => fields.code == Some("secondary"), None => false });
    let missing_url = sign_in_fields(None, Some("first"), None, None);
    assert(missing_url is None);
}

fn check_hosted_sign_in_frame<T>(method: Option<&str>, params: Option<&T>, fixture: &T) {
    let selected = sign_in_frame(method, params);
    assert(selected is Some ==> selected == params);
    let admitted = sign_in_frame(Some("elicitation/create"), Some(fixture));
    assert(admitted == Some(fixture)); // checks hosted_sign_in_frame_rule with check_hosted_sign_in_frame in hosted_sign_in::notice_frame_requires_its_exact_method
    let absent = sign_in_frame(None, Some(fixture));
    assert(absent is None);
}

}
