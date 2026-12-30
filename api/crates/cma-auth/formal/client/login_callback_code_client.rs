use cma_auth::login_callback_rules::{select_callback_code, CallbackCode};
use vstd::prelude::*;

verus! {

pub fn check_callback_code(error: Option<&str>, code: Option<&str>) {
    let result = select_callback_code(error, code);
    assert(error is Some ==> result is Cancelled);

    let declined = select_callback_code(Some("access_denied"), Some("a"));
    let missing = select_callback_code(None, None);
    let blank = select_callback_code(None, Some(""));
    let original = select_callback_code(None, Some(" a "));
    proof {
        reveal_strlit("");
        reveal_strlit(" a ");
        assert(" a "@[1] == 'a' && !'a'.is_whitespace());
    }
    assert(declined is Cancelled && missing is Missing && blank is Missing
        && (original matches CallbackCode::Exchange(code) && code@ == " a "@)); // checks login_callback_code_rule with check_callback_code in sign_in_boundary::callback_code_keeps_provider_error_priority_and_original_text
}

}
