use cma_types::text::has_non_whitespace;

verus! {

pub open spec fn login_callback_code_rule(
    error: Option<&str>, code: Option<&str>, result: CallbackCode,
) -> bool {
    match result {
        CallbackCode::Cancelled => error is Some,
        CallbackCode::Missing => error is None
            && !(code matches Some(original) && has_non_whitespace(original@)),
        CallbackCode::Exchange(selected) => error is None
            && (code matches Some(original) && has_non_whitespace(original@)
                && selected@ == original@),
    }
}

}
