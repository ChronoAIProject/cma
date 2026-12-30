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


pub open spec fn login_callback_entry_rule(
    provider: bool, state: Option<&str>, result: CallbackEntry,
) -> bool {
    match result {
        CallbackEntry::Redirect => !provider,
        CallbackEntry::MissingState => provider && state is None,
        CallbackEntry::ReadBinding(observed) => provider
            && (state matches Some(original) && observed@ == original@),
    }
}

pub open spec fn login_callback_custody_rule(
    remaining: Option<u128>, reserved: bool, result: CallbackCustody,
) -> bool {
    let live = remaining is Some && remaining->Some_0 > 0;
    &&& result is Expired <==> !live
    &&& result is Continue <==> live && reserved
    &&& result is Reserve <==> live && !reserved
}

pub open spec fn login_callback_write_rule<E>(
    write: Result<bool, E>, result: CallbackWrite<E>,
) -> bool {
    &&& result is Committed <==> write == Ok(true)
    &&& result is Superseded <==> write == Ok(false)
    &&& result matches CallbackWrite::Failed(error) ==> write == Err(error)
}

pub open spec fn login_callback_cleanup_rule(
    set_cookie: bool, silent: bool, redirect: bool, result: CallbackCleanup,
) -> bool {
    &&& !result.revoke_binding <==> set_cookie
    &&& !result.replace_with_return_redirect <==> !silent || redirect
}

pub open spec fn login_callback_lifetime_rule(seconds: Option<u64>, result: u64) -> bool {
    &&& result <= 86400
    &&& seconds is None ==> result == 900
    &&& seconds matches Some(requested) ==> result <= requested
        && (result == requested || result == 86400)
}

pub open spec fn login_callback_explicit_start_rule<T>(
    silent: bool, started: Option<T>, result: ExplicitStart<T>,
) -> bool {
    &&& result is Silent <==> silent
    &&& result is FromExpiry <==> !silent && started is None
    &&& result matches ExplicitStart::Stored(value) ==> started == Some(value)
}

}
